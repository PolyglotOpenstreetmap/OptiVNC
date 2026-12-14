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
    pub png: Vec<u8>,
}

/// Where the server gets its answers; the real one is [`Saved`].
pub trait Backend {
    /// The saved hosts, read afresh so changes made in the GUI show up.
    fn hosts(&self) -> Result<Vec<HostView>, String>;
    /// Connect to `host:vnc_port` with its stored password, do `action`
    /// if there is one, and return what the screen shows afterwards.
    fn visit(&self, host: &str, vnc_port: u16, action: Option<&Action>)
    -> Result<Screen, String>;
    /// Names of the macros the user put in the macros folder.
    fn macros(&self) -> Result<Vec<String>, String>;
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
    /// A key, as an X11 keysym, with the modifier keys held meanwhile.
    Key { modifiers: Vec<u32>, key: u32 },
    /// A macro from the macros folder, by name.
    Macro(String),
}

/// The longest text one `type_text` call may send.
const MAX_TYPED: usize = 2000;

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
    settings: McpSettings,
}

/// A tool's answer: content blocks, or a message for the assistant.
type ToolResult = Result<Vec<Value>, String>;

fn text(text: impl Into<String>) -> Value {
    json!({ "type": "text", "text": text.into() })
}

impl<B: Backend> Server<B> {
    pub fn new(backend: B, settings: McpSettings) -> Self {
        Self { backend, settings }
    }

    /// Answer messages from `input` on `output` until the input ends.
    pub fn serve(&self, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if let Some(reply) = self.handle_line(&line) {
                output.write_all(reply.as_bytes())?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }

    /// The reply to one message, as one line of JSON; `None` for blank
    /// lines, notifications and replies, which get no answer.
    pub fn handle_line(&self, line: &str) -> Option<String> {
        if line.trim().is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(message) => self.handle(&message)?,
            Err(error) => failure(Value::Null, -32700, &format!("Not JSON: {error}")),
        };
        Some(reply.to_string())
    }

