//! The MCP server behind `optivnc mcp` (see `docs/MCP.md`).
//!
//! The Model Context Protocol lets an AI assistant call tools a program
//! offers. This server speaks it over standard input and output, one JSON
//! message per line, and is started by the assistant's host program. It is
//! an optional module: nothing runs unless the user's `modules.toml` has
//! `[mcp] enabled = true`, and each further permission is its own key.
//!
//! What it never does: it never returns a password, never accepts one, and
//! only ever connects to hosts the user saved, at addresses saved for them.

use std::io::{BufRead, Write};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::mcp_picture::{Area, Change, Format, Frame, changes, encode};
use crate::modules::McpSettings;

/// The protocol revisions this server answers to, newest first.
const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// One address of a saved host, as shown to the assistant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressView {
    pub host: String,
    pub vnc_port: u16,
    pub sftp_port: u16,
}

/// A saved host, as shown to the assistant: no passwords.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostView {
    pub nickname: String,
    /// The main address first.
    pub addresses: Vec<AddressView>,
    /// User names of its SFTP accounts.
    pub accounts: Vec<String>,
}

/// What a host's screen showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    pub width: u16,
    pub height: u16,
    /// The picture as RGBA, 4 bytes per pixel, row by row.
    pub rgba: Vec<u8>,
}

/// How a tool call wants the screen returned.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ViewOptions {
    changes_only: bool,
    format: Format,
    scale: f32,
}

impl ViewOptions {
    /// Read before anything is done on the host, so a bad option cannot
    /// fail a call whose click already happened.
    fn parse(arguments: &Value) -> Result<Self, String> {
        let changes_only = match arguments.get("changes_only") {
            None => false,
            Some(Value::Bool(wanted)) => *wanted,
            Some(_) => return Err("\"changes_only\" must be true or false.".into()),
        };
        let format = match arguments.get("format").map(Value::as_str) {
            None => Format::Png,
            Some(Some("png")) => Format::Png,
            Some(Some("jpeg")) => Format::Jpeg,
            Some(_) => return Err("\"format\" must be \"png\" or \"jpeg\".".into()),
        };
        let scale = match arguments.get("scale") {
            None => 1.0,
            Some(scale) => scale
                .as_f64()
                .filter(|scale| (0.25..=1.0).contains(scale))
                .ok_or("\"scale\" must be a number from 0.25 to 1.")? as f32,
        };
        Ok(Self {
            changes_only,
            format,
            scale,
        })
    }
}

/// Where the server gets its answers; the real one is [`Saved`].
pub trait Backend {
    /// The saved hosts, read afresh so changes made in the GUI show up.
    fn hosts(&self) -> Result<Vec<HostView>, String>;
    /// Connect to `host:vnc_port` with its stored password, do `action`
    /// if there is one, and return what the screen shows afterwards.
    /// `before` is given the screen as it is right before an action; when
    /// it refuses, nothing is done.
    fn visit(
        &self,
        host: &str,
        vnc_port: u16,
        action: Option<&Action>,
        before: &mut dyn FnMut(&Screen) -> Result<(), String>,
    ) -> Result<Screen, Failed>;
    /// Names of the macros the user put in the macros folder.
    fn macros(&self) -> Result<Vec<String>, String>;
    /// The text of the macro file `name`, a name from [`Self::macros`].
    fn macro_text(&self, name: &str) -> Result<String, String>;
    /// Write `text` as the macro `name`. With `replace` the macro exists
    /// and is replaced; without it a file that is already there is kept
    /// and the call fails.
    fn write_macro(&self, name: &str, text: &str, replace: bool) -> Result<(), String>;
    /// Log in to `at` over SFTP with its stored password and do `job`.
    fn files(&self, at: &FileTarget, job: &FileJob) -> Result<FileOutcome, String>;
}

/// Why a visit failed, and what of its action reached the host before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub message: String,
    /// The part of the action that was sent, when that is known.
    pub sent: Option<Action>,
    /// Whether `message` may repeat text that was read from the screen.
    pub quotes_screen: bool,
}

impl From<String> for Failed {
    fn from(message: String) -> Self {
        Self { message, sent: None, quotes_screen: false }
    }
}

impl From<&str> for Failed {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

impl From<Failed> for String {
    fn from(failed: Failed) -> Self {
        failed.message
    }
}

/// An SFTP login on a saved host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTarget {
    pub nickname: String,
    pub host: String,
    pub sftp_port: u16,
    pub username: String,
}

/// Something done with a host's files. Remote paths are absolute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileJob {
    List(String),
    ReadText(String),
    /// Save the remote file in the exchange folder.
    Download(String),
    /// Send `local`, a path inside the exchange folder, to `remote`.
    Upload { local: String, remote: String },
}

/// One entry of a remote folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// Unix epoch seconds, when the server reports them.
    pub modified: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOutcome {
    Listing(Vec<FileEntry>),
    Text(String),
    /// Where the download was saved, and its size.
    Saved { local: std::path::PathBuf, bytes: u64 },
    Sent { bytes: u64 },
}

/// The largest text file `read_text_file` returns; larger ones are for
/// `download_file`.
pub const MAX_TEXT_BYTES: u64 = 256 * 1024;

/// A remote path as the tools accept it: absolute, on one line.
fn remote_path(arguments: &Value, name: &str) -> Result<String, String> {
    let path = arguments
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return Err(format!("\"{name}\" must be a full remote path starting with /."));
    }
    Ok(path.to_string())
}

/// The largest macro file `read_macro` returns and `save_macro` writes.
pub const MAX_MACRO_BYTES: usize = 1024 * 1024;

/// The longest name `save_macro` gives a new macro.
const MAX_MACRO_NAME: usize = 80;

/// How `save_macro` wants its steps, told to the assistant.
const MACRO_FORMAT: &str = "Each step is an object with a \"type\" and that type's fields; \
    positions are screen pixels and fields marked ? are optional lists of steps. \
    Input: click, double_click, right_click {x,y}; drag {from_x,from_y,to_x,to_y}; \
    type_text {text}; key_press {keysym}; key_combo {modifiers:[keysym],key} (X11 keysym \
    numbers: Enter 65293, Tab 65289, Escape 65307, Ctrl 65507, Shift 65505, Alt 65513; \
    a printable ASCII character is its code). \
    Timing: wait_ms {ms}. \
    Waiting and verifying, which stop the macro on timeout unless on_timeout is given: \
    wait_for_pixel {x,y,r,g,b,tolerance,timeout_ms,on_timeout?}; \
    verify_region {x,y,w,h,expected_r,expected_g,expected_b,tolerance,timeout_ms,label,on_timeout?} \
    (the region's average colour); \
    verify_region_ocr {x,y,w,h,expected_text,timeout_ms,label,on_timeout?}; \
    verify_region_image {x,y,w,h,reference_png,tolerance,match_pct,timeout_ms,label,on_timeout?} \
    (base64 PNG). \
    Branches, checked once: if_pixel_match {x,y,r,g,b,tolerance,on_pass?,on_fail?}; \
    if_region_match {x,y,w,h,expected_r,expected_g,expected_b,tolerance,on_pass?,on_fail?}; \
    if_ocr_contains {x,y,w,h,expected_text,on_pass?,on_fail?}. \
    Structure: comment {text}; group {name,steps}; repeat {count,steps}; label {name}; \
    jump_to {label} (a label among the top-level steps); call_sub {name} (one of subs). \
    A screenshot step is not accepted.";

/// The name `save_macro` may give a macro: one plain file name.
fn macro_name(arguments: &Value) -> Result<String, String> {
    let name = arguments
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or("Give the macro's \"name\".")?;
    if name.chars().count() > MAX_MACRO_NAME || name.starts_with('.') || safe_name(name) != name {
        return Err(format!(
            "\"{name}\" cannot be a macro's name: use at most {MAX_MACRO_NAME} characters, \
             none of / \\ : * ? \" < > |, and no dot at the start or end."
        ));
    }
    Ok(name.to_string())
}

/// The macro file `save_macro` was asked to write, as text, and its number
/// of top-level steps. Refused when it is not a macro, when it would write
/// a file on the user's computer, or when it calls or jumps to something
/// it does not contain.
#[cfg(feature = "macros")]
fn macro_file(name: &str, arguments: &Value) -> Result<(String, usize), String> {
    use crate::macro_engine::{Macro, MacroStep, Sub};

    /// Every step in `steps`, however deeply nested.
    fn each<'a>(steps: &'a [MacroStep], visit: &mut dyn FnMut(&'a MacroStep)) {
        for step in steps {
            visit(step);
            match step {
                MacroStep::Group { steps, .. } | MacroStep::Repeat { steps, .. } => {
                    each(steps, visit)
                }
                MacroStep::WaitForPixel { on_timeout, .. }
                | MacroStep::VerifyRegion { on_timeout, .. }
                | MacroStep::VerifyRegionOcr { on_timeout, .. }
                | MacroStep::VerifyRegionImage { on_timeout, .. } => each(on_timeout, visit),
                MacroStep::IfPixelMatch { on_pass, on_fail, .. }
                | MacroStep::IfRegionMatch { on_pass, on_fail, .. }
                | MacroStep::IfOcrContains { on_pass, on_fail, .. } => {
                    each(on_pass, visit);
                    each(on_fail, visit);
                }
                _ => {}
            }
        }
    }

    let steps: Vec<MacroStep> = match arguments.get("steps") {
        Some(steps) if steps.is_array() => serde_json::from_value(steps.clone())
            .map_err(|error| format!("\"steps\" are not macro steps: {error}"))?,
        _ => return Err("Give the macro's \"steps\" as a list.".into()),
    };
    let subs: Vec<Sub> = match arguments.get("subs") {
        None | Some(Value::Null) => Vec::new(),
        Some(subs) => serde_json::from_value(subs.clone())
            .map_err(|error| format!("\"subs\" are not subroutines: {error}"))?,
    };
    let size = |key: &str| match arguments.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(size) => size
            .as_u64()
            .and_then(|size| u16::try_from(size).ok())
            .ok_or_else(|| format!("\"{key}\" must be a number of pixels.")),
    };
    let made = Macro {
        name: name.to_string(),
        steps,
        record_w: size("record_w")?,
        record_h: size("record_h")?,
        subs,
    };

    let mut problem = None;
    let mut check = |step: &MacroStep| {
        let found = match step {
            MacroStep::Screenshot { .. } => Some(
                "A macro saved here cannot have a screenshot step: it writes a file on \
                 the user's computer."
                    .to_string(),
            ),
            MacroStep::CallSub { name } if !made.subs.iter().any(|sub| sub.name == *name) => {
                Some(format!("call_sub names \"{name}\", which is not one of \"subs\"."))
            }
            MacroStep::JumpTo { label }
                if !made
                    .steps
                    .iter()
                    .any(|step| matches!(step, MacroStep::Label { name } if name == label)) =>
            {
                Some(format!("jump_to names \"{label}\", which is not a label among the top-level steps."))
            }
            _ => None,
        };
        problem = problem.take().or(found);
    };
    each(&made.steps, &mut check);
    for sub in &made.subs {
        each(&sub.steps, &mut check);
    }
    if let Some(problem) = problem {
        return Err(problem);
    }

    let text = serde_json::to_string_pretty(&made).map_err(|error| error.to_string())?;
    if text.len() > MAX_MACRO_BYTES {
        return Err(format!("The macro is larger than {} KiB.", MAX_MACRO_BYTES / 1024));
    }
    Ok((text, made.steps.len()))
}

#[cfg(not(feature = "macros"))]
fn macro_file(_name: &str, _arguments: &Value) -> Result<(String, usize), String> {
    Err("This copy of OptiVNC was built without macros.".into())
}

/// Which mouse action a click is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Left,
    Right,
    Double,
}

/// Something done on a host's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Click { x: u16, y: u16, kind: Click },
    Type(String),
    /// A key, as an X11 keysym, with the modifier keys held meanwhile,
    /// pressed `times` times.
    Key { modifiers: Vec<u32>, key: u32, times: u16 },
    /// A macro from the macros folder, by name.
    Macro(String),
    /// What a tool of an [`Extension`] asked for, done in order on one
    /// connection.
    Inputs(Vec<Input>),
}

/// One thing a tool of an [`Extension`] does on a host's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Click { x: u16, y: u16, kind: Click },
    Type(String),
    /// A key, as an X11 keysym, with the modifier keys held meanwhile.
    Key { modifiers: Vec<u32>, key: u32 },
    /// Wait this many milliseconds, for a screen that is slow to follow.
    Wait(u64),
}

/// The most inputs one call of an extension's tool may send.
pub const MAX_INPUTS: usize = 2000;

/// The longest a single [`Input::Wait`] lasts, in milliseconds.
pub const MAX_WAIT_MS: u64 = 10_000;

/// A tool an [`Extension`] adds to the server.
#[derive(Clone, Debug)]
pub struct ExtensionTool {
    pub name: String,
    pub description: String,
    /// The tool's own arguments, as the `properties` of a JSON schema.
    /// The server adds `host` and `address`, and the picture options
    /// `changes_only`, `format` and `scale`; a tool that has a property
    /// by one of those names is left out.
    pub properties: Value,
    /// Which of those arguments must be given.
    pub required: Vec<String>,
}

/// More tools for the server, from a program built on this library.
///
/// A tool of an extension turns its arguments into input for one saved
/// host. The server does the rest as for its own input tools: it picks
/// the host, sends the input only where `send_input` allows it, and
/// answers with the screen afterwards where the assistant may look. An
/// extension never sees a password or a connection, and a tool with the
/// name of one of the server's own is left out.
pub trait Extension {
    fn tools(&self) -> Vec<ExtensionTool>;
    /// The input a call of `tool` asks for, and what to say was done
    /// ("Set output 3"; the server adds the host). `arguments` are all
    /// the call's arguments.
    fn inputs(&self, tool: &str, arguments: &Value) -> Result<(Vec<Input>, String), String>;
}

/// Run the server on standard input and output until the input ends, as
/// `optivnc mcp` does, with the tools of `extensions` added. It stops with
/// an error when the user's `modules.toml` does not turn the server on.
pub fn run(extensions: Vec<Box<dyn Extension>>) -> anyhow::Result<()> {
    let folder = crate::gui::settings_folder()
        .ok_or_else(|| anyhow::anyhow!("This system has no settings folder."))?;
    let file = folder.join(crate::modules::MODULES_FILE);
    let modules =
        crate::modules::Modules::load(&file).map_err(|error| anyhow::anyhow!(error))?;
    if !modules.mcp.enabled {
        anyhow::bail!(
            "The MCP server is off. Turn it on with `enabled = true` under `[mcp]` in {}.",
            file.display()
        );
    }
    // Macros can only be run or edited where the macro module
    // itself is on.
    let mut allowed = modules.mcp.clone();
    if allowed.wants_macros() && !modules.macros_active() {
        eprintln!(
            "run_macros or edit_macros is set, but the macro module is off or not \
             built in: macros are not offered."
        );
        allowed.without_macros();
    }
    let keep = allowed
        .keep_connected
        .map_or(KEEP_CONNECTED, std::time::Duration::from_secs);
    let mut server = Server::new(Saved::new(folder)?.keeping(keep), allowed);
    for extension in extensions {
        server = server.with_extension(extension);
    }
    // A misspelled nickname would leave its host with the general
    // permissions, so it is said rather than passed over.
    for name in server.unknown_hosts() {
        eprintln!(
            "{} has [mcp.hosts.\"{name}\"], but no saved host has that nickname or \
             one of its addresses: the table applies to nothing.",
            file.display()
        );
    }
    // A host OptiVNC renamed when another took its nickname is no
    // longer covered by a table that goes by that nickname.
    for (host, name) in server.renumbered_hosts() {
        eprintln!(
            "{} has [mcp.hosts.\"{name}\"], which does not apply to the saved host \
             \"{host}\". If that is the machine the table was written for, give \
             the table its `addresses`.",
            file.display()
        );
    }
    server.serve(std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}

/// The arguments the server gives every tool of an extension, and reads
/// itself. A tool with a property of its own by one of these names is
/// left out: it could not tell its argument from the server's.
const OWN_ARGUMENTS: &[&str] = &["host", "address", "changes_only", "format", "scale"];

impl ExtensionTool {
    /// Whether the server takes the tool: its name and its arguments are
    /// none of the server's own.
    fn fits(&self) -> bool {
        let own = |name: &str| OWN_ARGUMENTS.contains(&name);
        !BUILT_IN.contains(&self.name.as_str())
            && !self.properties.as_object().is_some_and(|all| all.keys().any(|name| own(name)))
            && !self.required.iter().any(|name| own(name))
    }
}

/// The server's own tools. An extension cannot replace one.
const BUILT_IN: &[&str] = &[
    "list_hosts",
    "screen_info",
    "screenshot",
    "click",
    "type_text",
    "press_key",
    "list_macros",
    "run_macro",
    "read_macro",
    "save_macro",
    "save_recording",
    "list_files",
    "read_text_file",
    "download_file",
    "upload_file",
];

/// The longest text one `type_text` call may send.
const MAX_TYPED: usize = 2000;

/// The most presses one `press_key` call may ask for.
const MAX_PRESSES: u64 = 100;

/// The share of a screen's pixels that may differ while it still counts
/// as the same screen: a clock or a blinking cursor, not another page.
const SAME_SCREEN: f64 = 0.005;

/// The share of the pixels that differ between two pictures, more than the
/// flicker of a lossy one; everything when they are not the same size.
fn differing(one: &[u8], other: &[u8]) -> f64 {
    if one.len() != other.len() || one.is_empty() {
        return 1.0;
    }
    let pixels = one.len() / 4;
    let changed = one
        .chunks_exact(4)
        .zip(other.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > crate::mcp_picture::TOLERANCE))
        .count();
    changed as f64 / pixels.max(1) as f64
}

/// The text argument `name`, if it was given. Another kind of value is
/// refused: taking the default instead could act on the wrong host.
fn optional_text<'a>(arguments: &'a Value, name: &str) -> Result<Option<&'a str>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("\"{name}\" must be text.")),
    }
}

/// A key combination such as `Enter`, `F5`, `a` or `Ctrl+Shift+Tab`:
/// modifier keysyms and the key's keysym.
fn parse_keys(spelled: &str) -> Result<(Vec<u32>, u32), String> {
    use crate::input::keysym as k;
    let spelled = spelled.trim();
    // A trailing "+" is the plus key itself ("Ctrl++").
    let (modifiers, key) = match spelled.strip_suffix('+') {
        Some(rest) if !spelled.is_empty() => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        _ => match spelled.rsplit_once('+') {
            Some((modifiers, key)) => (modifiers, key),
            None => ("", spelled),
        },
    };
    let modifiers = modifiers
        .split('+')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Ok(k::CTRL_L),
            "shift" => Ok(k::SHIFT_L),
            "alt" => Ok(k::ALT_L),
            "super" | "win" | "meta" | "cmd" => Ok(k::SUPER_L),
            _ => Err(format!("\"{name}\" is not a modifier: use Ctrl, Shift, Alt or Super.")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let key = key.trim();
    let named = match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(k::RETURN),
        "tab" => Some(k::TAB),
        "esc" | "escape" => Some(k::ESCAPE),
        "backspace" => Some(k::BACKSPACE),
        "delete" | "del" => Some(k::DELETE),
        "insert" => Some(k::INSERT),
        "home" => Some(k::HOME),
        "end" => Some(k::END),
        "pageup" => Some(k::PAGE_UP),
        "pagedown" => Some(k::PAGE_DOWN),
        "left" => Some(k::LEFT),
        "right" => Some(k::RIGHT),
        "up" => Some(k::UP),
        "down" => Some(k::DOWN),
        "space" => Some(k::SPACE),
        name => name
            .strip_prefix('f')
            .and_then(|number| number.parse::<u32>().ok())
            .filter(|number| (1..=12).contains(number))
            .map(|number| k::F1 + number - 1),
    };
    let mut characters = key.chars();
    match (named, characters.next(), characters.next()) {
        (Some(key), _, _) => Ok((modifiers, key)),
        (None, Some(character), None) => Ok((modifiers, k::from_char(character))),
        _ => Err(format!(
            "\"{key}\" is not a key: use one character or a name such as Enter, Tab, Escape, \
             Backspace, Delete, Home, End, PageUp, PageDown, Left, Right, Up, Down, Space, F1 to F12."
        )),
    }
}

pub struct Server<B> {
    backend: B,
    /// What the user allows, with the exceptions for single hosts.
    allowed: McpSettings,
    /// What is allowed on at least one host: the tools that are offered.
    settings: McpSettings,
    /// The last screen shown of each host address, to tell what changed.
    shown: std::cell::RefCell<std::collections::HashMap<String, Frame>>,
    /// Tools added by the program this server is part of.
    extensions: Vec<Box<dyn Extension>>,
    /// The input sent to each host address, to save as a macro.
    recorded: std::cell::RefCell<std::collections::HashMap<String, Recording>>,
}

/// The input sent to one host address since it was last saved as a macro.
#[derive(Default)]
struct Recording {
    width: u16,
    height: u16,
    actions: Vec<Recorded>,
}

/// One tool call's input as macro steps.
struct Recorded {
    steps: Vec<Value>,
    /// The length of typed text: it may be a secret and is left out of a
    /// saved macro unless asked for.
    typed: Option<usize>,
}

/// The most actions remembered per host; older ones are forgotten.
const MAX_RECORDED: usize = 200;
/// The size of the area around a click that a recorded macro checks
/// before it clicks there again.
const CHECKED: (u32, u32) = (64, 40);
/// How long a recorded macro waits for that area to look as it did.
const CHECK_TIMEOUT_MS: u64 = 5000;

/// A tool's answer: content blocks, or a message for the assistant.
type ToolResult = Result<Vec<Value>, String>;

fn text(text: impl Into<String>) -> Value {
    json!({ "type": "text", "text": text.into() })
}

impl<B: Backend> Server<B> {
    pub fn new(backend: B, settings: McpSettings) -> Self {
        Self {
            backend,
            settings: settings.anywhere(),
            allowed: settings,
            shown: Default::default(),
            extensions: Vec::new(),
            recorded: Default::default(),
        }
    }

    /// Offer the tools of `extension` as well.
    pub fn with_extension(mut self, extension: Box<dyn Extension>) -> Self {
        self.extensions.push(extension);
        self
    }

    /// The extension whose tool `tool` is. None for the server's own
    /// tools, whatever an extension calls its tools.
    fn extension(&self, tool: &str) -> Option<&dyn Extension> {
        if BUILT_IN.contains(&tool) {
            return None;
        }
        self.extensions
            .iter()
            .find(|extension| {
                extension.tools().iter().any(|offered| offered.name == tool && offered.fits())
            })
            .map(|extension| &**extension)
    }

    /// [`Self::permission`], with the tools of extensions: those send
    /// input, so they go by `send_input`.
    fn needs(&self, settings: &McpSettings, tool: &str) -> Option<(bool, &'static str, &'static str)> {
        Self::permission(settings, tool).or_else(|| {
            self.extension(tool)
                .map(|_| (settings.send_input, "Sending input", "send_input"))
        })
    }

    /// Do what a tool of an extension asks, and answer as the server's
    /// own input tools do.
    fn extend(&self, tool: &str, arguments: &Value) -> ToolResult {
        let extension = self
            .extension(tool)
            .ok_or_else(|| format!("Unknown tool \"{tool}\"."))?;
        // The host is checked first, so a call that is not allowed is
        // refused for that and not for its other arguments.
        self.pick(tool, arguments)?;
        let (inputs, done) = extension.inputs(tool, arguments)?;
        if inputs.len() > MAX_INPUTS {
            return Err(format!(
                "\"{tool}\" asked for {} inputs; at most {MAX_INPUTS} go in one call.",
                inputs.len()
            ));
        }
        let action = Action::Inputs(inputs);
        let view = ViewOptions::parse(arguments)?;
        let (shown, at, on) = self.screen(tool, arguments, Some(&action))?;
        let mut content = vec![text(format!("{done} on {at}."))];
        if on.view_screens {
            content.extend(self.show(&at, &shown, view)?);
        }
        Ok(content)
    }

    /// A saved host's addresses as host tables go by them.
    fn addresses(host: &HostView) -> Vec<(String, u16)> {
        host.addresses
            .iter()
            .map(|address| (address.host.clone(), address.vnc_port))
            .collect()
    }

    /// What is allowed on a saved host.
    fn on(&self, host: &HostView) -> McpSettings {
        self.allowed.on_host(&host.nickname, &Self::addresses(host))
    }

    /// The saved hosts the assistant may know of.
    fn visible_hosts(&self) -> Result<Vec<HostView>, String> {
        let mut hosts = self.backend.hosts()?;
        hosts.retain(|host| !self.allowed.hides(&host.nickname, &Self::addresses(host)));
        Ok(hosts)
    }