    fn handle(&self, message: &Value) -> Option<Value> {
        let method = message.get("method").and_then(Value::as_str);
        // No id: a notification. No method: a reply to something we never
        // asked. Neither is answered.
        let id = message.get("id").filter(|id| !id.is_null())?.clone();
        let Some(method) = method else {
            return Some(failure(id, -32600, "The message names no method."));
        };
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
                    and return its screen as a PNG image. Sends no input.",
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
                    }
                }), &["x", "y"]),
                "annotations": acts,
            }));
            tools.push(json!({
                "name": "type_text",
                "description": format!("Type text on a saved host, as if on its keyboard. \
                    It does not press Enter; use press_key for that.{after}"),
                "inputSchema": with_host(json!({
                    "text": { "type": "string", "maxLength": MAX_TYPED }
                }), &["text"]),
                "annotations": acts,
            }));
            tools.push(json!({
                "name": "press_key",
                "description": format!("Press one key on a saved host, optionally with \
                    modifiers: \"Enter\", \"Escape\", \"F5\", \"Down\", \"a\", \
                    \"Ctrl+c\", \"Alt+F4\".{after}"),
                "inputSchema": with_host(json!({
                    "key": { "type": "string" }
                }), &["key"]),
                "annotations": acts,
            }));
        }
        if self.settings.run_macros {
            tools.push(json!({
                "name": "list_macros",
                "description": "List the macros the user made available to run.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": read_only,
            }));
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
        tools
    }

    /// Why a tool is refused, when its permission is off.
    fn refusal(&self, tool: &str) -> Option<String> {
        let (allowed, what, key) = match tool {
            "screen_info" | "screenshot" => {
                (self.settings.view_screens, "Looking at screens", "view_screens")
            }
            "click" | "type_text" | "press_key" => {
                (self.settings.send_input, "Sending input", "send_input")
            }
            "list_macros" | "run_macro" => (self.settings.run_macros, "Running macros", "run_macros"),
            _ => return None,
        };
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
                let kind = match word("button").unwrap_or("left") {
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
                Ok((Action::Key { modifiers, key }, format!("Pressed {}", spelled.trim())))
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
            let known = self.backend.macros()?;
            let found = known
                .iter()
                .find(|name| name.eq_ignore_ascii_case(asked))
                .ok_or_else(|| format!("There is no macro \"{asked}\". Use a name from list_macros."))?;
            action = Action::Macro(found.clone());
        }
        let (shown, at) = self.screen(arguments, Some(&action))?;
        let mut content = vec![text(format!("{done} on {at}."))];
        if self.settings.view_screens {
            content.push(picture(&shown));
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
            "click" | "type_text" | "press_key" | "run_macro" => self.act(name, arguments),
            "list_macros" => self.backend.macros().map(|names| {
                vec![text(if names.is_empty() {
                    "The macros folder holds no macros.".to_string()
                } else {
                    names.join("\n")
                })]
            }),
            "screen_info" => self.screen(arguments, None).map(|(shown, at)| {
                vec![text(format!(
                    "{at}: desktop \"{}\", {}×{} pixels",
                    shown.name, shown.width, shown.height
                ))]
            }),
            "screenshot" => self.screen(arguments, None).map(|(shown, at)| {
                vec![
                    text(format!(
                        "{at}: desktop \"{}\", {}×{} pixels",
                        shown.name, shown.width, shown.height
                    )),
                    picture(&shown),
                ]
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

    fn list_hosts(&self) -> ToolResult {
        let hosts = self.backend.hosts()?;
        if hosts.is_empty() {
            return Ok(vec![text("No hosts are saved in OptiVNC.")]);
        }
        let listed: Vec<Value> = hosts
            .iter()
            .map(|host| {
                json!({
                    "nickname": host.nickname,
                    "addresses": host.addresses.iter().map(|a| json!({
                        "host": a.host,
                        "vnc_port": a.vnc_port,
                        "sftp_port": a.sftp_port,
                    })).collect::<Vec<_>>(),
                    "sftp_accounts": host.accounts,
                })
            })
            .collect();
        let pretty = serde_json::to_string_pretty(&listed).map_err(|e| e.to_string())?;
        Ok(vec![text(pretty)])
    }

    /// The screen of the saved host the arguments name, and "nickname
    /// (host:port)" for the answer.
    fn screen(
        &self,
        arguments: &Value,
        action: Option<&Action>,
    ) -> Result<(Screen, String), String> {
        let wanted = arguments
            .get("host")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .ok_or("Give the nickname of a saved host as \"host\".")?;
        let hosts = self.backend.hosts()?;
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
        let spelled = |a: &AddressView| format!("{}:{}", a.host, a.vnc_port);
        let address = match arguments.get("address").and_then(Value::as_str) {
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
        let shown = self
            .backend
            .visit(&address.host, address.vnc_port, action)?;
        Ok((shown, format!("{} ({})", host.nickname, spelled(address))))
    }
}

fn picture(shown: &Screen) -> Value {
    json!({
        "type": "image",
        "data": base64::engine::general_purpose::STANDARD.encode(&shown.png),
        "mimeType": "image/png",
    })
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
}

/// How long a host gets to connect and send its first picture.
const SCREEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);
/// How long a macro may run.
const MACRO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
/// How long a host gets to react to input before its screen is read.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(600);
/// The folder, inside the settings folder, whose macros may be run.
pub const MACROS_FOLDER: &str = "macros";

impl Saved {
    pub fn new(folder: std::path::PathBuf) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        Ok(Self { folder, runtime })
    }

    fn macros_folder(&self) -> std::path::PathBuf {
        self.folder.join(MACROS_FOLDER)
    }

    async fn perform(
        &self,
        session: &mut crate::automation::VncSession,
        action: &Action,
    ) -> Result<(), String> {
        let sent = match action {
            Action::Click { x, y, kind } => {
                let (x, y) = (*x, *y);
                if x >= session.width() || y >= session.height() {
                    return Err(format!(
                        "({x},{y}) is outside the {}×{} screen.",
                        session.width(),
                        session.height()
                    ));
                }
                match kind {
                    Click::Left => session.click(x, y).await,
                    Click::Right => session.right_click(x, y).await,
                    Click::Double => session.double_click(x, y).await,
                }
            }
            Action::Type(typed) => session.type_text(typed).await,
            Action::Key { modifiers, key } if modifiers.is_empty() => session.key_press(*key).await,
            Action::Key { modifiers, key } => session.key_combo(modifiers, *key).await,
            Action::Macro(name) => return self.play(session, name).await,
        };
        sent.map_err(|error| error.to_string())
    }

    #[cfg(feature = "macros")]
    async fn play(
        &self,
        session: &mut crate::automation::VncSession,
        name: &str,
    ) -> Result<(), String> {
        let path = self.macros_folder().join(format!("{name}.json"));
        let recorded = crate::macro_engine::Macro::load(&path.to_string_lossy())
            .map_err(|error| format!("Macro \"{name}\" could not be read: {error}"))?;
        session
            .play_macro(&recorded)
            .await
            .map_err(|error| format!("Macro \"{name}\" stopped: {error}"))
    }

    #[cfg(not(feature = "macros"))]
    async fn play(
        &self,
        _session: &mut crate::automation::VncSession,
        _name: &str,
    ) -> Result<(), String> {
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

    fn macros(&self) -> Result<Vec<String>, String> {
        let folder = self.macros_folder();
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("Cannot read {}: {error}", folder.display())),
        };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            })
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
            .collect();
        names.sort();
        Ok(names)
    }

    fn visit(
        &self,
        host: &str,
        vnc_port: u16,
        action: Option<&Action>,
    ) -> Result<Screen, String> {
        let at = format!("{host}:{vnc_port}");
        let stored = keyring::Entry::new("optivnc", &at)
            .and_then(|entry| entry.get_password())
            .map_err(|_| {
                format!(
                    "No password is stored for {at}. The user has to connect to it once in \
                     OptiVNC first."
                )
            })?;
        // The viewer's marker for a server that needs no password.
        let password = (stored != "__no_auth__").then_some(stored);
        let policy = eframe::get_value(&self.settings()?, "tls_policy").unwrap_or_default();
        // A macro may wait for things on screen; anything else is quick.
        let patience = match action {
            Some(Action::Macro(_)) => MACRO_TIMEOUT,
            _ => SCREEN_TIMEOUT,
        };
        self.runtime.block_on(async {
            let look = async {
                #[allow(unused_mut)]
                let mut session = crate::automation::VncSession::connect_with_policy(
                    host,
                    vnc_port,
                    password.as_deref(),
                    policy,
                )
                .await
                .map_err(|error| format!("Could not connect to {at}: {error}"))?;
                if let Some(action) = action {
                    self.perform(&mut session, action)
                        .await
                        .map_err(|error| format!("On {at}: {error}"))?;
                    // Give the host a moment to react, then fetch what
                    // changed. A host that sends nothing new is fine.
                    tokio::time::sleep(SETTLE).await;
                    let _ = session.refresh().await;
                }
                let picture = session.screenshot().await.to_image();
                let mut png = std::io::Cursor::new(Vec::new());
                picture
                    .write_to(&mut png, image::ImageFormat::Png)
                    .map_err(|error| format!("Could not encode the screen: {error}"))?;
                Ok(Screen {
                    name: session.name().to_string(),
                    width: session.width(),
                    height: session.height(),
                    png: png.into_inner(),
                })
            };
            tokio::time::timeout(patience, look)
                .await
                .unwrap_or_else(|_| Err(format!("{at} did not finish in time.")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Two hosts; records which endpoints were looked at.
    #[derive(Default)]
    struct Fake {
        looked_at: RefCell<Vec<(String, u16)>>,
        done: RefCell<Vec<Action>>,
    }

    impl Backend for &Fake {
        fn hosts(&self) -> Result<Vec<HostView>, String> {
            let address = |host: &str, vnc_port, sftp_port| AddressView {
                host: host.into(),
                vnc_port,
                sftp_port,
            };
            Ok(vec![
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
            ])
        }

        fn macros(&self) -> Result<Vec<String>, String> {
            Ok(vec!["Reboot".into(), "Set clock".into()])
        }

        fn visit(
            &self,
            host: &str,
            vnc_port: u16,
            action: Option<&Action>,
        ) -> Result<Screen, String> {
            self.looked_at.borrow_mut().push((host.into(), vnc_port));
            if let Some(action) = action {
                self.done.borrow_mut().push(action.clone());
            }
            if host == "desk.example.com" {
                return Err("No password is stored for desk.example.com:5900.".into());
            }
            Ok(Screen {
                name: "tower desktop".into(),
                width: 800,
                height: 480,
                png: vec![1, 2, 3],
            })
        }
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
        assert_eq!(said(&clicked), "Clicked (10,20) on Tower (relay.example.com:50306).");
        assert_eq!(clicked["content"][1]["type"], "image", "the screen afterwards");
        call(&server, "click", json!({"host": "Tower", "x": 1, "y": 2, "button": "double"}));
        let typed = call(&server, "type_text", json!({"host": "Tower", "text": "s3cret"}));
        assert_eq!(said(&typed), "Typed 6 character(s) on Tower (relay.example.com:50306).");
        assert!(!typed.to_string().contains("s3cret"), "typed text is not echoed");
        call(&server, "press_key", json!({"host": "Tower", "key": "Enter"}));
        call(&server, "press_key", json!({"host": "Tower", "key": "ctrl+Shift+F5", "address": "10.1.2.3:5900"}));
        assert_eq!(
            *fake.done.borrow(),
            [
                Action::Click { x: 10, y: 20, kind: Click::Left },
                Action::Click { x: 1, y: 2, kind: Click::Double },
                Action::Type("s3cret".into()),
                Action::Key { modifiers: vec![], key: k::RETURN },
                Action::Key { modifiers: vec![k::CTRL_L, k::SHIFT_L], key: k::F5 },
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
        assert!(
            shot["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("800×480")
        );
        assert_eq!(shot["content"][1]["type"], "image");
        assert_eq!(shot["content"][1]["mimeType"], "image/png");
        assert_eq!(shot["content"][1]["data"], "AQID");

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
}