    /// Names of the `[mcp.hosts.<name>]` tables that are about no saved
    /// host: none has the nickname or, for a table with addresses, one of
    /// those. Empty when the hosts cannot be read, as nothing is known then.
    pub fn unknown_hosts(&self) -> Vec<String> {
        let Ok(hosts) = self.backend.hosts() else {
            return Vec::new();
        };
        self.allowed
            .hosts
            .iter()
            .filter(|(name, table)| {
                !hosts.iter().any(|host| {
                    if table.addresses.is_empty() {
                        host.nickname.eq_ignore_ascii_case(name)
                    } else {
                        table.has_address_of(&Self::addresses(host))
                    }
                })
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Saved hosts that may have lost their table: OptiVNC names a host
    /// "Tower (2)" when another takes the nickname "Tower", and a table
    /// that goes by that nickname then no longer covers it. Each is given
    /// as (the host's nickname, the table's name).
    pub fn renumbered_hosts(&self) -> Vec<(String, String)> {
        let Ok(hosts) = self.backend.hosts() else {
            return Vec::new();
        };
        let numbered = |nickname: &str, name: &str| {
            nickname
                .get(..name.len())
                .zip(nickname.get(name.len()..))
                .is_some_and(|(start, rest)| {
                    start.eq_ignore_ascii_case(name)
                        && rest
                            .strip_prefix(" (")
                            .and_then(|rest| rest.strip_suffix(')'))
                            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                })
        };
        // Only a table that goes by nickname is about the host of that
        // name; the name of one with addresses is a label.
        let by_nickname = |name: &str| {
            self.allowed
                .hosts
                .iter()
                .any(|(table, host)| host.addresses.is_empty() && table.eq_ignore_ascii_case(name))
        };
        let mut found = Vec::new();
        for (name, table) in &self.allowed.hosts {
            if !table.addresses.is_empty() {
                continue;
            }
            for host in &hosts {
                // A host with a table of its own name was meant to differ.
                if numbered(&host.nickname, name) && !by_nickname(&host.nickname) {
                    found.push((host.nickname.clone(), name.clone()));
                }
            }
        }
        found
    }

    /// Answer messages from `input` on `output` until the input ends.
    pub fn serve(&self, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        // Bytes, so that a line which is not UTF-8 costs only that line.
        for line in input.split(b'\n') {
            let line = line?;
            // Not repaired: that could type another text than was meant.
            let reply = match std::str::from_utf8(&line) {
                Ok(line) => self.handle_line(line),
                Err(error) => Some(failure(Value::Null, -32700, &format!("Not UTF-8: {error}")).to_string()),
            };
            if let Some(reply) = reply {
                output.write_all(reply.as_bytes())?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }

    /// The reply to one message or batch of messages, as one line of JSON;
    /// `None` for blank lines, notifications and replies, which get no answer.
    pub fn handle_line(&self, line: &str) -> Option<String> {
        if line.trim().is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                let replies: Vec<Value> = batch.iter().filter_map(|one| self.handle(one)).collect();
                if replies.is_empty() {
                    return None;
                }
                Value::Array(replies)
            }
            Ok(message) => self.handle(&message)?,
            Err(error) => failure(Value::Null, -32700, &format!("Not JSON: {error}")),
        };
        Some(reply.to_string())
    }

    fn handle(&self, message: &Value) -> Option<Value> {
        if !message.is_object() {
            return Some(failure(Value::Null, -32600, "A message must be an object."));
        }
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        let Some(method) = method else {
            // A reply to something we never asked is not answered.
            if message.get("result").is_some() || message.get("error").is_some() {
                return None;
            }
            return Some(failure(id.unwrap_or(Value::Null), -32600, "The message names no method."));
        };
        // No id: a notification, which is not answered either.
        let id = id?;
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.tools() })),
            "tools/call" => self.call(&params),
            _ => Err((-32601, format!("Unknown method \"{method}\"."))),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => failure(id, code, &message),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        let version = asked
            .filter(|asked| PROTOCOL_VERSIONS.contains(asked))
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "optivnc", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "OptiVNC holds the user's saved VNC and SFTP hosts. Call \
                list_hosts first; the other tools take a nickname from that list. \
                Passwords are never shown and cannot be supplied.",
        })
    }

    fn tools(&self) -> Vec<Value> {
        let host_arguments = json!({
            "type": "object",
            "properties": {
                "host": {
                    "type": "string",
                    "description": "Nickname of a saved host, from list_hosts."
                },
                "address": {
                    "type": "string",
                    "description": "Optional: one of that host's addresses as \
                        \"name:vnc_port\", when it has several. Defaults to the main one."
                }
            },
            "required": ["host"],
            "additionalProperties": false
        });
        let with_host = |extra: Value, required: &[&str]| {
            let mut schema = host_arguments.clone();
            if let (Some(properties), Some(extra)) =
                (schema["properties"].as_object_mut(), extra.as_object())
            {
                properties.extend(extra.clone());
            }
            let mut all = vec!["host"];
            all.extend(required);
            schema["required"] = json!(all);
            schema
        };
        // Input changes what the host is doing and may not be undoable.
        let acts = json!({ "readOnlyHint": false, "destructiveHint": true });
        let after = if self.settings.view_screens {
            " Returns the screen as it is afterwards."
        } else {
            ""
        };
        let read_only = json!({ "readOnlyHint": true });
        let mut tools = vec![json!({
            "name": "list_hosts",
            "description": "List the hosts saved in OptiVNC: nickname, addresses \
                (VNC and SFTP port of each) and SFTP account names. No passwords.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        })];
        if self.settings.view_screens {
            tools.push(json!({
                "name": "screen_info",
                "description": "Connect to a saved host over VNC with its stored password \
                    and report the desktop name and resolution. Sends no input.",
                "inputSchema": host_arguments,
                "annotations": read_only,
            }));
            tools.push(json!({
                "name": "screenshot",
                "description": "Connect to a saved host over VNC with its stored password \
                    and return its screen as an image. Sends no input. After a first full \
                    screenshot, changes_only returns just the areas that changed, which \
                    costs far less.",
                "inputSchema": host_arguments,
                "annotations": read_only,
            }));
        }
        if self.settings.send_input {
            tools.push(json!({
                "name": "click",
                "description": format!("Click on a saved host's screen at a pixel position \
                    (0,0 is the top left corner).{after}"),
                "inputSchema": with_host(json!({
                    "x": { "type": "integer", "minimum": 0 },
                    "y": { "type": "integer", "minimum": 0 },
                    "button": {
                        "type": "string",
                        "enum": ["left", "right", "double"],
                        "description": "Defaults to left; double is a left double-click."
                    },
                    "only_if_unchanged": {
                        "type": "boolean",
                        "description": "Do it only if the screen still looks as in the \
                            last picture you were shown of this host; otherwise nothing is \
                            done. Needs view_screens."
                    }
                }), &["x", "y"]),
                "annotations": acts,
            }));
            tools.push(json!({
                "name": "type_text",
                "description": format!("Type text on a saved host, as if on its keyboard. \
                    A line break in the text presses Enter and a tab presses Tab.{after}"),
                "inputSchema": with_host(json!({
                    "text": { "type": "string", "maxLength": MAX_TYPED },
                    "only_if_unchanged": {
                        "type": "boolean",
                        "description": "Do it only if the screen still looks as in the \
                            last picture you were shown of this host; otherwise nothing is \
                            done. Needs view_screens."
                    }
                }), &["text"]),
                "annotations": acts,
            }));
            tools.push(json!({
                "name": "press_key",
                "description": format!("Press one key on a saved host, optionally with \
                    modifiers: \"Enter\", \"Escape\", \"F5\", \"Down\", \"a\", \
                    \"Ctrl+c\", \"Alt+F4\". With \"times\" the key is pressed that \
                    often in one call.{after}"),
                "inputSchema": with_host(json!({
                    "key": { "type": "string" },
                    "times": { "type": "integer", "minimum": 1, "maximum": MAX_PRESSES },
                    "only_if_unchanged": {
                        "type": "boolean",
                        "description": "Do it only if the screen still looks as in the \
                            last picture you were shown of this host; otherwise nothing is \
                            done. Needs view_screens."
                    }
                }), &["key"]),
                "annotations": acts,
            }));
        }
        let account = json!({
            "account": {
                "type": "string",
                "description": "Optional: user name of one of the host's SFTP accounts, \
                    from list_hosts. Defaults to the first."
            }
        });
        let with_account = |extra: Value, required: &[&str]| {
            let mut merged = account.clone();
            if let (Some(merged), Some(extra)) = (merged.as_object_mut(), extra.as_object()) {
                merged.extend(extra.clone());
            }
            with_host(merged, required)
        };
        if self.settings.read_files {
            tools.push(json!({
                "name": "list_files",
                "description": "List a folder on a saved host over SFTP: names, sizes, \
                    which are folders, and modification times.",
                "inputSchema": with_account(json!({
                    "path": { "type": "string", "description": "Full remote path; defaults to /." }
                }), &[]),
                "annotations": read_only,
            }));
            tools.push(json!({
                "name": "read_text_file",
                "description": format!("Return the text of a file on a saved host, up to {} KiB. \
                    For larger or binary files use download_file.", MAX_TEXT_BYTES / 1024),
                "inputSchema": with_account(json!({
                    "path": { "type": "string", "description": "Full remote path." }
                }), &["path"]),
                "annotations": read_only,
            }));
            tools.push(json!({
                "name": "download_file",
                "description": "Copy a file from a saved host into OptiVNC's exchange folder \
                    on the user's computer and return where it was saved. A file already \
                    there is not replaced.",
                "inputSchema": with_account(json!({
                    "path": { "type": "string", "description": "Full remote path." }
                }), &["path"]),
                "annotations": { "readOnlyHint": false, "destructiveHint": false },
            }));
        }
        if self.settings.write_files {
            tools.push(json!({
                "name": "upload_file",
                "description": "Copy a file from OptiVNC's exchange folder to a saved host. \
                    Only files inside that folder can be sent, and a remote file that \
                    already exists is not replaced.",
                "inputSchema": with_account(json!({
                    "file": {
                        "type": "string",
                        "description": "Path of the file inside the exchange folder, \
                            such as \"Tower/settings.csv\"."
                    },
                    "remote_path": { "type": "string", "description": "Full remote path to create." }
                }), &["file", "remote_path"]),
                "annotations": { "readOnlyHint": false, "destructiveHint": false },
            }));
        }
        if self.settings.run_macros || self.settings.edit_macros {
            tools.push(json!({
                "name": "list_macros",
                "description": "List the macros in OptiVNC's macros folder.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": read_only,
            }));
        }
        if self.settings.run_macros {
            tools.push(json!({
                "name": "run_macro",
                "description": format!("Run one of the user's macros (a recorded sequence \
                    of input) on a saved host. Take the name from list_macros.{after}"),
                "inputSchema": with_host(json!({
                    "macro": { "type": "string", "description": "Name from list_macros." }
                }), &["macro"]),
                "annotations": acts,
            }));
        }
        if self.settings.edit_macros && self.settings.send_input {
            tools.push(json!({
                "name": "save_recording",
                "description": "Save the clicks and keys you sent to a saved host in this \
                    session as a macro, so the same route is one run_macro call next time. \
                    Where you may see the screen, each click first checks that its spot \
                    still looks as it did and the macro stops if not. Typed text is left out \
                    unless asked for. What was saved is forgotten afterwards.",
                "inputSchema": with_host(json!({
                    "name": { "type": "string", "description": "The new macro's name." },
                    "last": {
                        "type": "integer", "minimum": 1,
                        "description": "Only this many of the latest actions. Default: all \
                            since the server started or the last save."
                    },
                    "with_typed_text": {
                        "type": "boolean",
                        "description": "Store text sent with type_text in the macro file. \
                            Never for a password. Default false."
                    },
                    "replace": {
                        "type": "boolean",
                        "description": "Must be true to change a macro that already exists."
                    }
                }), &["name"]),
                "annotations": { "readOnlyHint": false, "destructiveHint": false },
            }));
        }
        if self.settings.edit_macros {
            tools.push(json!({
                "name": "read_macro",
                "description": "Return a macro from OptiVNC's macros folder as JSON: its \
                    name as list_macros gives it, its steps, subroutines and the screen \
                    size it was recorded at.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Name from list_macros." }
                    },
                    "required": ["name"],
                    "additionalProperties": false
                },
                "annotations": read_only,
            }));
            tools.push(json!({
                "name": "save_macro",
                "description": format!("Create a macro in OptiVNC's macros folder, or with \
                    replace change one that is there: the whole macro is written, so to edit, \
                    read it with read_macro and send it back changed. {MACRO_FORMAT}"),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "The macro's name, which is its file name: to \
                                change a macro, the name list_macros gives it."
                        },
                        "steps": {
                            "type": "array",
                            "items": { "type": "object" },
                            "description": "The steps, in order."
                        },
                        "subs": {
                            "type": "array",
                            "items": { "type": "object" },
                            "description": "Optional subroutines for call_sub: {name, steps} each."
                        },
                        "record_w": {
                            "type": "integer",
                            "description": "Optional: width in pixels of the screen the \
                                positions were taken from, as screen_info reports it."
                        },
                        "record_h": { "type": "integer", "description": "Optional: its height." },
                        "replace": {
                            "type": "boolean",
                            "description": "Must be true to change a macro that already \
                                exists. Default false."
                        }
                    },
                    "required": ["name", "steps"],
                    "additionalProperties": false
                },
                "annotations": acts,
            }));
        }
        // The tools of extensions send input, so they are offered with it.
        if self.settings.send_input {
            let offered = self.extensions.iter().flat_map(|extension| extension.tools());
            for tool in offered {
                let taken = !tool.fits()
                    || tools.iter().any(|known| known["name"] == tool.name.as_str());
                if taken {
                    continue;
                }
                let required: Vec<&str> = tool.required.iter().map(String::as_str).collect();
                tools.push(json!({
                    "name": tool.name,
                    "description": format!("{}{after}", tool.description),
                    "inputSchema": with_host(tool.properties, &required),
                    "annotations": acts,
                }));
            }
        }
        if self.settings.view_screens {
            // Every tool that returns the screen takes the same options.
            let options = json!({
                "changes_only": {
                    "type": "boolean",
                    "description": "Return only the areas that changed since the last \
                        picture of this host (or a note that nothing did), each with its \
                        position. The whole screen comes back when there is nothing to \
                        compare with or most of it changed. Default false."
                },
                "format": {
                    "type": "string",
                    "enum": ["png", "jpeg"],
                    "description": "png (default, exact) or jpeg (much smaller for \
                        photographic screens, slightly blurred)."
                },
                "scale": {
                    "type": "number",
                    "minimum": 0.25,
                    "maximum": 1,
                    "description": "Shrink the picture, e.g. 0.5 for half size. Positions \
                        for click stay in real screen pixels. Default 1."
                }
            });
            for tool in &mut tools {
                let pictured = matches!(
                    tool["name"].as_str(),
                    Some("screenshot" | "click" | "type_text" | "press_key" | "run_macro")
                ) || tool["name"]
                    .as_str()
                    .is_some_and(|name| self.extension(name).is_some());
                if let (true, Some(properties), Some(options)) = (
                    pictured,
                    tool["inputSchema"]["properties"].as_object_mut(),
                    options.as_object(),
                ) {
                    properties.extend(options.clone());
                }
            }
        }
        tools
    }

    /// The screen `shown` at `at`, as the call asked for it: the whole of
    /// it, or what changed since the last one shown of that address.
    fn show(&self, at: &str, shown: &Screen, view: ViewOptions) -> ToolResult {
        let frame = Frame {
            width: shown.width,
            height: shown.height,
            rgba: shown.rgba.clone(),
        };
        let (width, height) = (shown.width, shown.height);
        let change = if view.changes_only {
            changes(self.shown.borrow().get(at), &frame)
        } else {
            Change::Everything
        };
        let image = |area: Option<Area>| -> Result<(Value, u32, u32), String> {
            let picture = encode(&frame, area, view.scale, view.format)?;
            Ok((
                json!({
                    "type": "image",
                    "data": base64::engine::general_purpose::STANDARD.encode(&picture.bytes),
                    "mimeType": view.format.mime(),
                }),
                picture.width,
                picture.height,
            ))
        };
        let scaled = if view.scale < 1.0 {
            format!(
                " Pictures are shrunk to {:.0}% of their size; positions for click are in \
                 real screen pixels.",
                view.scale * 100.0
            )
        } else {
            String::new()
        };
        let content = match &change {
            Change::Nothing => vec![text(format!(
                "Nothing on the {width}×{height} screen changed since the last picture."
            ))],
            Change::Everything => {
                let (picture, _, _) = image(None)?;
                let why = if view.changes_only {
                    " (there was no earlier picture to compare with, or most of it changed)"
                } else {
                    ""
                };
                vec![
                    text(format!("The whole {width}×{height} screen{why}.{scaled}")),
                    picture,
                ]
            }
            Change::Areas(areas) => {
                let mut content = vec![text(format!(
                    "{} area(s) changed since the last picture; the rest of the \
                     {width}×{height} screen is as it was.{scaled}",
                    areas.len()
                ))];
                for (index, area) in areas.iter().enumerate() {
                    let (picture, _, _) = image(Some(*area))?;
                    content.push(text(format!(
                        "Area {}: left {}, top {}, {}×{} pixels.",
                        index + 1,
                        area.x,
                        area.y,
                        area.width,
                        area.height
                    )));
                    content.push(picture);
                }
                content
            }
        };
        // What the next comparison is made with is what was sent, not what
        // was seen: a change too small to report must stay visible to later
        // comparisons, or a slow fade would never be reported at all.
        let mut sent = self.shown.borrow_mut();
        match (&change, sent.get_mut(at)) {
            (Change::Nothing, _) => {}
            (Change::Areas(areas), Some(sent)) => {
                for area in areas {
                    sent.copy_area(&frame, *area);
                }
            }
            _ => {
                sent.insert(at.to_string(), frame);
            }
        }
        Ok(content)
    }

    /// Whether `settings` allow `tool`, with what the tool does and the
    /// key that allows it. `None` for a tool that needs no permission.
    fn permission(settings: &McpSettings, tool: &str) -> Option<(bool, &'static str, &'static str)> {
        Some(match tool {
            "screen_info" | "screenshot" => {
                (settings.view_screens, "Looking at screens", "view_screens")
            }
            "click" | "type_text" | "press_key" => {
                (settings.send_input, "Sending input", "send_input")
            }
            "list_macros" => (
                settings.run_macros || settings.edit_macros,
                "Running macros",
                "run_macros",
            ),
            "run_macro" => (settings.run_macros, "Running macros", "run_macros"),
            "read_macro" | "save_macro" | "save_recording" => {
                (settings.edit_macros, "Reading and changing macros", "edit_macros")
            }
            "list_files" | "read_text_file" | "download_file" => {
                (settings.read_files, "Reading files", "read_files")
            }
            "upload_file" => (settings.write_files, "Sending files", "write_files"),
            _ => return None,
        })
    }

    /// Why a tool is refused, when its permission is off on every host.
    fn refusal(&self, tool: &str) -> Option<String> {
        let (allowed, what, key) = self.needs(&self.settings, tool)?;
        (!allowed).then(|| {
            format!(
                "{what} is turned off. The user can allow it with `{key} = true` under \
                 `[mcp]` in {}.",
                crate::modules::MODULES_FILE
            )
        })
    }

    /// The action a tool call asks for.
    fn action(tool: &str, arguments: &Value) -> Result<(Action, String), String> {
        let word = |name: &str| arguments.get(name).and_then(Value::as_str);
        match tool {
            "click" => {
                let pixel = |name: &str| {
                    arguments
                        .get(name)
                        .and_then(Value::as_u64)
                        .and_then(|value| u16::try_from(value).ok())
                        .ok_or_else(|| format!("\"{name}\" must be a pixel position."))
                };
                let (x, y) = (pixel("x")?, pixel("y")?);
                let kind = match optional_text(arguments, "button")?.unwrap_or("left") {
                    "left" => Click::Left,
                    "right" => Click::Right,
                    "double" => Click::Double,
                    other => return Err(format!("\"{other}\" is not left, right or double.")),
                };
                let done = match kind {
                    Click::Left => "Clicked",
                    Click::Right => "Right-clicked",
                    Click::Double => "Double-clicked",
                };
                Ok((Action::Click { x, y, kind }, format!("{done} ({x},{y})")))
            }
            "type_text" => {
                let typed = word("text").filter(|typed| !typed.is_empty()).ok_or("Give the \"text\" to type.")?;
                // Line breaks and tabs have a key; the others do not.
                if typed.chars().any(|c| c.is_control() && !"\n\r\t".contains(c)) {
                    return Err("\"text\" holds a control character that no key types.".into());
                }
                let length = typed.chars().count();
                if length > MAX_TYPED {
                    return Err(format!("At most {MAX_TYPED} characters per call; this has {length}."));
                }
                // Only the length is repeated: typed text may be a secret.
                Ok((Action::Type(typed.to_string()), format!("Typed {length} character(s)")))
            }
            "press_key" => {
                let spelled = word("key").ok_or("Give the \"key\" to press.")?;
                let (modifiers, key) = parse_keys(spelled)?;
                let times = match arguments.get("times") {
                    None => 1,
                    Some(times) => times
                        .as_u64()
                        .filter(|times| (1..=MAX_PRESSES).contains(times))
                        .ok_or_else(|| format!("\"times\" must be from 1 to {MAX_PRESSES}."))?
                        as u16,
                };
                let how_often = if times == 1 { String::new() } else { format!(" {times} times") };
                Ok((
                    Action::Key { modifiers, key, times },
                    format!("Pressed {}{how_often}", spelled.trim()),
                ))
            }
            _ => {
                let name = word("macro").map(str::trim).filter(|name| !name.is_empty())
                    .ok_or("Give the name of the \"macro\" to run.")?;
                Ok((Action::Macro(name.to_string()), format!("Ran macro \"{name}\"")))
            }
        }
    }

    /// Do what an input or macro tool asks, and answer with what was done
    /// and, if the assistant may look, the screen afterwards.
    fn act(&self, tool: &str, arguments: &Value) -> ToolResult {
        let (mut action, done) = Self::action(tool, arguments)?;
        if let Action::Macro(asked) = &action {
            // Only a macro the folder really holds, under its own spelling.
            let found = self
                .known_macro(asked)?
                .ok_or_else(|| format!("There is no macro \"{asked}\". Use a name from list_macros."))?;
            action = Action::Macro(found);
        }
        let view = ViewOptions::parse(arguments)?;
        let guarded = match arguments.get("only_if_unchanged") {
            None => false,
            Some(Value::Bool(wanted)) => *wanted,
            Some(_) => return Err("\"only_if_unchanged\" must be true or false.".into()),
        };
        let (host, address) = self.pick(tool, arguments)?;
        let at = format!("{} ({}:{})", host.nickname, address.host, address.vnc_port);
        let on = self.on(&host);
        if guarded && !on.view_screens {
            return Err(format!(
                "\"only_if_unchanged\" compares with a picture, and looking at screens is \
                 turned off on \"{}\".",
                host.nickname
            ));
        }
        let mut was: Option<Screen> = None;
        let mut before = |now: &Screen| -> Result<(), String> {
            if guarded {
                let shown = self.shown.borrow();
                let last = shown.get(&at).ok_or(
                    "No picture of this screen was shown yet. Take a screenshot first; \
                     nothing was done.",
                )?;
                // A screen of another size is another screen, whatever
                // its bytes compare as.
                if (last.width, last.height) != (now.width, now.height)
                    || differing(&last.rgba, &now.rgba) > SAME_SCREEN
                {
                    return Err(
                        "The screen is no longer as in the last picture. Nothing was done; \
                         take a screenshot and decide again."
                            .into(),
                    );
                }
            }
            was = Some(now.clone());
            Ok(())
        };
        let visited =
            self.backend
                .visit(&address.host, address.vnc_port, Some(&action), &mut before);
        let shown = match visited {
            Ok(shown) => {
                if self.settings.edit_macros {
                    self.record(&at, &action, was.as_ref(), on.view_screens);
                }
                shown
            }
            Err(failed) => {
                // What reached the host happened, though the call failed.
                if let (true, Some(sent)) = (self.settings.edit_macros, &failed.sent) {
                    self.record(&at, sent, was.as_ref(), on.view_screens);
                }
                if failed.quotes_screen && !on.view_screens {
                    return Err(format!(
                        "On {at}: the macro stopped before its end. Why is not told, because \
                         looking at screens is turned off there."
                    ));
                }
                return Err(failed.message);
            }
        };
        // Said in words, so a look at the picture is not needed to know
        // that a press did nothing.
        let unchanged = on.view_screens
            && was.is_some_and(|was| {
                (was.width, was.height) == (shown.width, shown.height)
                    && differing(&was.rgba, &shown.rgba) == 0.0
            });
        let dead = if unchanged { " The screen did not change." } else { "" };
        let mut content = vec![text(format!("{done} on {at}.{dead}"))];
        if on.view_screens {
            content.extend(self.show(&at, &shown, view)?);
        }
        Ok(content)
    }

    fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or((-32602, "tools/call needs a tool name.".to_string()))?;
        let empty = json!({});
        let arguments = params.get("arguments").unwrap_or(&empty);
        let outcome: ToolResult = match name {
            "list_hosts" => self.list_hosts(),
            tool if self.refusal(tool).is_some() => Err(self.refusal(tool).unwrap_or_default()),
            tool if self.extension(tool).is_some() => self.extend(tool, arguments),
            "click" | "type_text" | "press_key" | "run_macro" => self.act(name, arguments),
            "list_files" | "read_text_file" | "download_file" | "upload_file" => {
                self.files(name, arguments)
            }
            "read_macro" => self.read_macro(arguments),
            "save_macro" => self.save_macro(arguments),
            "save_recording" => self.save_recording(arguments),
            "list_macros" => self.backend.macros().map(|names| {
                vec![text(if names.is_empty() {
                    "The macros folder holds no macros.".to_string()
                } else {
                    names.join("\n")
                })]
            }),
            "screen_info" => self.screen(name, arguments, None).map(|(shown, at, _)| {
                vec![text(format!(
                    "{at}: desktop \"{}\", {}×{} pixels",
                    shown.name, shown.width, shown.height
                ))]
            }),
            "screenshot" => ViewOptions::parse(arguments).and_then(|view| {
                let (shown, at, _) = self.screen(name, arguments, None)?;
                let mut content = vec![text(format!("{at}: desktop \"{}\"", shown.name))];
                content.extend(self.show(&at, &shown, view)?);
                Ok(content)
            }),
            _ => return Err((-32602, format!("Unknown tool \"{name}\"."))),
        };
        // A tool that could not do its work still answers, flagged, so the
        // assistant can read why and try something else.
        Ok(match outcome {
            Ok(content) => json!({ "content": content, "isError": false }),
            Err(message) => json!({ "content": [text(message)], "isError": true }),
        })
    }

    /// The macro the folder holds under `asked`, in its own spelling: the
    /// one spelled exactly so, or else the only one that differs in case.
    /// Where several differ only in case, none is guessed.
    fn known_macro(&self, asked: &str) -> Result<Option<String>, String> {
        let mut known = self.backend.macros()?;
        if known.iter().any(|name| name == asked) {
            return Ok(Some(asked.to_string()));
        }
        known.retain(|name| name.eq_ignore_ascii_case(asked));
        if known.len() > 1 {
            return Err(format!(
                "\"{asked}\" could be any of the macros {}. Spell the name exactly as \
                 list_macros does.",
                known.join(", ")
            ));
        }
        Ok(known.pop())
    }

    fn read_macro(&self, arguments: &Value) -> ToolResult {
        let asked = arguments
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let found = self
            .known_macro(asked)?
            .ok_or_else(|| format!("There is no macro \"{asked}\". Use a name from list_macros."))?;
        let stored = self.backend.macro_text(&found)?;
        // A macro is saved under its file's name. The name stored inside
        // the file may differ, and sent back it would name another file.
        let shown = match serde_json::from_str::<Value>(&stored) {
            Ok(Value::Object(mut read)) => {
                read.insert("name".into(), json!(found));
                serde_json::to_string_pretty(&read).map_err(|error| error.to_string())?
            }
            _ => stored,
        };
        Ok(vec![text(shown)])
    }

    /// Remember input that was sent, as the macro steps that repeat it.
    /// `before` is the screen the input was sent to; where the assistant
    /// may see it (`visible`), a click first checks that its spot looks
    /// the same.
    fn record(&self, at: &str, action: &Action, before: Option<&Screen>, visible: bool) {
        // A macro that was run, or what a tool of an extension sent, is
        // not input of the assistant's own, and leaves what was recorded
        // as it is.
        let (false, Some(before)) =
            (matches!(action, Action::Macro(_) | Action::Inputs(_)), before)
        else {
            return;
        };
        let mut recorded = self.recorded.borrow_mut();
        let recording = recorded.entry(at.to_string()).or_default();
        // Positions on another screen size are not the same route.
        if (recording.width, recording.height) != (before.width, before.height) {
            *recording = Recording { width: before.width, height: before.height, actions: Vec::new() };
        }
        let mut typed = None;
        let mut steps = Vec::new();
        match action {
            Action::Click { x, y, kind } => {
                let (width, height) = (before.width as u32, before.height as u32);
                let area = Area {
                    x: (*x as u32).saturating_sub(CHECKED.0 / 2).min(width.saturating_sub(CHECKED.0)),
                    y: (*y as u32).saturating_sub(CHECKED.1 / 2).min(height.saturating_sub(CHECKED.1)),
                    width: CHECKED.0.min(width),
                    height: CHECKED.1.min(height),
                };
                let cut = visible
                    .then(|| {
                        let frame = Frame {
                            width: before.width,
                            height: before.height,
                            rgba: before.rgba.clone(),
                        };
                        encode(&frame, Some(area), 1.0, Format::Png).ok()
                    })
                    .flatten();
                if let Some(cut) = cut {
                    steps.push(json!({
                        "type": "verify_region_image",
                        "x": area.x, "y": area.y, "w": area.width, "h": area.height,
                        "reference_png": base64::engine::general_purpose::STANDARD.encode(&cut.bytes),
                        "tolerance": 48, "match_pct": 0.9, "timeout_ms": CHECK_TIMEOUT_MS,
                        "label": format!("before the click at ({x},{y})"),
                    }));
                }
                let kind = match kind {
                    Click::Left => "click",
                    Click::Right => "right_click",
                    Click::Double => "double_click",
                };
                steps.push(json!({ "type": kind, "x": x, "y": y }));
            }
            Action::Type(text) => {
                typed = Some(text.chars().count());
                steps.push(json!({ "type": "type_text", "text": text }));
            }
            Action::Key { modifiers, key, times } => {
                let press = if modifiers.is_empty() {
                    json!({ "type": "key_press", "keysym": key })
                } else {
                    json!({ "type": "key_combo", "modifiers": modifiers, "key": key })
                };
                if *times > 1 {
                    steps.push(json!({
                        "type": "repeat", "count": times,
                        "steps": [press, { "type": "wait_ms", "ms": 120 }],
                    }));
                } else {
                    steps.push(press);
                }
            }
            Action::Macro(_) | Action::Inputs(_) => return,
        }
        // As long as the server itself gives a host to react.
        steps.push(json!({ "type": "wait_ms", "ms": 600 }));
        recording.actions.push(Recorded { steps, typed });
        if recording.actions.len() > MAX_RECORDED {
            recording.actions.remove(0);
        }
    }

    /// Save the input sent to a host in this session as a macro.
    fn save_recording(&self, arguments: &Value) -> ToolResult {
        let flag = |name: &str| match arguments.get(name) {
            None => Ok(false),
            Some(Value::Bool(wanted)) => Ok(*wanted),
            Some(_) => Err(format!("\"{name}\" must be true or false.")),
        };
        let with_text = flag("with_typed_text")?;
        let (host, address) = self.pick("save_recording", arguments)?;
        // A recording is input to this host: it takes leave to send that.
        if let Some((false, what, key)) = Self::permission(&self.on(&host), "click") {
            return Err(format!(
                "{what} is turned off for \"{}\". The user can allow it with `{key} = true` \
                 under `[mcp.hosts.\"{}\"]` in {}.",
                host.nickname,
                host.nickname,
                crate::modules::MODULES_FILE
            ));
        }
        let at = format!("{} ({}:{})", host.nickname, address.host, address.vnc_port);
        let (steps, width, height, count) = {
            let recorded = self.recorded.borrow();
            let recording = recorded.get(&at).filter(|recording| !recording.actions.is_empty()).ok_or(
                "No input was sent to this host since the server started or since the last \
                 recording was saved. Nothing was saved.",
            )?;
            let have = recording.actions.len();
            let count = match arguments.get("last") {
                None => have,
                Some(last) => last
                    .as_u64()
                    .filter(|last| (1..=have as u64).contains(last))
                    .ok_or_else(|| format!("\"last\" must be from 1 to {have}, the number of actions remembered."))?
                    as usize,
            };
            let mut steps = Vec::new();
            for action in &recording.actions[have - count..] {
                match action.typed {
                    Some(length) if !with_text => steps.push(json!({
                        "type": "comment",
                        "text": format!("Here {length} character(s) were typed; the text was left out."),
                    })),
                    _ => steps.extend(action.steps.iter().cloned()),
                }
            }
            (steps, recording.width, recording.height, count)
        };
        let mut file = json!({ "name": arguments.get("name"), "steps": steps, "record_w": width, "record_h": height });
        if let Some(replace) = arguments.get("replace") {
            file["replace"] = replace.clone();
        }
        let mut saved = self.save_macro(&file)?;
        // Written: only now, and only what was saved, is forgotten.
        if let Some(recording) = self.recorded.borrow_mut().get_mut(&at) {
            let left = recording.actions.len().saturating_sub(count);
            recording.actions.truncate(left);
        }
        saved.push(text(format!(
            "It holds the last {count} action(s) on {at}, recorded on a {width}×{height} screen."
        )));
        Ok(saved)
    }

    fn save_macro(&self, arguments: &Value) -> ToolResult {
        let name = macro_name(arguments)?;
        let replace = match arguments.get("replace") {
            None => false,
            Some(Value::Bool(replace)) => *replace,
            Some(_) => return Err("\"replace\" must be true or false.".into()),
        };
        let existing = self.known_macro(&name)?;
        if existing.is_some() && !replace {
            return Err(format!(
                "A macro \"{name}\" already exists and was not changed. To change it, \
                 call save_macro with \"replace\": true."
            ));
        }
        // An existing macro keeps its file, and so its spelling.
        let name = existing.clone().unwrap_or(name);
        let (file, steps) = macro_file(&name, arguments)?;
        self.backend.write_macro(&name, &file, existing.is_some())?;
        let done = if existing.is_some() { "Replaced" } else { "Created" };
        Ok(vec![text(format!("{done} macro \"{name}\" with {steps} step(s)."))])
    }

    fn list_hosts(&self) -> ToolResult {
        let hosts = self.visible_hosts()?;
        if hosts.is_empty() {
            return Ok(vec![text("No hosts are saved in OptiVNC.")]);
        }
        let listed: Vec<Value> = hosts
            .iter()
            .map(|host| {
                let mut listed = json!({
                    "nickname": host.nickname,
                    "addresses": host.addresses.iter().map(|a| json!({
                        "host": a.host,
                        "vnc_port": a.vnc_port,
                        "sftp_port": a.sftp_port,
                    })).collect::<Vec<_>>(),
                    "sftp_accounts": host.accounts,
                });
                // Where hosts differ, each says what may be done on it.
                if !self.allowed.hosts.is_empty() {
                    let on = self.on(host);
                    let allowed: Vec<&str> = [
                        (on.view_screens, "view_screens"),
                        (on.send_input, "send_input"),
                        (on.run_macros, "run_macros"),
                        (on.read_files, "read_files"),
                        (on.write_files, "write_files"),
                    ]
                    .into_iter()
                    .filter_map(|(allowed, key)| allowed.then_some(key))
                    .collect();
                    listed["allowed"] = json!(allowed);
                }
                listed
            })
            .collect();
        let pretty = serde_json::to_string_pretty(&listed).map_err(|e| e.to_string())?;
        Ok(vec![text(pretty)])
    }

    /// The screen of the saved host the arguments name, "nickname
    /// (host:port)" for the answer, and what is allowed on that host.
    fn screen(
        &self,
        tool: &str,
        arguments: &Value,
        action: Option<&Action>,
    ) -> Result<(Screen, String, McpSettings), String> {
        let (host, address) = self.pick(tool, arguments)?;
        let shown = self
            .backend
            .visit(&address.host, address.vnc_port, action, &mut |_| Ok(()))?;
        Ok((
            shown,
            format!("{} ({}:{})", host.nickname, address.host, address.vnc_port),
            self.on(&host),
        ))
    }

    /// What a file tool asks for, done over SFTP on the saved host and
    /// account the arguments name.
    fn files(&self, tool: &str, arguments: &Value) -> ToolResult {
        let job = match tool {
            "list_files" if arguments.get("path").is_none() => FileJob::List("/".into()),
            "list_files" => FileJob::List(remote_path(arguments, "path")?),
            "read_text_file" => FileJob::ReadText(remote_path(arguments, "path")?),
            "download_file" => FileJob::Download(remote_path(arguments, "path")?),
            _ => {
                let local = arguments
                    .get("file")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|file| !file.is_empty())
                    .ok_or("Give the \"file\" inside the exchange folder to send.")?;
                FileJob::Upload {
                    local: local.to_string(),
                    remote: remote_path(arguments, "remote_path")?,
                }
            }
        };
        let (host, address) = self.pick(tool, arguments)?;
        let username = match optional_text(arguments, "account")? {
            None => host.accounts.first(),
            Some(asked) => host.accounts.iter().find(|name| *name == asked.trim()),
        }
        .ok_or_else(|| {
            if host.accounts.is_empty() {
                format!(
                    "\"{}\" has no SFTP account. The user has to save one in OptiVNC first.",
                    host.nickname
                )
            } else {
                format!(
                    "\"{}\" has no such account. Its accounts: {}.",
                    host.nickname,
                    host.accounts.join(", ")
                )
            }
        })?;
        let at = FileTarget {
            nickname: host.nickname.clone(),
            host: address.host.clone(),
            sftp_port: address.sftp_port,
            username: username.clone(),
        };
        let place = format!("{username}@{} ({}:{})", at.nickname, at.host, at.sftp_port);
        Ok(vec![text(match (self.backend.files(&at, &job)?, &job) {
            (FileOutcome::Listing(entries), FileJob::List(path)) => {
                let listed: Vec<Value> = entries
                    .iter()
                    .map(|entry| {
                        json!({
                            "name": entry.name,
                            "folder": entry.is_dir,
                            "size": entry.size,
                            "modified_unix": entry.modified,
                        })
                    })
                    .collect();
                format!(
                    "{path} on {place}, {} entries:\n{}",
                    listed.len(),
                    serde_json::to_string_pretty(&listed).map_err(|e| e.to_string())?
                )
            }
            (FileOutcome::Text(content), _) => content,
            (FileOutcome::Saved { local, bytes }, FileJob::Download(path)) => format!(
                "Downloaded {path} from {place}: {bytes} bytes, saved as {}.",
                local.display()
            ),
            (FileOutcome::Sent { bytes }, FileJob::Upload { local, remote }) => {
                format!("Uploaded {local} to {remote} on {place}: {bytes} bytes.")
            }
            _ => return Err("The file operation answered with something else.".into()),
        })])
    }

    /// The saved host and the address of it the arguments name, if `tool`
    /// is allowed on that host. A hidden host is as good as not saved.
    fn pick(&self, tool: &str, arguments: &Value) -> Result<(HostView, AddressView), String> {
        let wanted = arguments
            .get("host")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .ok_or("Give the nickname of a saved host as \"host\".")?;
        let hosts = self.visible_hosts()?;
        let host = hosts
            .iter()
            .find(|host| host.nickname == wanted)
            .or_else(|| {
                hosts
                    .iter()
                    .find(|host| host.nickname.eq_ignore_ascii_case(wanted))
            })
            .ok_or_else(|| {
                format!("No saved host is called \"{wanted}\". Use a nickname from list_hosts.")
            })?;
        let on = self.on(host);
        if let Some((false, what, key)) = self.needs(&on, tool) {
            return Err(format!(
                "{what} is turned off for \"{}\". The user can allow it with `{key} = true` \
                 under `[mcp.hosts.\"{}\"]` in {}.",
                host.nickname,
                host.nickname,
                crate::modules::MODULES_FILE
            ));
        }
        let spelled = |a: &AddressView| format!("{}:{}", a.host, a.vnc_port);
        let address = match optional_text(arguments, "address")? {
            None => host.addresses.first(),
            Some(asked) => host
                .addresses
                .iter()
                .find(|a| spelled(a).eq_ignore_ascii_case(asked.trim())),
        }
        .ok_or_else(|| {
            format!(
                "\"{}\" has no such address. Its addresses: {}.",
                host.nickname,
                host.addresses
                    .iter()
                    .map(spelled)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        Ok((host.clone(), address.clone()))
    }
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

// ── The real backend ─────────────────────────────────────────────────────────

/// A read-only view of the settings the GUI stored, enough for
/// [`crate::hosts::HostList::load`].
struct StoredSettings(std::collections::HashMap<String, String>);

impl eframe::Storage for StoredSettings {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, _key: &str, _value: String) {}
    fn remove_string(&mut self, _key: &str) {}
    fn flush(&mut self) {}
}

/// The user's saved hosts and their screens. Reads OptiVNC's settings
/// folder; writes nothing.
pub struct Saved {
    folder: std::path::PathBuf,
    runtime: tokio::runtime::Runtime,
    /// How long a connection is kept for the next call.
    keep: std::time::Duration,
    /// Connections kept open, by `host:port`, with when each was last used.
    kept: Kept,
}

type Kept = std::sync::Arc<
    std::sync::Mutex<
        std::collections::HashMap<
            String,
            (crate::automation::VncSession, std::time::Instant, crate::vnc::TlsPolicy),
        >,
    >,
>;

/// How long a connection is kept for the next call unless the settings
/// say otherwise.
pub const KEEP_CONNECTED: std::time::Duration = std::time::Duration::from_secs(120);
/// The shortest and longest wait for a screen to come to rest after input.
const SETTLE_AT_MOST: std::time::Duration = std::time::Duration::from_secs(4);
/// How long a screen has to stay as it is to count as at rest.
const QUIET: u64 = 300;
/// How long a kept connection gets to send its whole screen afresh.
const FRESH: u64 = 5000;

/// Why there is no password for `login`, and what helps if none is stored.
fn no_password(error: &keyring::Error, login: &str, remedy: &str) -> String {
    match error {
        keyring::Error::NoEntry => format!("No password is stored for {login}. {remedy}"),
        error => format!(
            "The password for {login} cannot be read: the system's password store is not \
             available ({error})."
        ),
    }
}
/// The pause between the presses of a repeated key.
const BETWEEN_PRESSES: std::time::Duration = std::time::Duration::from_millis(120);

/// How long a host gets to connect and send its first picture.
const SCREEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);

/// How long a visit that does `action` may take. A macro may wait for things
/// on screen; anything else is quick.
fn patience(action: Option<&Action>) -> std::time::Duration {
    match action {
        Some(Action::Macro(_) | Action::Inputs(_)) => MACRO_TIMEOUT,
        Some(Action::Type(typed)) => SCREEN_TIMEOUT + PER_CHARACTER * typed.chars().count() as u32,
        _ => SCREEN_TIMEOUT,
    }
}

/// How much longer each character of a text may take; typing one takes 30 ms.
const PER_CHARACTER: std::time::Duration = std::time::Duration::from_millis(60);
/// How long a macro may run.
const MACRO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
/// How long a host gets to react to input before its screen is read.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(600);
/// The folder, inside the settings folder, whose macros may be run.
pub const MACROS_FOLDER: &str = "macros";
/// The folder, inside the settings folder, that downloads are saved in
/// and uploads are taken from. No other local file is read or written.
pub const EXCHANGE_FOLDER: &str = "exchange";

/// The SSH host keys the user accepted in the GUI, by `host:port`.
#[derive(Default, serde::Deserialize)]
struct HostKeyPins {
    #[serde(default)]
    host_keys: std::collections::BTreeMap<String, String>,
}

/// Accept exactly the key the user accepted, by SHA-256 fingerprint.
struct PinnedKey(String);

impl crate::ssh::HostKeyPolicy for PinnedKey {
    fn check(&self, _host: &str, _port: u16, key: &crate::ssh::PublicKey) -> bool {
        key.fingerprint(crate::ssh::HashAlg::Sha256).to_string() == self.0
    }
}

/// `name` made safe as one file or folder name on any system.
fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') {
        "_".into()
    } else {
        cleaned
    }
}

/// Where a download of `remote` from the host `nickname` is saved: a
/// folder per host inside the exchange folder, under the file's own name.
fn download_destination(
    exchange: &std::path::Path,
    nickname: &str,
    remote: &str,
) -> Result<std::path::PathBuf, String> {
    let name = remote.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if name.is_empty() || name == "." || name == ".." {
        return Err(format!("{remote} does not name a file."));
    }
    let local = exchange.join(safe_name(nickname)).join(safe_name(name));
    if local.exists() {
        return Err(format!(
            "{} already exists and is not replaced. The user can move or delete it.",
            local.display()
        ));
    }
    Ok(local)
}

/// The file inside the exchange folder that `asked` names. Anything that
/// leads outside it (an absolute path, `..`, a link) is refused.
fn upload_source(exchange: &std::path::Path, asked: &str) -> Result<std::path::PathBuf, String> {
    use std::path::Component;
    let relative = std::path::Path::new(asked);
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "\"{asked}\" must be a path inside the exchange folder {}.",
            exchange.display()
        ));
    }
    let outside = || format!("\"{asked}\" is not a file in the exchange folder {}.", exchange.display());
    let root = exchange.canonicalize().map_err(|_| outside())?;
    let file = root.join(relative).canonicalize().map_err(|_| outside())?;
    if !file.starts_with(&root) || !file.is_file() {
        return Err(outside());
    }
    Ok(file)
}

impl Saved {
    pub fn new(folder: std::path::PathBuf) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        Ok(Self {
            folder,
            runtime,
            keep: KEEP_CONNECTED,
            kept: Default::default(),
        })
    }

    /// Keep a host's connection open this long after a call, so the next
    /// call need not connect and sign in again. Zero closes it each time.
    pub fn keeping(mut self, keep: std::time::Duration) -> Self {
        self.keep = keep;
        if !keep.is_zero() {
            // Close what was not used again, also while no call comes.
            let kept = std::sync::Arc::downgrade(&self.kept);
            self.runtime.spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    let Some(kept) = kept.upgrade() else { break };
                    let expired: Vec<_> = {
                        let mut kept = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        let old: Vec<String> = kept
                            .iter()
                            .filter(|(_, (_, used, _))| used.elapsed() >= keep)
                            .map(|(at, _)| at.clone())
                            .collect();
                        old.iter().filter_map(|at| kept.remove(at)).collect()
                    };
                    drop(expired);
                }
            });
        }
        self
    }

    /// The connection kept for `at`, if it is still good and was made
    /// under the encryption policy that holds now.
    fn kept(&self, at: &str, policy: crate::vnc::TlsPolicy) -> Option<crate::automation::VncSession> {
        let (session, used, made_under) = self
            .kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(at)?;
        (used.elapsed() < self.keep && made_under == policy && session.client.is_connected())
            .then_some(session)
    }

    /// Fetch the whole screen of a kept connection afresh. A host always
    /// answers that, so without an answer the picture held is not known
    /// to be current and the connection is not used.
    async fn current(session: &crate::automation::VncSession) -> bool {
        session.client.fetch_screen(FRESH).await.is_ok()
    }

    /// Ask for what changed and wait until nothing more arrives for a
    /// moment, at least `at_least` and at most [`SETTLE_AT_MOST`] in
    /// all. False when that limit cut a request short: the connection
    /// may then hold half a message and is not to be used again.
    async fn settle(session: &crate::automation::VncSession, at_least: std::time::Duration) -> bool {
        let started = std::time::Instant::now();
        let writing = std::cell::Cell::new(false);
        let rest = async {
            loop {
                let seen = session.client.update_count();
                writing.set(true);
                let asked = session.client.request_update(true).await;
                writing.set(false);
                if asked.is_err() {
                    return;
                }
                let quiet = session.client.wait_for_update_after(seen, QUIET).await.is_err();
                if !session.client.is_connected() || (quiet && started.elapsed() >= at_least) {
                    return;
                }
            }
        };
        tokio::time::timeout(SETTLE_AT_MOST, rest).await.is_ok() || !writing.get()
    }

    fn macros_folder(&self) -> std::path::PathBuf {
        self.folder.join(MACROS_FOLDER)
    }

    /// The macros in the macros folder, by name: its `.json` files.
    fn macro_files(&self) -> Result<Vec<(String, std::path::PathBuf)>, String> {
        let folder = self.macros_folder();
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("Cannot read {}: {error}", folder.display())),
        };
        // A link that leads out of the folder is not a macro in it.
        let inside = folder.canonicalize().ok();
        let mut files: Vec<(String, std::path::PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                    && path.canonicalize().ok().as_deref().and_then(std::path::Path::parent)
                        == inside.as_deref()
            })
            .filter_map(|path| Some((path.file_stem()?.to_str()?.to_string(), path)))
            .collect();
        files.sort();
        Ok(files)
    }

    /// The file of the macro `name`: the one the folder holds, however its
    /// extension is spelled, or else where a new one goes.
    fn macro_path(&self, name: &str) -> std::path::PathBuf {
        self.macro_files()
            .ok()
            .and_then(|files| files.into_iter().find(|(known, _)| known == name))
            .map_or_else(
                || self.macros_folder().join(format!("{name}.json")),
                |(_, path)| path,
            )
    }

    async fn perform(
        &self,
        session: &mut crate::automation::VncSession,
        action: &Action,
    ) -> Result<(), Failed> {
        let sent = match action {
            Action::Click { x, y, kind } => {
                let (x, y) = (*x, *y);
                // The screen as it is now, not as it was on connecting.
                let (width, height) = {
                    let fb = session.client.framebuffer.read().await;
                    (fb.width, fb.height)
                };
                if x >= width || y >= height {
                    return Err(format!("({x},{y}) is outside the {width}×{height} screen.").into());
                }
                match kind {
                    Click::Left => session.click(x, y).await,
                    Click::Right => session.right_click(x, y).await,
                    Click::Double => session.double_click(x, y).await,
                }
            }
            Action::Type(typed) => session.type_text(typed).await,
            Action::Key { modifiers, key, times } => {
                let mut sent = Ok(());
                for press in 0..*times {
                    if press > 0 {
                        tokio::time::sleep(BETWEEN_PRESSES).await;
                    }
                    sent = if modifiers.is_empty() {
                        session.key_press(*key).await
                    } else {
                        session.key_combo(modifiers, *key).await
                    };
                    if let Err(error) = &sent {
                        // How far it got matters when a value is being set.
                        return Err(Failed {
                            message: format!("{error} ({press} of {times} presses were sent)"),
                            sent: (press > 0).then(|| Action::Key {
                                modifiers: modifiers.clone(),
                                key: *key,
                                times: press,
                            }),
                            quotes_screen: false,
                        });
                    }
                }
                sent
            }
            Action::Macro(name) => return self.play(session, name).await,
            Action::Inputs(inputs) => {
                for input in inputs {
                    let action = match input {
                        Input::Wait(ms) => {
                            let ms = (*ms).min(MAX_WAIT_MS);
                            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                            // A host only says that its screen has another
                            // size when it is asked, and answers for certain
                            // only when asked for the whole screen. So the
                            // next click is checked against the screen as
                            // it is by now.
                            if !Self::current(session).await {
                                return Err(
                                    "The host did not send its screen after a wait.".into()
                                );
                            }
                            continue;
                        }
                        Input::Click { x, y, kind } => Action::Click {
                            x: *x,
                            y: *y,
                            kind: *kind,
                        },
                        Input::Type(typed) => Action::Type(typed.clone()),
                        Input::Key { modifiers, key } => Action::Key {
                            modifiers: modifiers.clone(),
                            key: *key,
                            times: 1,
                        },
                    };
                    Box::pin(self.perform(session, &action)).await?;
                }
                return Ok(());
            }
        };
        sent.map_err(|error| error.to_string().into())
    }

    #[cfg(feature = "macros")]
    async fn play(
        &self,
        session: &mut crate::automation::VncSession,
        name: &str,
    ) -> Result<(), Failed> {
        let path = self.macro_path(name);
        let recorded = crate::macro_engine::Macro::load(&path.to_string_lossy())
            .map_err(|error| format!("Macro \"{name}\" could not be read: {error}"))?;
        session
            .play_macro(&recorded)
            .await
            // A failed text check says what it read.
            .map_err(|error| Failed {
                message: format!("Macro \"{name}\" stopped: {error}"),
                sent: None,
                quotes_screen: true,
            })
    }

    #[cfg(not(feature = "macros"))]
    async fn play(
        &self,
        _session: &mut crate::automation::VncSession,
        _name: &str,
    ) -> Result<(), Failed> {
        Err("This copy of OptiVNC was built without macros.".into())
    }

    fn settings(&self) -> Result<StoredSettings, String> {
        let path = self.folder.join("app.ron");
        match std::fs::read_to_string(&path) {
            Ok(text) => ron::from_str(&text)
                .map(StoredSettings)
                .map_err(|error| format!("Cannot read {}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(StoredSettings(Default::default()))
            }
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }
}

impl Backend for Saved {
    fn hosts(&self) -> Result<Vec<HostView>, String> {
        // Rules that cannot be read only cost the derived SFTP ports.
        let rules = crate::rules::Rules::load(&self.folder.join(crate::rules::RULES_FILE))
            .unwrap_or_default();
        let settings = self.settings()?;
        let mut list = crate::hosts::HostList::load(Some(&settings), &rules);
        let supplied = self.folder.join(crate::provided_hosts::HOSTS_FILE);
        if let Ok(supplied) = crate::provided_hosts::load(&supplied) {
            list.merge_provided(&supplied);
        }
        Ok(list
            .hosts()
            .iter()
            .map(|host| HostView {
                nickname: host.nickname.clone(),
                addresses: host
                    .addresses()
                    .map(|address| AddressView {
                        sftp_port: address.effective_sftp_port(&rules),
                        host: address.host,
                        vnc_port: address.vnc_port,
                    })
                    .collect(),
                accounts: host
                    .accounts_or_defaults(&rules)
                    .into_iter()
                    .map(|account| account.username)
                    .collect(),
            })
            .collect())
    }

    fn files(&self, at: &FileTarget, job: &FileJob) -> Result<FileOutcome, String> {
        let endpoint = if at.host.contains(':') {
            format!("[{}]:{}", at.host, at.sftp_port)
        } else {
            format!("{}:{}", at.host, at.sftp_port)
        };
        // Local problems first, before anything is sent anywhere.
        let exchange = self.folder.join(EXCHANGE_FOLDER);
        let local = match job {
            FileJob::Download(remote) => Some(download_destination(&exchange, &at.nickname, remote)?),
            FileJob::Upload { local, .. } => Some(upload_source(&exchange, local)?),
            _ => None,
        };
        // Only a server whose key the user accepted in OptiVNC gets the
        // password.
        let pins: HostKeyPins =
            eframe::get_value(&self.settings()?, crate::hosts::SFTP_WORKSPACE_KEY).unwrap_or_default();
        let expected = pins.host_keys.get(&endpoint).cloned().ok_or_else(|| {
            format!(
                "The key of {endpoint} has not been accepted yet. The user has to connect to \
                 it once in OptiVNC first."
            )
        })?;
        let login = format!("{}@{endpoint}", at.username);
        let password = keyring::Entry::new("optivnc_sftp", &login)
            .and_then(|entry| entry.get_password())
            .map_err(|error| {
                no_password(&error, &login, "The user has to connect once in OptiVNC and save it.")
            })?;
        let options = crate::ssh::SshConnectOptions::new(
            at.host.clone(),
            at.sftp_port,
            at.username.clone(),
            vec![password],
            concat!("SSH-2.0-OptiVNC_", env!("CARGO_PKG_VERSION")),
            std::sync::Arc::new(PinnedKey(expected)),
        );
        let patience = match job {
            FileJob::List(_) | FileJob::ReadText(_) => SCREEN_TIMEOUT,
            _ => MACRO_TIMEOUT,
        };
        self.runtime.block_on(async {
            let work = async {
                let connection = crate::ssh::SftpConnection::connect(options)
                    .await
                    .map_err(|error| {
                        format!("Could not log in to {login}: {error}. If its key changed, the \
                                 user has to accept the new one in OptiVNC.")
                    })?;
                let files = connection.files();
                let entry = |e: crate::ssh::SftpEntry| FileEntry {
                    name: e.name,
                    size: e.size,
                    is_dir: e.is_dir,
                    modified: e.mtime,
                };
                let outcome = match job {
                    FileJob::List(path) => files
                        .list_dir(path)
                        .await
                        .map(|entries| FileOutcome::Listing(entries.into_iter().map(entry).collect())),
                    FileJob::ReadText(path) => {
                        // Never pull a huge file into an answer. The folder
                        // tells most sizes, but for a link only its own.
                        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                        let folder = if folder.is_empty() { "/" } else { folder };
                        let listed = files.list_dir(folder).await?;
                        match listed.iter().find(|e| e.name == name) {
                            None => Err(format!("There is no {path}.")),
                            Some(e) if e.is_dir => Err(format!("{path} is a folder.")),
                            Some(e) if e.size > MAX_TEXT_BYTES => Err(format!(
                                "{path} is {} bytes, more than read_text_file returns. Use \
                                 download_file.",
                                e.size
                            )),
                            Some(_) => files
                                .read_text(path, MAX_TEXT_BYTES)
                                .await?
                                .map(FileOutcome::Text)
                                .ok_or_else(|| format!("{path} cannot be read with this account.")),
                        }
                    }
                    FileJob::Download(remote) => {
                        let local = local.clone().unwrap_or_default();
                        if let Some(parent) = local.parent() {
                            std::fs::create_dir_all(parent)
                                .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
                        }
                        files
                            .download_new_file(remote, &local)
                            .await
                            .map(|bytes| FileOutcome::Saved { local, bytes })
                    }
                    FileJob::Upload { remote, .. } => files
                        .upload_new_file(&local.clone().unwrap_or_default(), remote)
                        .await
                        .map(|bytes| FileOutcome::Sent { bytes }),
                };
                let _ = connection.disconnect().await;
                outcome
            };
            tokio::time::timeout(patience, work)
                .await
                .unwrap_or_else(|_| Err(format!("{login} did not finish in time.")))
        })
    }

    fn macros(&self) -> Result<Vec<String>, String> {
        Ok(self.macro_files()?.into_iter().map(|(name, _)| name).collect())
    }

    fn macro_text(&self, name: &str) -> Result<String, String> {
        use std::io::Read as _;
        let cannot = |error: std::io::Error| format!("Macro \"{name}\" could not be read: {error}");
        // One byte past the limit shows a larger file without reading it all.
        let mut read = Vec::new();
        // Only a file the folder lists, never one a link leads out to.
        let path = self
            .macro_files()?
            .into_iter()
            .find_map(|(known, path)| (known == name).then_some(path))
            .ok_or_else(|| format!("There is no macro \"{name}\"."))?;
        std::fs::File::open(path)
            .map_err(cannot)?
            .take(MAX_MACRO_BYTES as u64 + 1)
            .read_to_end(&mut read)
            .map_err(cannot)?;
        if read.len() > MAX_MACRO_BYTES {
            return Err(format!(
                "Macro \"{name}\" is larger than {} KiB.",
                MAX_MACRO_BYTES / 1024
            ));
        }
        String::from_utf8(read).map_err(|_| format!("Macro \"{name}\" is not text."))
    }

    fn write_macro(&self, name: &str, text: &str, replace: bool) -> Result<(), String> {
        use std::io::Write as _;
        let folder = self.macros_folder();
        let cannot = |error: std::io::Error| format!("Macro \"{name}\" could not be saved: {error}");
        std::fs::create_dir_all(&folder).map_err(cannot)?;
        let path = self.macro_path(name);
        // A file this call made, with `text` in it; removed again when the
        // text could not be written, so no broken file is left behind.
        let fresh = |at: &std::path::Path| -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(at)?;
            file.write_all(text.as_bytes())
                .and_then(|()| file.sync_all())
                .inspect_err(|_| {
                    let _ = std::fs::remove_file(at);
                })
        };
        if !replace {
            // Never over a file that appeared since the names were read.
            return fresh(&path).map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    format!("A macro \"{name}\" already exists and was not changed.")
                }
                _ => cannot(error),
            });
        }
        // Written beside the macro and moved over it, so a failure half-way
        // leaves the old macro whole. The file is this call's alone: another
        // server replacing the same macro writes its own.
        static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let save = SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let beside = folder.join(format!(".{}-{save}.saving", std::process::id()));
        fresh(&beside).map_err(cannot)?;
        std::fs::rename(&beside, &path).map_err(|error| {
            let _ = std::fs::remove_file(&beside);
            cannot(error)
        })
    }

    fn visit(
        &self,
        host: &str,
        vnc_port: u16,
        action: Option<&Action>,
        before: &mut dyn FnMut(&Screen) -> Result<(), String>,
    ) -> Result<Screen, Failed> {
        let at = format!("{host}:{vnc_port}");
        let stored = keyring::Entry::new("optivnc", &at)
            .and_then(|entry| entry.get_password())
            .map_err(|error| {
                no_password(&error, &at, "The user has to connect to it once in OptiVNC first.")
            })?;
        // The viewer's marker for a server that needs no password.
        let password = (stored != "__no_auth__").then_some(stored);
        let policy = eframe::get_value(&self.settings()?, "tls_policy").unwrap_or_default();
        let patience = patience(action);
        let kept = self.kept(&at, policy);
        // With the size the picture itself has: a host may change it.
        let picture = |session: &crate::automation::VncSession,
                       fb: crate::framebuffer::Framebuffer| Screen {
            name: session.name().to_string(),
            width: fb.width,
            height: fb.height,
            rgba: fb.data,
        };
        self.runtime.block_on(async {
            let look = async {
                let mut session = match kept {
                    // What happened on the screen since the last call.
                    Some(session) => Self::current(&session).await.then_some(session),
                    None => None,
                };
                if session.is_none() {
                    session = Some(
                        crate::automation::VncSession::connect_with_policy(
                            host,
                            vnc_port,
                            password.as_deref(),
                            policy,
                        )
                        .await
                        .map_err(|error| format!("Could not connect to {at}: {error}"))?,
                    );
                }
                let mut session = session.expect("connected above");
                let mut whole = true;
                if let Some(action) = action {
                    before(&picture(&session, session.screenshot().await))?;
                    self.perform(&mut session, action).await.map_err(|failed| Failed {
                        message: format!("On {at}: {}", failed.message),
                        ..failed
                    })?;
                    // Give the host a moment to react, then wait until its
                    // screen is at rest. A host that sends nothing new is fine.
                    whole = Self::settle(&session, SETTLE).await;
                    // Its last picture shows nothing of what the input did.
                    if !session.client.is_connected() {
                        return Err(Failed {
                            message: format!(
                                "The input was sent, but then the connection to {at} was lost, \
                                 so what it did is not known."
                            ),
                            sent: Some(action.clone()),
                            quotes_screen: false,
                        });
                    }
                }
                let shown = picture(&session, session.screenshot().await);
                if whole && !self.keep.is_zero() && session.client.is_connected() {
                    self.kept
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(at.clone(), (session, std::time::Instant::now(), policy));
                }
                Ok(shown)
            };
            // A call that fails or runs out of time drops its connection.
            tokio::time::timeout(patience, look)
                .await
                .unwrap_or_else(|_| {
                    let sent = if action.is_some() { " Part of the input may have been sent." } else { "" };
                    Err(format!("{at} did not finish in time.{sent}").into())
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    mod hostile_tests;
    mod real_host_tests;

    /// Two hosts; records which endpoints were looked at.
    #[derive(Default)]
    struct Fake {
        looked_at: RefCell<Vec<(String, u16)>>,
        done: RefCell<Vec<Action>>,
        file_jobs: RefCell<Vec<(FileTarget, FileJob)>>,
        /// The next key action loses its connection after this many presses.
        breaks_after: std::cell::Cell<Option<u16>>,
        /// What the next action paints on the screen.
        reacts: std::cell::Cell<Option<Area>>,
        /// Nicknames of saved hosts besides Tower and Desk.
        more_hosts: RefCell<Vec<String>>,
        /// Whether the saved hosts cannot be read.
        unreadable: std::cell::Cell<bool>,
        /// Macros in the folder besides "Reboot" and "Set clock".
        more_macros: RefCell<Vec<String>>,
        /// Macros written: name, text, and whether one was replaced.
        written: RefCell<Vec<(String, String, bool)>>,
        /// Areas of the fake screen that are white instead of grey.
        painted: RefCell<Vec<Area>>,
        /// How much lighter than usual the grey of the fake screen is.
        lighter: std::cell::Cell<u8>,
    }

    impl Fake {
        /// An 800×480 grey screen with the painted areas in white.
        fn screen_now(&self) -> Vec<u8> {
            let mut rgba = vec![100u8 + self.lighter.get(); 800 * 480 * 4];
            for area in self.painted.borrow().iter() {
                for y in area.y..area.y + area.height {
                    for x in area.x..area.x + area.width {
                        let at = ((y * 800 + x) * 4) as usize;
                        rgba[at..at + 3].fill(255);
                    }
                }
            }
            rgba
        }
    }

    /// The images in a tool result, decoded, with their MIME types.
    fn pictures(result: &Value) -> Vec<(image::RgbImage, String)> {
        result["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|block| block["type"] == "image")
            .map(|block| {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(block["data"].as_str().unwrap())
                    .unwrap();
                (
                    image::load_from_memory(&bytes).unwrap().to_rgb8(),
                    block["mimeType"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn texts(result: &Value) -> Vec<&str> {
        result["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect()
    }

    #[test]
    fn after_a_first_picture_only_the_changed_areas_come_back() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        let ask_for = |extra: Value| {
            let mut arguments = json!({"host": "Tower"});
            arguments.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            call(&server, "screenshot", arguments)
        };
        // Nothing to compare with yet: the whole screen, and it says so.
        let first = ask_for(json!({"changes_only": true}));
        assert!(texts(&first)[1].contains("whole 800×480 screen (there was no earlier picture"));
        assert_eq!(pictures(&first)[0].0.dimensions(), (800, 480));

        let same = ask_for(json!({"changes_only": true}));
        assert_eq!(texts(&same)[1], "Nothing on the 800×480 screen changed since the last picture.");
        assert!(pictures(&same).is_empty());

        // A dialog appears: one small picture with its position.
        fake.painted.borrow_mut().push(Area { x: 100, y: 50, width: 200, height: 90 });
        let dialog = ask_for(json!({"changes_only": true}));
        assert!(texts(&dialog)[1].starts_with("1 area(s) changed since the last picture"));
        assert_eq!(texts(&dialog)[2], "Area 1: left 96, top 48, 208×96 pixels.");
        let shown = pictures(&dialog);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0.dimensions(), (208, 96));
        assert_eq!(shown[0].0.get_pixel(50, 40).0, [255, 255, 255]);

        // Without the option the whole screen comes back, and that is then
        // what the next comparison starts from.
        assert_eq!(pictures(&ask_for(json!({})))[0].0.dimensions(), (800, 480));
        assert!(pictures(&ask_for(json!({"changes_only": true}))).is_empty());

        // An input tool reports what its own action changed.
        fake.painted.borrow_mut().push(Area { x: 600, y: 400, width: 10, height: 10 });
        let clicked = call(
            &server,
            "click",
            json!({"host": "Tower", "x": 605, "y": 405, "changes_only": true}),
        );
        assert_eq!(texts(&clicked)[0], "Clicked (605,405) on Tower (relay.example.com:50306). The screen did not change.");
        assert_eq!(texts(&clicked)[2], "Area 1: left 592, top 400, 32×16 pixels.");

        // Each address of a host has its own history.
        let other = ask_for(json!({"changes_only": true, "address": "10.1.2.3:5900"}));
        assert_eq!(pictures(&other)[0].0.dimensions(), (800, 480));
    }

    #[test]
    fn a_change_too_small_to_report_is_not_forgotten() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        let changed = || {
            let result = call(
                &server,
                "screenshot",
                json!({"host": "Tower", "changes_only": true}),
            );
            pictures(&result)
                .iter()
                .map(|(picture, _)| picture.dimensions())
                .collect::<Vec<_>>()
        };
        assert_eq!(changed(), [(800, 480)], "the first picture");
        // The screen fades a little at a time: each step alone is flicker,
        // but compared with what was sent the second one is a change.
        fake.lighter.set(4);
        assert!(changed().is_empty());
        fake.lighter.set(8);
        assert_eq!(changed(), [(800, 480)]);

        // Only the areas that were sent are taken over: the rest of a fade
        // that came with a dialog is still reported once it has grown.
        fake.lighter.set(12);
        fake.painted.borrow_mut().push(Area { x: 100, y: 50, width: 200, height: 90 });
        assert_eq!(changed(), [(208, 96)]);
        fake.lighter.set(16);
        assert_eq!(changed(), [(800, 480)]);
        assert!(changed().is_empty());
    }

    #[test]
    fn pictures_can_be_smaller_and_bad_options_stop_a_call_before_it_acts() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        let small = call(
            &server,
            "screenshot",
            json!({"host": "Tower", "format": "jpeg", "scale": 0.5}),
        );
        let shown = pictures(&small);
        assert_eq!(shown[0].0.dimensions(), (400, 240));
        assert_eq!(shown[0].1, "image/jpeg");
        assert!(texts(&small)[1].contains("shrunk to 50%"));
        assert!(texts(&small)[1].contains("real screen pixels"));

        let contacted = fake.looked_at.borrow().len();
        for options in [
            json!({"format": "gif"}),
            json!({"scale": 0.1}),
            json!({"scale": 2}),
            json!({"scale": "half"}),
            json!({"changes_only": "yes"}),
        ] {
            let mut arguments = json!({"host": "Tower", "x": 1, "y": 1});
            arguments.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
            assert_eq!(call(&server, "click", arguments.clone())["isError"], true, "{options}");
            assert_eq!(call(&server, "screenshot", arguments)["isError"], true, "{options}");
        }
        assert_eq!(fake.looked_at.borrow().len(), contacted, "no host was contacted");
        assert!(fake.done.borrow().is_empty(), "and nothing was clicked");

        // The options are offered on every tool that returns a screen, and
        // not at all when the assistant may not look.
        let offered = |server: &Server<&Fake>, tool: &str| {
            let reply = ask(server, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
            let tools = reply["result"]["tools"].as_array().unwrap().clone();
            let tool = tools.iter().find(|t| t["name"] == tool).unwrap();
            tool["inputSchema"]["properties"]["changes_only"].is_object()
        };
        for tool in ["screenshot", "click", "type_text", "press_key", "run_macro"] {
            assert!(offered(&server, tool), "{tool}");
        }
        assert!(!offered(&server, "screen_info"));
        assert!(!offered(&acting(&fake, false), "click"));
    }

    fn filing(fake: &Fake, read_files: bool, write_files: bool) -> Server<&Fake> {
        Server::new(
            fake,
            McpSettings {
                enabled: true,
                read_files,
                write_files,
                ..Default::default()
            },
        )
    }

    #[test]
    fn file_tools_use_the_saved_account_at_the_address_own_sftp_port() {
        let fake = Fake::default();
        let server = filing(&fake, true, true);
        let listed = call(&server, "list_files", json!({"host": "Tower"}));
        assert_eq!(listed["isError"], false);
        assert!(said(&listed).starts_with("/ on user@Tower (relay.example.com:40306), 2 entries:"));
        assert!(said(&listed).contains("\"log.csv\"") && said(&listed).contains("1700000000"));

        let read = call(
            &server,
            "read_text_file",
            json!({"host": "Tower", "account": "user", "address": "10.1.2.3:5900", "path": "/backup/log.csv"}),
        );
        assert_eq!(said(&read), "line one\nline two");
        let saved = call(&server, "download_file", json!({"host": "Tower", "path": "/backup/log.csv"}));
        assert!(said(&saved).contains("1234 bytes, saved as exchange"));
        let sent = call(
            &server,
            "upload_file",
            json!({"host": "Tower", "file": "Tower/new.csv", "remote_path": "/backup/new.csv"}),
        );
        assert!(said(&sent).starts_with("Uploaded Tower/new.csv to /backup/new.csv on user@Tower"));

        let jobs = fake.file_jobs.borrow();
        let target = |host: &str, sftp_port| FileTarget {
            nickname: "Tower".into(),
            host: host.into(),
            sftp_port,
            username: "user".into(),
        };
        assert_eq!(jobs[0], (target("relay.example.com", 40306), FileJob::List("/".into())));
        assert_eq!(jobs[1], (target("10.1.2.3", 22), FileJob::ReadText("/backup/log.csv".into())));
        assert_eq!(jobs[2].1, FileJob::Download("/backup/log.csv".into()));
        assert_eq!(
            jobs[3].1,
            FileJob::Upload {
                local: "Tower/new.csv".into(),
                remote: "/backup/new.csv".into()
            }
        );
    }

    #[test]
    fn file_tools_need_their_permission_a_saved_account_and_a_full_path() {
        let fake = Fake::default();
        let names = |server: &Server<&Fake>| -> Vec<String> {
            let reply = ask(server, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
            reply["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            names(&filing(&fake, true, false)),
            ["list_hosts", "list_files", "read_text_file", "download_file"]
        );
        assert_eq!(names(&filing(&fake, false, true)), ["list_hosts", "upload_file"]);

        let upload = json!({"host": "Tower", "file": "a.txt", "remote_path": "/a.txt"});
        assert!(said(&call(&filing(&fake, true, false), "upload_file", upload)).contains("write_files"));
        let list = json!({"host": "Tower"});
        assert!(said(&call(&filing(&fake, false, true), "list_files", list)).contains("read_files"));

        let server = filing(&fake, true, true);
        for (tool, arguments) in [
            ("list_files", json!({"host": "Tower", "path": "backup"})),
            ("list_files", json!({"host": "Tower", "account": "root"})),
            ("list_files", json!({"host": "Desk"})),
            ("list_files", json!({"host": "192.0.2.1"})),
            ("read_text_file", json!({"host": "Tower"})),
            ("read_text_file", json!({"host": "Tower", "path": "/a\nb"})),
            ("download_file", json!({"host": "Tower", "path": "../etc/passwd"})),
            ("upload_file", json!({"host": "Tower", "remote_path": "/a.txt"})),
            ("upload_file", json!({"host": "Tower", "file": "a.txt", "remote_path": "a.txt"})),
        ] {
            let refused = call(&server, tool, arguments.clone());
            assert_eq!(refused["isError"], true, "{tool} {arguments}");
        }
        assert!(said(&call(&server, "list_files", json!({"host": "Desk"}))).contains("no SFTP account"));
        assert!(fake.file_jobs.borrow().is_empty());
    }

    /// Downloads land in a folder per host inside the exchange folder and
    /// replace nothing; uploads come from inside it and nowhere else.
    #[test]
    fn local_files_stay_inside_the_exchange_folder() {
        let folder = std::env::temp_dir().join(format!("optivnc_mcp_files_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let exchange = folder.join(EXCHANGE_FOLDER);
        std::fs::create_dir_all(exchange.join("Tower")).unwrap();
        std::fs::write(exchange.join("Tower").join("have.csv"), "x").unwrap();
        std::fs::write(folder.join("secret.txt"), "x").unwrap();

        let to = |nickname: &str, remote: &str| download_destination(&exchange, nickname, remote);
        assert_eq!(to("Tower", "/backup/log.csv"), Ok(exchange.join("Tower").join("log.csv")));
        assert_eq!(
            to("Kerk: \"Noord\"/..", "/a/b:c?.txt"),
            Ok(exchange.join("Kerk_ _Noord__").join("b_c_.txt"))
        );
        assert_eq!(to("..", "/x"), Ok(exchange.join("_").join("x")));
        assert!(to("Tower", "/backup/have.csv").unwrap_err().contains("already exists"));
        assert!(to("Tower", "/").is_err());
        assert!(to("Tower", "/backup/..").is_err());

        let from = |asked: &str| upload_source(&exchange, asked);
        assert_eq!(from("Tower/have.csv"), Ok(exchange.join("Tower").join("have.csv").canonicalize().unwrap()));
        for outside in [
            "../secret.txt",
            "Tower/../../secret.txt",
            "Tower",
            "Tower/missing.csv",
            "",
            "/etc/passwd",
            "C:\\Windows\\win.ini",
        ] {
            assert!(from(outside).is_err(), "{outside}");
        }
        assert!(folder.join("secret.txt").canonicalize().is_ok_and(|p| from(&p.to_string_lossy()).is_err()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    impl Backend for &Fake {
        fn hosts(&self) -> Result<Vec<HostView>, String> {
            let address = |host: &str, vnc_port, sftp_port| AddressView {
                host: host.into(),
                vnc_port,
                sftp_port,
            };
            if self.unreadable.get() {
                return Err("app.ron cannot be read.".into());
            }
            let mut hosts = vec![
                HostView {
                    nickname: "Tower".into(),
                    addresses: vec![
                        address("relay.example.com", 50306, 40306),
                        address("10.1.2.3", 5900, 22),
                    ],
                    accounts: vec!["user".into()],
                },
                HostView {
                    nickname: "Desk".into(),
                    addresses: vec![address("desk.example.com", 5900, 22)],
                    accounts: vec![],
                },
            ];
            for (n, nickname) in self.more_hosts.borrow().iter().enumerate() {
                hosts.push(HostView {
                    nickname: nickname.clone(),
                    addresses: vec![address(&format!("more{n}.example.com"), 5900, 22)],
                    accounts: vec![],
                });
            }
            Ok(hosts)
        }

        fn macros(&self) -> Result<Vec<String>, String> {
            let mut names = vec!["Reboot".to_string(), "Set clock".into()];
            names.extend(self.more_macros.borrow().iter().cloned());
            Ok(names)
        }

        /// Every macro was saved in the GUI under the name "Morning".
        fn macro_text(&self, _name: &str) -> Result<String, String> {
            Ok("{\"name\":\"Morning\",\"steps\":[]}".into())
        }

        fn write_macro(&self, name: &str, text: &str, replace: bool) -> Result<(), String> {
            self.written.borrow_mut().push((name.into(), text.into(), replace));
            Ok(())
        }

        fn files(&self, at: &FileTarget, job: &FileJob) -> Result<FileOutcome, String> {
            self.file_jobs.borrow_mut().push((at.clone(), job.clone()));
            Ok(match job {
                FileJob::List(_) => FileOutcome::Listing(vec![
                    FileEntry {
                        name: "backup".into(),
                        size: 0,
                        is_dir: true,
                        modified: None,
                    },
                    FileEntry {
                        name: "log.csv".into(),
                        size: 1234,
                        is_dir: false,
                        modified: Some(1_700_000_000),
                    },
                ]),
                FileJob::ReadText(_) => FileOutcome::Text("line one\nline two".into()),
                FileJob::Download(_) => FileOutcome::Saved {
                    local: "exchange/Tower/log.csv".into(),
                    bytes: 1234,
                },
                FileJob::Upload { .. } => FileOutcome::Sent { bytes: 99 },
            })
        }

        fn visit(
            &self,
            host: &str,
            vnc_port: u16,
            action: Option<&Action>,
            before: &mut dyn FnMut(&Screen) -> Result<(), String>,
        ) -> Result<Screen, Failed> {
            self.looked_at.borrow_mut().push((host.into(), vnc_port));
            if host == "desk.example.com" {
                return Err("No password is stored for desk.example.com:5900.".into());
            }
            if let Some(action) = action {
                before(&Screen {
                    name: "tower desktop".into(),
                    width: 800,
                    height: 480,
                    rgba: self.screen_now(),
                })?;
                if let (Some(sent), Action::Key { modifiers, key, .. }) = (self.breaks_after.take(), action) {
                    let sent = Action::Key { modifiers: modifiers.clone(), key: *key, times: sent };
                    self.done.borrow_mut().push(sent.clone());
                    return Err(Failed { message: "The connection was lost.".into(), sent: Some(sent), quotes_screen: false });
                }
                self.done.borrow_mut().push(action.clone());
                if let Some(area) = self.reacts.take() {
                    self.painted.borrow_mut().push(area);
                }
            }
            Ok(Screen {
                name: "tower desktop".into(),
                width: 800,
                height: 480,
                rgba: self.screen_now(),
            })
        }
    }

    #[test]
    fn a_key_can_be_pressed_many_times_in_one_call() {
        let fake = Fake::default();
        let server = acting(&fake, false);
        let pressed = call(&server, "press_key", json!({"host": "Tower", "key": "Up", "times": 12}));
        assert!(pressed["content"][0]["text"].as_str().unwrap().starts_with("Pressed Up 12 times"));
        assert!(matches!(fake.done.borrow()[..], [Action::Key { times: 12, .. }]));
        for times in [json!(0), json!(101), json!("3"), json!(1.5)] {
            let refused = call(&server, "press_key", json!({"host": "Tower", "key": "Up", "times": times}));
            assert_eq!(refused["isError"], true, "{times}");
        }
        assert_eq!(fake.done.borrow().len(), 1, "a refused call presses nothing");
    }

    #[test]
    fn guarded_input_is_refused_once_the_screen_is_another() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        let guarded = json!({"host": "Tower", "x": 5, "y": 5, "only_if_unchanged": true});
        let unseen = call(&server, "click", guarded.clone());
        assert_eq!(unseen["isError"], true, "no picture to compare with yet");
        call(&server, "screenshot", json!({"host": "Tower"}));
        // A ticking clock is still the same screen.
        fake.painted.borrow_mut().push(Area { x: 700, y: 0, width: 40, height: 20 });
        let clicked = call(&server, "click", guarded.clone());
        assert_ne!(clicked["isError"], true, "{clicked}");
        assert_eq!(fake.done.borrow().len(), 1);
        // Another page is not.
        fake.painted.borrow_mut().push(Area { x: 0, y: 100, width: 400, height: 300 });
        let refused = call(&server, "click", guarded);
        assert_eq!(refused["isError"], true);
        assert!(refused["content"][0]["text"].as_str().unwrap().contains("Nothing was done"));
        assert_eq!(fake.done.borrow().len(), 1, "the click was not sent");
        // Without the guard the same click goes through.
        call(&server, "click", json!({"host": "Tower", "x": 5, "y": 5}));
        assert_eq!(fake.done.borrow().len(), 2);
        // The guard compares pictures, so it needs permission to look.
        let blind = acting(&fake, false);
        let refused = call(&blind, "press_key", json!({"host": "Tower", "key": "a", "only_if_unchanged": true}));
        assert_eq!(refused["isError"], true);
        assert_eq!(fake.done.borrow().len(), 2);
    }

    #[test]
    fn input_that_changes_nothing_is_said_in_words() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        let texts = |answer: &Value| -> Vec<String> {
            answer["content"].as_array().unwrap().iter()
                .filter_map(|part| part["text"].as_str().map(str::to_string)).collect()
        };
        let dead = call(&server, "press_key", json!({"host": "Tower", "key": "a"}));
        assert!(texts(&dead)[0].ends_with(". The screen did not change."), "{dead}");
        fake.reacts.set(Some(Area { x: 10, y: 10, width: 50, height: 50 }));
        let live = call(&server, "press_key", json!({"host": "Tower", "key": "a"}));
        assert!(!texts(&live)[0].contains("did not change"));
        let blind = acting(&fake, false);
        let unseen = call(&blind, "press_key", json!({"host": "Tower", "key": "a"}));
        assert!(!texts(&unseen)[0].contains("did not change"), "nothing about a screen it may not see");
    }

    fn server(fake: &Fake, view_screens: bool) -> Server<&Fake> {
        Server::new(
            fake,
            McpSettings {
                enabled: true,
                view_screens,
                ..Default::default()
            },
        )
    }

    /// Everything allowed except, unless asked, looking.
    fn acting(fake: &Fake, view_screens: bool) -> Server<&Fake> {
        Server::new(
            fake,
            McpSettings {
                enabled: true,
                view_screens,
                send_input: true,
                run_macros: true,
                ..Default::default()
            },
        )
    }

    fn said(result: &Value) -> &str {
        result["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn input_tools_do_exactly_what_was_asked_on_a_saved_host() {
        use crate::input::keysym as k;
        let fake = Fake::default();
        let server = acting(&fake, true);
        let clicked = call(&server, "click", json!({"host": "Tower", "x": 10, "y": 20}));
        assert_eq!(clicked["isError"], false);
        assert_eq!(said(&clicked), "Clicked (10,20) on Tower (relay.example.com:50306). The screen did not change.");
        assert_eq!(pictures(&clicked).len(), 1, "the screen afterwards");
        call(&server, "click", json!({"host": "Tower", "x": 1, "y": 2, "button": "double"}));
        let typed = call(&server, "type_text", json!({"host": "Tower", "text": "s3cret"}));
        assert_eq!(said(&typed), "Typed 6 character(s) on Tower (relay.example.com:50306). The screen did not change.");
        assert!(!typed.to_string().contains("s3cret"), "typed text is not echoed");
        call(&server, "press_key", json!({"host": "Tower", "key": "Enter"}));
        call(&server, "press_key", json!({"host": "Tower", "key": "ctrl+Shift+F5", "address": "10.1.2.3:5900"}));
        assert_eq!(
            *fake.done.borrow(),
            [
                Action::Click { x: 10, y: 20, kind: Click::Left },
                Action::Click { x: 1, y: 2, kind: Click::Double },
                Action::Type("s3cret".into()),
                Action::Key { modifiers: vec![], key: k::RETURN, times: 1 },
                Action::Key { modifiers: vec![k::CTRL_L, k::SHIFT_L], key: k::F5, times: 1 },
            ]
        );
        assert_eq!(fake.looked_at.borrow()[4], ("10.1.2.3".to_string(), 5900));

        // Without view_screens the action happens but no picture comes back.
        let blind = call(&acting(&fake, false), "press_key", json!({"host": "Tower", "key": "a"}));
        assert_eq!(blind["content"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn unusable_input_is_refused_before_any_host_is_contacted() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        for (tool, arguments) in [
            ("click", json!({"host": "Tower", "x": -1, "y": 2})),
            ("click", json!({"host": "Tower", "x": 70000, "y": 2})),
            ("click", json!({"host": "Tower", "x": 1})),
            ("click", json!({"host": "Tower", "x": 1, "y": 2, "button": "middle"})),
            ("click", json!({"host": "Nowhere", "x": 1, "y": 2})),
            ("click", json!({"host": "192.0.2.1", "x": 1, "y": 2})),
            ("type_text", json!({"host": "Tower", "text": ""})),
            ("type_text", json!({"host": "Tower", "text": "x".repeat(MAX_TYPED + 1)})),
            ("press_key", json!({"host": "Tower", "key": "Hyper+x"})),
            ("press_key", json!({"host": "Tower", "key": "Enterr"})),
            ("press_key", json!({"host": "Tower"})),
            ("run_macro", json!({"host": "Tower", "macro": "../../evil"})),
            ("run_macro", json!({"host": "Tower", "macro": "Format disk"})),
            ("run_macro", json!({"host": "Tower"})),
        ] {
            let refused = call(&server, tool, arguments.clone());
            assert_eq!(refused["isError"], true, "{tool} {arguments}");
        }
        assert!(fake.looked_at.borrow().is_empty());
        assert!(fake.done.borrow().is_empty());
    }

    #[test]
    fn macros_run_by_their_listed_name_only() {
        let fake = Fake::default();
        let server = acting(&fake, false);
        assert_eq!(said(&call(&server, "list_macros", json!({}))), "Reboot\nSet clock");
        let ran = call(&server, "run_macro", json!({"host": "Tower", "macro": "set CLOCK"}));
        assert_eq!(said(&ran), "Ran macro \"set CLOCK\" on Tower (relay.example.com:50306).");
        assert_eq!(*fake.done.borrow(), [Action::Macro("Set clock".into())]);
    }

    #[test]
    fn each_permission_offers_and_allows_only_its_own_tools() {
        let fake = Fake::default();
        let with = |send_input, run_macros| {
            Server::new(
                &fake,
                McpSettings {
                    enabled: true,
                    view_screens: false,
                    send_input,
                    run_macros,
                    ..Default::default()
                },
            )
        };
        let names = |server: &Server<&Fake>| -> Vec<String> {
            let reply = ask(server, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
            reply["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| {
                    let acts = !matches!(tool["name"].as_str(), Some("list_hosts" | "list_macros"));
                    assert_eq!(tool["annotations"]["readOnlyHint"], !acts);
                    assert!(tool["inputSchema"]["required"].is_array() || !acts);
                    tool["name"].as_str().unwrap().to_string()
                })
                .collect()
        };
        assert_eq!(names(&with(true, false)), ["list_hosts", "click", "type_text", "press_key"]);
        assert_eq!(names(&with(false, true)), ["list_hosts", "list_macros", "run_macro"]);

        let no_input = call(&with(false, true), "click", json!({"host": "Tower", "x": 1, "y": 1}));
        assert!(said(&no_input).contains("send_input"));
        let no_macros = call(&with(true, false), "run_macro", json!({"host": "Tower", "macro": "Reboot"}));
        assert!(said(&no_macros).contains("run_macros"));
        assert!(said(&call(&with(true, false), "list_macros", json!({}))).contains("run_macros"));
        assert!(fake.done.borrow().is_empty());
    }

    #[test]
    fn key_names_modifiers_and_single_characters_are_understood() {
        use crate::input::keysym as k;
        assert_eq!(parse_keys(" escape "), Ok((vec![], k::ESCAPE)));
        assert_eq!(parse_keys("F12"), Ok((vec![], k::F12)));
        assert_eq!(parse_keys("f"), Ok((vec![], k::from_char('f'))));
        assert_eq!(parse_keys("+"), Ok((vec![], k::from_char('+'))));
        assert_eq!(parse_keys("Ctrl++"), Ok((vec![k::CTRL_L], k::from_char('+'))));
        assert_eq!(parse_keys("alt + F4"), Ok((vec![k::ALT_L], k::F4)));
        assert_eq!(parse_keys("Win+é"), Ok((vec![k::SUPER_L], k::from_char('é'))));
        assert!(parse_keys("F13").is_err());
        assert!(parse_keys("").is_err());
        assert!(parse_keys("Ctrl+").is_ok(), "Ctrl with the plus key");
        assert!(parse_keys("Ctrl+ab").is_err());
    }

    fn ask(server: &Server<&Fake>, message: Value) -> Value {
        let reply = server.handle_line(&message.to_string()).expect("a reply");
        assert!(!reply.contains('\n'), "one message per line");
        serde_json::from_str(&reply).unwrap()
    }

    fn call(server: &Server<&Fake>, name: &str, arguments: Value) -> Value {
        let reply = ask(
            server,
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}),
        );
        assert_eq!(reply["id"], 7);
        reply["result"].clone()
    }

    #[test]
    fn the_handshake_agrees_on_a_version_and_offers_tools() {
        let fake = Fake::default();
        let server = server(&fake, false);
        let hello = |version: &str| {
            ask(
                &server,
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                       "params": {"protocolVersion": version, "capabilities": {},
                                  "clientInfo": {"name": "test", "version": "0"}}}),
            )
        };
        let reply = hello("2024-11-05");
        assert_eq!(reply["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(reply["result"]["serverInfo"]["name"], "optivnc");
        assert!(reply["result"]["capabilities"]["tools"].is_object());
        // A version this server does not know gets its newest instead.
        assert_eq!(
            hello("2099-01-01")["result"]["protocolVersion"],
            PROTOCOL_VERSIONS[0]
        );

        // Notifications and blank lines get no answer.
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert_eq!(server.handle_line(&note.to_string()), None);
        assert_eq!(server.handle_line("  "), None);
        assert_eq!(
            ask(
                &server,
                json!({"jsonrpc": "2.0", "id": "a", "method": "ping"})
            )["result"],
            json!({})
        );
    }

    #[test]
    fn screen_tools_exist_only_with_the_permission() {
        let fake = Fake::default();
        let names = |view_screens| -> Vec<String> {
            let reply = ask(
                &server(&fake, view_screens),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            );
            reply["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| {
                    assert_eq!(tool["annotations"]["readOnlyHint"], true);
                    assert_eq!(tool["inputSchema"]["type"], "object");
                    tool["name"].as_str().unwrap().to_string()
                })
                .collect()
        };
        assert_eq!(names(false), ["list_hosts"]);
        assert_eq!(names(true), ["list_hosts", "screen_info", "screenshot"]);

        // Calling one anyway is refused without touching any host.
        let refused = call(
            &server(&fake, false),
            "screenshot",
            json!({"host": "Tower"}),
        );
        assert_eq!(refused["isError"], true);
        assert!(
            refused["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("view_screens")
        );
        assert!(fake.looked_at.borrow().is_empty());
    }

    #[test]
    fn hosts_are_listed_with_addresses_and_account_names() {
        let fake = Fake::default();
        let result = call(&server(&fake, false), "list_hosts", json!({}));
        assert_eq!(result["isError"], false);
        let listed: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(listed[0]["nickname"], "Tower");
        assert_eq!(listed[0]["addresses"][1]["host"], "10.1.2.3");
        assert_eq!(listed[0]["addresses"][0]["sftp_port"], 40306);
        assert_eq!(listed[0]["sftp_accounts"][0], "user");
        assert!(!result.to_string().to_lowercase().contains("password"));
    }

    #[test]
    fn a_screen_is_only_looked_at_on_a_saved_hosts_own_address() {
        let fake = Fake::default();
        let server = server(&fake, true);
        let shot = call(&server, "screenshot", json!({"host": "tower"}));
        assert_eq!(shot["isError"], false);
        assert!(texts(&shot)[1].contains("800×480"));
        let shown = pictures(&shot);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0.dimensions(), (800, 480));
        assert_eq!(shown[0].1, "image/png");

        let info = call(
            &server,
            "screen_info",
            json!({"host": "Tower", "address": "10.1.2.3:5900"}),
        );
        assert_eq!(info["content"].as_array().unwrap().len(), 1);
        assert_eq!(
            *fake.looked_at.borrow(),
            [
                ("relay.example.com".to_string(), 50306),
                ("10.1.2.3".to_string(), 5900)
            ]
        );

        // Not a saved host, an address of another host, a raw address, or
        // no host at all: an error for the assistant, and nothing contacted.
        for arguments in [
            json!({"host": "Nowhere"}),
            json!({"host": "Tower", "address": "desk.example.com:5900"}),
            json!({"host": "192.0.2.1"}),
            json!({}),
        ] {
            let refused = call(&server, "screenshot", arguments);
            assert_eq!(refused["isError"], true);
        }
        assert_eq!(fake.looked_at.borrow().len(), 2);

        // A host that cannot be shown says why.
        let failed = call(&server, "screen_info", json!({"host": "Desk"}));
        assert_eq!(failed["isError"], true);
        assert!(
            failed["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("No password")
        );
    }

    /// The real backend on a settings folder as the GUI leaves it: saved
    /// hosts, the rules' ports and accounts, and supplied hosts merged in.
    #[test]
    fn saved_hosts_are_read_from_the_settings_folder_without_writing_to_it() {
        let folder = std::env::temp_dir().join(format!("optivnc_mcp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let saved = Saved::new(folder.clone()).unwrap();
        assert_eq!(saved.hosts(), Ok(Vec::new()), "no settings yet: no hosts");

        std::fs::write(
            folder.join("app.ron"),
            "{\n    \"tls_policy\": \"Prefer\",\n    \"hosts\": \"[(id:1,nickname:\\\"Tower\\\",\
             host:\\\"relay.example.com\\\",vnc_port:50306,vnc_saved:true,sftp_port:None,\
             accounts:[],other_addresses:[(host:\\\"10.1.2.3\\\",vnc_port:5900,sftp_port:None)])]\",\n}\n",
        )
        .unwrap();
        std::fs::write(
            folder.join(crate::rules::RULES_FILE),
            "[[rule]]\nname = \"Relay\"\nhosts = [\"relay.example.com\"]\nvnc_port = \"5####\"\n\
             sftp_port = \"4####\"\n[[rule.account]]\nusername = \"user\"\n",
        )
        .unwrap();
        std::fs::write(
            folder.join(crate::provided_hosts::HOSTS_FILE),
            "[[host]]\nname = \"Desk\"\n[[host.address]]\nhost = \"desk.example.com\"\nvnc_port = 5901\n",
        )
        .unwrap();
        let before = std::fs::read_to_string(folder.join("app.ron")).unwrap();

        let hosts = saved.hosts().unwrap();
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].nickname, "Tower");
        let ports: Vec<_> = hosts[0]
            .addresses
            .iter()
            .map(|a| (a.host.as_str(), a.vnc_port, a.sftp_port))
            .collect();
        assert_eq!(ports, [("relay.example.com", 50306, 40306), ("10.1.2.3", 5900, 22)]);
        assert_eq!(hosts[0].accounts, ["user"]);
        assert_eq!(hosts[1].nickname, "Desk");

        // Reading changed nothing on disk.
        assert_eq!(std::fs::read_to_string(folder.join("app.ron")).unwrap(), before);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3);

        std::fs::write(folder.join("app.ron"), "not ron").unwrap();
        assert!(saved.hosts().unwrap_err().contains("app.ron"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Looking is allowed everywhere but on Desk; input, macros and files
    /// only on Tower, where uploads stay off.
    fn per_host<'a>(fake: &'a Fake, more: &str) -> Server<&'a Fake> {
        let text = format!(
            "[mcp]\nenabled = true\nview_screens = true\n\
             [mcp.hosts.tower]\nsend_input = true\nrun_macros = true\nread_files = true\n\
             [mcp.hosts.Desk]\nview_screens = false\n{more}"
        );
        Server::new(fake, crate::modules::Modules::parse(&text).unwrap().mcp)
    }

    #[test]
    fn a_tool_allowed_on_one_host_is_offered_and_refused_on_the_others() {
        let fake = Fake::default();
        let server = per_host(&fake, "");
        let reply = ask(&server, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        let names: Vec<&str> = reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        for offered in ["screenshot", "click", "run_macro", "list_files", "download_file"] {
            assert!(names.contains(&offered), "{offered}");
        }
        assert!(!names.contains(&"upload_file"), "allowed nowhere");

        let clicked = call(&server, "click", json!({"host": "Tower", "x": 1, "y": 2}));
        assert_eq!(clicked["isError"], false);
        assert_eq!(pictures(&clicked).len(), 1);
        assert_eq!(call(&server, "list_files", json!({"host": "Tower"}))["isError"], false);
        assert_eq!(call(&server, "run_macro", json!({"host": "Tower", "macro": "Reboot"}))["isError"], false);
        let (visits, jobs) = (fake.looked_at.borrow().len(), fake.file_jobs.borrow().len());

        for (tool, arguments, key) in [
            ("click", json!({"host": "Desk", "x": 1, "y": 2}), "send_input"),
            ("type_text", json!({"host": "Desk", "text": "x"}), "send_input"),
            ("run_macro", json!({"host": "Desk", "macro": "Reboot"}), "run_macros"),
            ("list_files", json!({"host": "Desk"}), "read_files"),
            ("screenshot", json!({"host": "desk"}), "view_screens"),
            ("screen_info", json!({"host": "Desk"}), "view_screens"),
        ] {
            let refused = call(&server, tool, arguments);
            assert_eq!(refused["isError"], true, "{tool}");
            let why = said(&refused);
            assert!(why.contains(key) && why.contains("[mcp.hosts.\"Desk\"]"), "{tool}: {why}");
        }
        let nowhere = call(&server, "upload_file", json!({"host": "Tower", "file": "a", "remote_path": "/a"}));
        assert!(said(&nowhere).contains("under `[mcp]`"));
        assert_eq!(fake.looked_at.borrow().len(), visits, "no refused host was contacted");
        assert_eq!(fake.file_jobs.borrow().len(), jobs);
    }

    /// Input without looking, on the one host where looking is off.
    #[test]
    fn the_screen_comes_back_only_where_looking_is_allowed() {
        let fake = Fake::default();
        let server = per_host(&fake, "");
        let seen = call(&server, "press_key", json!({"host": "Tower", "key": "Enter"}));
        assert_eq!(pictures(&seen).len(), 1);

        let text = "[mcp]\nenabled = true\nview_screens = true\nsend_input = true\n\
                    [mcp.hosts.Tower]\nview_screens = false\n";
        let server = Server::new(&fake, crate::modules::Modules::parse(text).unwrap().mcp);
        let unseen = call(&server, "press_key", json!({"host": "Tower", "key": "Enter"}));
        assert_eq!(unseen["isError"], false);
        assert!(pictures(&unseen).is_empty());
        assert_eq!(unseen["content"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_hidden_host_is_neither_listed_nor_reached() {
        let fake = Fake::default();
        let text = "[mcp]\nenabled = true\nview_screens = true\nsend_input = true\n\
                    read_files = true\n[mcp.hosts.TOWER]\nhidden = true\n";
        let server = Server::new(&fake, crate::modules::Modules::parse(text).unwrap().mcp);
        let listed = call(&server, "list_hosts", json!({}));
        assert!(!listed.to_string().contains("Tower") && said(&listed).contains("Desk"));
        for (tool, arguments) in [
            ("screenshot", json!({"host": "Tower"})),
            ("click", json!({"host": "tower", "x": 1, "y": 1})),
            ("list_files", json!({"host": "Tower"})),
        ] {
            let refused = call(&server, tool, arguments);
            assert_eq!(refused["isError"], true, "{tool}");
            assert!(said(&refused).contains("No saved host"), "as if it were not saved");
        }
        assert!(fake.looked_at.borrow().is_empty() && fake.file_jobs.borrow().is_empty());
    }

    #[test]
    fn hosts_say_what_is_allowed_on_them_once_they_differ() {
        let fake = Fake::default();
        let plain = call(&server(&fake, true), "list_hosts", json!({}));
        assert!(!said(&plain).contains("allowed"));
        let server = per_host(&fake, "[mcp.hosts.Gone]\nsend_input = true\n");
        let listed: Value = serde_json::from_str(said(&call(&server, "list_hosts", json!({})))).unwrap();
        assert_eq!(listed[0]["allowed"], json!(["view_screens", "send_input", "run_macros", "read_files"]));
        assert_eq!(listed[1]["allowed"], json!([]));
        assert_eq!(server.unknown_hosts(), ["Gone"]);
    }

    fn with_tables<'a>(fake: &'a Fake, tables: &str) -> Server<&'a Fake> {
        let text = format!(
            "[mcp]\nenabled = true\nview_screens = true\nsend_input = true\nread_files = true\n{tables}"
        );
        Server::new(fake, crate::modules::Modules::parse(&text).unwrap().mcp)
    }

    /// A table with addresses covers the machine under whatever nickname,
    /// by any of its addresses, and not another host that has the name.
    #[test]
    fn a_table_with_addresses_covers_the_machine_not_the_nickname() {
        let fake = Fake::default();
        let server = with_tables(
            &fake,
            "[mcp.hosts.Safe]\naddresses = [\"10.1.2.3:5900\"]\nhidden = true\n\
             [mcp.hosts.Tower]\naddresses = [\"elsewhere.example.com\"]\nsend_input = false\n\
             [mcp.hosts.Office]\naddresses = [\"DESK.example.com\"]\nread_files = false\n",
        );
        // Tower is hidden through its second address, under a table of
        // another name; the table called Tower is about another machine.
        let listed = call(&server, "list_hosts", json!({}));
        assert!(!listed.to_string().contains("Tower"));
        let refused = call(&server, "click", json!({"host": "Tower", "x": 1, "y": 1}));
        assert!(said(&refused).contains("No saved host"));
        let files = call(&server, "list_files", json!({"host": "Desk"}));
        assert!(said(&files).contains("read_files"), "{}", said(&files));
        assert!(fake.looked_at.borrow().is_empty() && fake.file_jobs.borrow().is_empty());
        assert_eq!(server.unknown_hosts(), ["Tower"]);
    }

    /// Tables that go by nickname are checked against the saved hosts, and
    /// nothing is claimed when those cannot be read.
    #[test]
    fn tables_that_may_have_lost_their_host_are_found() {
        let fake = Fake::default();
        fake.more_hosts.borrow_mut().extend(["tower (2)", "Tower (two)", "Desk (3)", "Desk (4)"].map(String::from));
        let server = with_tables(
            &fake,
            "[mcp.hosts.Tower]\nhidden = true\n[mcp.hosts.Gone]\nhidden = true\n\
             [mcp.hosts.\"Desk (4)\"]\nsend_input = false\n\
             [mcp.hosts.Desk]\naddresses = [\"desk.example.com\"]\nhidden = true\n",
        );
        assert_eq!(server.unknown_hosts(), ["Gone"]);
        assert_eq!(server.renumbered_hosts(), [("tower (2)".to_string(), "Tower".to_string())]);

        // A table with addresses that merely carries the renamed host's
        // name is about another machine, and hides nothing of the matter.
        let labelled = with_tables(
            &fake,
            "[mcp.hosts.Tower]\nhidden = true\n\
             [mcp.hosts.\"tower (2)\"]\naddresses = [\"desk.example.com\"]\nsend_input = false\n",
        );
        assert_eq!(labelled.renumbered_hosts(), [("tower (2)".to_string(), "Tower".to_string())]);

        fake.unreadable.set(true);
        assert!(server.unknown_hosts().is_empty() && server.renumbered_hosts().is_empty());
        let refused = call(&server, "list_hosts", json!({}));
        assert_eq!(refused["isError"], true);
    }

    fn editing(fake: &Fake) -> Server<&Fake> {
        Server::new(
            fake,
            McpSettings {
                enabled: true,
                edit_macros: true,
                ..Default::default()
            },
        )
    }

    #[cfg(feature = "macros")]
    #[test]
    fn input_that_was_sent_can_be_saved_as_a_macro() {
        let fake = Fake::default();
        let all = |view_screens| {
            Server::new(
                &fake,
                McpSettings {
                    enabled: true,
                    view_screens,
                    send_input: true,
                    edit_macros: true,
                    ..Default::default()
                },
            )
        };
        let server = all(true);
        let nothing = call(&server, "save_recording", json!({"host": "Tower", "name": "Route"}));
        assert_eq!(nothing["isError"], true, "nothing was sent yet");
        call(&server, "click", json!({"host": "Tower", "x": 400, "y": 240}));
        call(&server, "type_text", json!({"host": "Tower", "text": "s3cret"}));
        call(&server, "press_key", json!({"host": "Tower", "key": "Up", "times": 3}));
        call(&server, "click", json!({"host": "Tower", "x": 2, "y": 479, "button": "double"}));
        let saved = call(&server, "save_recording", json!({"host": "Tower", "name": "Route"}));
        assert_eq!(saved["isError"], false, "{saved}");
        let (name, file, replaced) = fake.written.borrow()[0].clone();
        assert_eq!((name.as_str(), replaced), ("Route", false));
        assert!(!file.contains("s3cret"), "typed text stays out of the file");
        let stored: Value = serde_json::from_str(&file).unwrap();
        assert_eq!((&stored["record_w"], &stored["record_h"]), (&json!(800), &json!(480)));
        let kinds: Vec<&str> =
            stored["steps"].as_array().unwrap().iter().map(|step| step["type"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            [
                "verify_region_image", "click", "wait_ms", "comment", "repeat", "wait_ms",
                "verify_region_image", "double_click", "wait_ms"
            ]
        );
        // The checked spot is around the click and stays on the screen.
        let spot = |step: &Value| ["x", "y", "w", "h"].map(|key| step[key].as_u64().unwrap());
        assert_eq!(spot(&stored["steps"][0]), [368, 220, 64, 40]);
        assert_eq!(spot(&stored["steps"][6]), [0, 440, 64, 40]);
        assert!(stored["steps"][0]["reference_png"].as_str().unwrap().len() > 50);
        // What was saved is not saved twice.
        let again = call(&server, "save_recording", json!({"host": "Tower", "name": "Twice"}));
        assert_eq!(again["isError"], true);

        // Only the latest actions, and with the text when asked for.
        call(&server, "press_key", json!({"host": "Tower", "key": "a"}));
        call(&server, "type_text", json!({"host": "Tower", "text": "hello"}));
        let too_many = json!({"host": "Tower", "name": "Tail", "last": 3});
        assert_eq!(call(&server, "save_recording", too_many)["isError"], true);
        let tail = json!({"host": "Tower", "name": "Tail", "last": 1, "with_typed_text": true});
        assert_eq!(call(&server, "save_recording", tail)["isError"], false);
        let stored: Value = serde_json::from_str(&fake.written.borrow()[1].1).unwrap();
        assert_eq!(stored["steps"][0], json!({"type": "type_text", "text": "hello"}));
        assert_eq!(stored["steps"].as_array().unwrap().len(), 2);

        // The earlier action was not saved, so it is still there to save.
        let rest = call(&server, "save_recording", json!({"host": "Tower", "name": "Rest"}));
        assert_eq!(rest["isError"], false, "{rest}");
        let stored: Value = serde_json::from_str(&fake.written.borrow()[2].1).unwrap();
        assert_eq!(stored["steps"][0]["type"], "key_press");
        assert_eq!(stored["steps"].as_array().unwrap().len(), 2);
        fake.written.borrow_mut().pop();

        // Without leave to look, no picture of the screen gets into a macro.
        let blind = all(false);
        call(&blind, "click", json!({"host": "Tower", "x": 400, "y": 240}));
        call(&blind, "save_recording", json!({"host": "Tower", "name": "Blind"}));
        assert!(!fake.written.borrow()[2].1.contains("reference_png"));

        // Recording is part of editing macros.
        let plain = acting(&fake, true);
        call(&plain, "click", json!({"host": "Tower", "x": 1, "y": 1}));
        let refused = call(&plain, "save_recording", json!({"host": "Tower", "name": "No"}));
        assert_eq!(refused["isError"], true);
        assert_eq!(fake.written.borrow().len(), 3);
    }

    #[cfg(feature = "macros")]
    #[test]
    fn a_recording_holds_what_reached_the_host_and_nothing_else() {
        let fake = Fake::default();
        let settings = |hosts| McpSettings {
            enabled: true,
            view_screens: true,
            send_input: true,
            run_macros: true,
            edit_macros: true,
            hosts,
            ..Default::default()
        };
        let server = Server::new(&fake, settings(Default::default()));
        // A click that is refused (no picture was shown yet) was not sent.
        let guarded = json!({"host": "Tower", "x": 1, "y": 1, "only_if_unchanged": true});
        assert_eq!(call(&server, "click", guarded)["isError"], true);
        // A key that lost its connection after five of twelve presses.
        fake.breaks_after.set(Some(5));
        let broken = call(&server, "press_key", json!({"host": "Tower", "key": "Up", "times": 12}));
        assert_eq!(broken["isError"], true);
        // A macro that is run neither joins nor empties the recording.
        call(&server, "run_macro", json!({"host": "Tower", "macro": "Reboot"}));
        let saved = call(&server, "save_recording", json!({"host": "Tower", "name": "Five"}));
        assert_eq!(saved["isError"], false, "{saved}");
        let stored: Value = serde_json::from_str(&fake.written.borrow()[0].1).unwrap();
        assert_eq!(stored["steps"].as_array().unwrap().len(), 2, "{stored}");
        assert_eq!((&stored["steps"][0]["type"], &stored["steps"][0]["count"]), (&json!("repeat"), &json!(5)));

        // A write that fails forgets nothing.
        call(&server, "press_key", json!({"host": "Tower", "key": "a"}));
        let taken = call(&server, "save_recording", json!({"host": "Tower", "name": "Reboot"}));
        assert_eq!(taken["isError"], true, "the name is taken");
        let kept = call(&server, "save_recording", json!({"host": "Tower", "name": "Kept"}));
        assert_eq!(kept["isError"], false, "{kept}");

        // Where input may not be sent, none is saved as a macro either.
        let no_input = crate::modules::HostPermissions { send_input: Some(false), ..Default::default() };
        let closed = Server::new(&fake, settings([("Tower".to_string(), no_input)].into()));
        let refused = call(&closed, "save_recording", json!({"host": "Tower", "name": "No"}));
        assert_eq!(refused["isError"], true);
        assert!(said(&refused).contains("send_input"), "{refused}");
    }

    #[test]
    fn a_screen_of_another_size_is_another_screen() {
        let fake = Fake::default();
        let server = acting(&fake, true);
        call(&server, "screenshot", json!({"host": "Tower"}));
        // The same bytes, read as a screen turned on its side.
        for frame in server.shown.borrow_mut().values_mut() {
            (frame.width, frame.height) = (frame.height, frame.width);
        }
        let guarded = json!({"host": "Tower", "x": 5, "y": 5, "only_if_unchanged": true});
        assert_eq!(call(&server, "click", guarded)["isError"], true);
        assert!(fake.done.borrow().is_empty());
    }

    #[test]
    fn editing_macros_is_its_own_permission() {
        let fake = Fake::default();
        let names = |server: &Server<&Fake>| -> Vec<String> {
            let reply = ask(server, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
            let tools = reply["result"]["tools"].as_array().unwrap();
            tools.iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names(&editing(&fake)), ["list_hosts", "list_macros", "read_macro", "save_macro"]);
        assert_eq!(said(&call(&editing(&fake), "list_macros", json!({}))), "Reboot\nSet clock");
        let ran = call(&editing(&fake), "run_macro", json!({"host": "Tower", "macro": "Reboot"}));
        assert!(said(&ran).contains("run_macros"), "editing does not allow running");

        let running = acting(&fake, false);
        assert!(!names(&running).iter().any(|name| name == "save_macro"));
        for tool in ["read_macro", "save_macro"] {
            let refused = call(&running, tool, json!({"name": "Reboot", "steps": []}));
            assert_eq!(refused["isError"], true);
            assert!(said(&refused).contains("edit_macros"), "{tool}");
        }
        assert!(fake.written.borrow().is_empty() && fake.done.borrow().is_empty());
    }

    #[test]
    fn a_macro_is_read_by_its_listed_name_only() {
        let fake = Fake::default();
        let server = editing(&fake);
        let read = call(&server, "read_macro", json!({"name": "set CLOCK"}));
        let shown: Value = serde_json::from_str(said(&read)).unwrap();
        assert_eq!(shown, json!({"name": "Set clock", "steps": []}), "the file's name, not the stored one");
        for name in ["../app", "Format disk", ""] {
            let refused = call(&server, "read_macro", json!({"name": name}));
            assert_eq!(refused["isError"], true, "{name}");
        }
    }

    #[cfg(feature = "macros")]
    #[test]
    fn a_macro_is_created_and_only_replaced_when_asked() {
        let fake = Fake::default();
        let server = editing(&fake);
        let steps = json!([
            {"type": "label", "name": "again"},
            {"type": "click", "x": 10, "y": 20},
            {"type": "if_pixel_match", "x": 1, "y": 2, "r": 0, "g": 0, "b": 0, "tolerance": 5,
             "on_fail": [{"type": "call_sub", "name": "wake"}, {"type": "jump_to", "label": "again"}]},
        ]);
        let subs = json!([{"name": "wake", "steps": [{"type": "key_press", "keysym": 65293}]}]);
        let made = call(&server, "save_macro", json!({
            "name": "Log in", "steps": steps, "subs": subs, "record_w": 800, "record_h": 480,
        }));
        assert_eq!(said(&made), "Created macro \"Log in\" with 3 step(s).");
        {
            let written = fake.written.borrow();
            let (name, text, replaced) = &written[0];
            assert_eq!((name.as_str(), *replaced), ("Log in", false));
            let saved: crate::macro_engine::Macro = serde_json::from_str(text).unwrap();
            assert_eq!((saved.name.as_str(), saved.record_w, saved.record_h), ("Log in", 800, 480));
            assert_eq!(serde_json::to_value(&saved.steps).unwrap(), steps);
            assert_eq!(saved.subs.len(), 1);
        }

        let kept = call(&server, "save_macro", json!({"name": "reboot", "steps": []}));
        assert_eq!(kept["isError"], true);
        assert!(said(&kept).contains("replace"));
        assert_eq!(fake.written.borrow().len(), 1, "an existing macro is not touched");
        let replaced = call(&server, "save_macro", json!({"name": "reboot", "steps": [], "replace": true}));
        assert_eq!(said(&replaced), "Replaced macro \"Reboot\" with 0 step(s).");
        assert_eq!(fake.written.borrow()[1].0, "Reboot", "under the spelling it has");
        assert!(fake.written.borrow()[1].2);
    }

    /// Where macros differ only in case, the exact one is meant and no
    /// other is guessed.
    #[test]
    fn macros_that_differ_in_case_are_told_apart() {
        let fake = Fake::default();
        fake.more_macros.borrow_mut().extend(["reboot".to_string(), "REBOOT".into()]);
        let server = Server::new(
            &fake,
            McpSettings {
                enabled: true,
                run_macros: true,
                edit_macros: true,
                ..Default::default()
            },
        );
        call(&server, "run_macro", json!({"host": "Tower", "macro": "reboot"}));
        assert_eq!(*fake.done.borrow(), [Action::Macro("reboot".into())]);
        for tool in ["run_macro", "read_macro", "save_macro"] {
            let unsure = call(&server, tool, json!({
                "host": "Tower", "macro": "ReBoot", "name": "ReBoot", "steps": [], "replace": true,
            }));
            assert_eq!(unsure["isError"], true, "{tool}");
            assert!(said(&unsure).contains("Reboot, reboot, REBOOT"), "{tool}");
        }
        assert_eq!(fake.done.borrow().len(), 1);
        assert!(fake.written.borrow().is_empty());
        #[cfg(feature = "macros")]
        {
            call(&server, "save_macro", json!({"name": "REBOOT", "steps": [], "replace": true}));
            assert_eq!(fake.written.borrow()[0].0, "REBOOT");
        }
    }

    #[cfg(feature = "macros")]
    #[test]
    fn a_macro_that_is_unsafe_or_broken_is_not_saved() {
        let fake = Fake::default();
        let server = editing(&fake);
        let click = json!({"type": "click", "x": 1, "y": 1});
        let refused = [
            json!({"name": "../evil", "steps": [click]}),
            json!({"name": "a/b", "steps": [click]}),
            json!({"name": "C:\\x", "steps": [click]}),
            json!({"name": ".hidden", "steps": [click]}),
            json!({"name": "x".repeat(81), "steps": [click]}),
            json!({"name": "  ", "steps": [click]}),
            json!({"steps": [click]}),
            json!({"name": "New"}),
            json!({"name": "New", "steps": "click"}),
            json!({"name": "New", "steps": [{"type": "format_disk"}]}),
            json!({"name": "New", "steps": [{"type": "click", "x": 1}]}),
            json!({"name": "New", "steps": [click], "replace": "yes"}),
            json!({"name": "New", "steps": [click], "record_w": 70000}),
            json!({"name": "New", "steps": [{"type": "screenshot", "path": "/home/user/.bashrc"}]}),
            json!({"name": "New", "steps": [{"type": "repeat", "count": 2, "steps": [
                {"type": "group", "name": "g", "steps": [{"type": "screenshot", "path": "x.png"}]}]}]}),
            json!({"name": "New", "steps": [click],
                   "subs": [{"name": "s", "steps": [{"type": "screenshot", "path": "x.png"}]}]}),
            json!({"name": "New", "steps": [{"type": "call_sub", "name": "missing"}]}),
            json!({"name": "New", "steps": [{"type": "jump_to", "label": "missing"}]}),
            json!({"name": "New", "steps": [{"type": "jump_to", "label": "inner"},
                {"type": "group", "name": "g", "steps": [{"type": "label", "name": "inner"}]}]}),
        ];
        for arguments in refused {
            let result = call(&server, "save_macro", arguments.clone());
            assert_eq!(result["isError"], true, "{arguments}");
        }
        assert!(fake.written.borrow().is_empty());
    }

    /// The real folder: a new macro never lands on a file that is there,
    /// and a replaced one keeps its file.
    #[test]
    fn macros_are_written_inside_the_macros_folder() {
        let folder = std::env::temp_dir().join(format!("optivnc_mcp_write_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let saved = Saved::new(folder.clone()).unwrap();
        let macros = folder.join(MACROS_FOLDER);

        saved.write_macro("New", "one", false).unwrap();
        assert_eq!(std::fs::read_to_string(macros.join("New.json")).unwrap(), "one");
        assert!(saved.write_macro("New", "two", false).unwrap_err().contains("already exists"));
        assert_eq!(saved.macro_text("New").unwrap(), "one");
        saved.write_macro("New", "two", true).unwrap();
        assert_eq!(saved.macro_text("New").unwrap(), "two");

        std::fs::write(macros.join("Old.JSON"), "old").unwrap();
        saved.write_macro("Old", "newer", true).unwrap();
        assert_eq!(std::fs::read_to_string(macros.join("Old.JSON")).unwrap(), "newer");
        assert_eq!(saved.macros().unwrap(), ["New", "Old"]);
        assert_eq!(std::fs::read_dir(&macros).unwrap().count(), 2, "nothing left behind");

        std::fs::write(macros.join("Full.json"), vec![b' '; MAX_MACRO_BYTES]).unwrap();
        assert_eq!(saved.macro_text("Full").unwrap().len(), MAX_MACRO_BYTES);
        std::fs::write(macros.join("Huge.json"), vec![b' '; MAX_MACRO_BYTES + 1]).unwrap();
        assert!(saved.macro_text("Huge").unwrap_err().contains("larger"));
        std::fs::write(macros.join("Binary.json"), [0xff, 0xfe]).unwrap();
        assert!(saved.macro_text("Binary").unwrap_err().contains("not text"));

        // A leftover of an interrupted save is neither used nor harmed.
        std::fs::write(macros.join(".New.saving"), "leftover").unwrap();
        saved.write_macro("New", "three", true).unwrap();
        assert_eq!(saved.macro_text("New").unwrap(), "three");
        assert_eq!(std::fs::read_to_string(macros.join(".New.saving")).unwrap(), "leftover");
        assert!(saved.macro_text("Missing").is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A link in the macros folder to a file outside it is not a macro.
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_macros_folder_is_not_a_macro() {
        let folder = std::env::temp_dir().join(format!("optivnc_mcp_links_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let saved = Saved::new(folder.clone()).unwrap();
        let macros = folder.join(MACROS_FOLDER);
        std::fs::create_dir_all(&macros).unwrap();
        std::fs::write(folder.join("secret.json"), "secret").unwrap();
        std::fs::write(macros.join("Real.json"), "real").unwrap();
        std::os::unix::fs::symlink(folder.join("secret.json"), macros.join("Out.json")).unwrap();
        std::os::unix::fs::symlink(macros.join("Real.json"), macros.join("In.json")).unwrap();
        assert_eq!(saved.macros().unwrap(), ["In", "Real"]);
        assert!(saved.macro_text("Out").is_err());
        assert!(saved.write_macro("Out", "x", false).is_err(), "nor written through");
        assert_eq!(std::fs::read_to_string(folder.join("secret.json")).unwrap(), "secret");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Only `.json` files directly in the macros folder count as macros.
    #[test]
    fn macros_are_the_json_files_in_the_macros_folder() {
        let folder = std::env::temp_dir().join(format!("optivnc_mcp_macros_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let saved = Saved::new(folder.clone()).unwrap();
        assert_eq!(saved.macros(), Ok(Vec::new()), "no folder: no macros");
        let macros = folder.join(MACROS_FOLDER);
        std::fs::create_dir_all(macros.join("Nested.json")).unwrap();
        for file in ["Set clock.json", "reboot.JSON", "notes.txt"] {
            std::fs::write(macros.join(file), "{}").unwrap();
        }
        std::fs::write(macros.join("Nested.json").join("inner.json"), "{}").unwrap();
        assert_eq!(saved.macros().unwrap(), ["Set clock", "reboot"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn broken_and_unknown_requests_get_protocol_errors() {
        let fake = Fake::default();
        let server = server(&fake, true);
        let garbage: Value = serde_json::from_str(&server.handle_line("{nope").unwrap()).unwrap();
        assert_eq!(garbage["error"]["code"], -32700);
        assert!(garbage["id"].is_null());
        let unknown = ask(
            &server,
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
        );
        assert_eq!(unknown["error"]["code"], -32601);
        let tool = ask(
            &server,
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "format_disk"}}),
        );
        assert_eq!(tool["error"]["code"], -32602);
    }

    #[test]
    fn serving_answers_line_by_line_until_the_input_ends() {
        let fake = Fake::default();
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
            "\n\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n"
        );
        let mut output = Vec::new();
        server(&fake, false)
            .serve(input.as_bytes(), &mut output)
            .unwrap();
        let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains(r#""id":1"#) && lines[1].contains("list_hosts"));
    }
    /// An extension with one tool of its own, and one named like the
    /// server's `click`.
    struct Knocker;

    /// An extension whose tools take arguments the server reads itself.
    struct Greedy;

    impl Extension for Greedy {
        fn tools(&self) -> Vec<ExtensionTool> {
            ["host", "address", "scale", "format", "changes_only"]
                .into_iter()
                .map(|argument| ExtensionTool {
                    name: format!("with_{argument}"),
                    description: "Takes what is the server's.".into(),
                    properties: json!({ argument: { "type": "integer" } }),
                    required: Vec::new(),
                })
                .collect()
        }

        fn inputs(&self, tool: &str, _: &Value) -> Result<(Vec<Input>, String), String> {
            panic!("{tool} is not handed over");
        }
    }

    #[test]
    fn an_extension_tool_cannot_take_the_servers_own_arguments() {
        for view_screens in [true, false] {
            let fake = Fake::default();
            let server = acting(&fake, view_screens).with_extension(Box::new(Greedy));
            let listed = serde_json::to_string(&server.tools()).unwrap();
            for argument in ["host", "address", "scale", "format", "changes_only"] {
                let tool = format!("with_{argument}");
                assert!(!listed.contains(&tool), "{tool} is offered");
                let answer = call(&server, &tool, json!({"host": "Tower", argument: 1}));
                assert_ne!(answer["isError"], false, "{tool} ran: {answer}");
            }
        }
    }

    impl Extension for Knocker {
        fn tools(&self) -> Vec<ExtensionTool> {
            ["knock", "click"]
                .into_iter()
                .map(|name| ExtensionTool {
                    name: name.into(),
                    description: "Knock on a saved host.".into(),
                    properties: json!({ "times": { "type": "integer" } }),
                    required: vec!["times".into()],
                })
                .collect()
        }

        fn inputs(&self, tool: &str, arguments: &Value) -> Result<(Vec<Input>, String), String> {
            assert_eq!(tool, "knock", "the server's own tools are not handed over");
            let times = arguments["times"].as_u64().ok_or("Give \"times\".")? as usize;
            let knock = [
                Input::Click { x: 5, y: 6, kind: Click::Left },
                Input::Wait(1),
            ];
            let inputs = (0..times).flat_map(|_| knock.clone()).collect();
            Ok((inputs, format!("Knocked {times} time(s)")))
        }
    }

    #[test]
    fn an_extension_adds_tools_that_send_input_where_that_is_allowed() {
        let fake = Fake::default();
        let server = acting(&fake, true).with_extension(Box::new(Knocker));
        let offered = ask(&server, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
        let tools = offered["result"]["tools"].as_array().unwrap().clone();
        let knock = tools.iter().find(|tool| tool["name"] == "knock").expect("offered");
        assert_eq!(knock["inputSchema"]["required"], json!(["host", "times"]));
        assert!(knock["inputSchema"]["properties"]["scale"].is_object(), "takes the picture options");
        assert_eq!(knock["annotations"]["readOnlyHint"], false);
        assert_eq!(tools.iter().filter(|tool| tool["name"] == "click").count(), 1);

        let knocked = call(&server, "knock", json!({"host": "Tower", "times": 2}));
        assert_eq!(knocked["isError"], false);
        assert_eq!(said(&knocked), "Knocked 2 time(s) on Tower (relay.example.com:50306).");
        assert_eq!(pictures(&knocked).len(), 1, "the screen afterwards");
        let click = Input::Click { x: 5, y: 6, kind: Click::Left };
        assert_eq!(
            *fake.done.borrow(),
            [Action::Inputs(vec![click.clone(), Input::Wait(1), click, Input::Wait(1)])]
        );
        // The server's own click stays its own.
        call(&server, "click", json!({"host": "Tower", "x": 1, "y": 2}));
        assert!(matches!(fake.done.borrow().last(), Some(Action::Click { x: 1, y: 2, .. })));

        // What the extension refuses, or asks too much of, reaches no host.
        let sent = fake.done.borrow().len();
        for arguments in [
            json!({"host": "Tower"}),
            json!({"host": "Tower", "times": MAX_INPUTS}),
            json!({"host": "Nowhere", "times": 1}),
        ] {
            assert_eq!(call(&server, "knock", arguments)["isError"], true);
        }
        assert_eq!(fake.done.borrow().len(), sent);
    }

    #[test]
    fn an_extension_tool_is_not_offered_or_run_without_send_input() {
        let fake = Fake::default();
        let looking = server(&fake, true).with_extension(Box::new(Knocker));
        let offered = ask(&looking, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
        let tools = offered["result"]["tools"].as_array().unwrap().clone();
        assert!(!tools.iter().any(|tool| tool["name"] == "knock"));
        let refused = call(&looking, "knock", json!({"host": "Tower", "times": 1}));
        assert_eq!(refused["isError"], true);
        assert!(said(&refused).contains("send_input"));
        assert!(fake.done.borrow().is_empty());
        // Without the extension the name means nothing.
        let plain = ask(
            &acting(&fake, true),
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                   "params": {"name": "knock", "arguments": {"host": "Tower", "times": 1}}}),
        );
        assert!(plain["error"]["message"].as_str().unwrap().contains("Unknown tool"));
    }
}
