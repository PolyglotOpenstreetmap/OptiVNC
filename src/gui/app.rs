use std::time::Duration;

use egui::{
    Color32, Rect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, vec2,
};

use tracing::{debug, warn};

use crate::bridge::{Bridge, BridgeEvent, TlsPolicy, VncCommand};
use crate::connections::SavedConnection;
use crate::credentials::noted;
use crate::vnc::STORE_UNAVAILABLE;
use crate::hosts::{HostAddress, HostList};
use crate::rules::Rules;
use crate::gui::overlay::screen_to_vnc;
use crate::input::{button, keysym};
use crate::gui::session_windows;
use crate::session_manager::{SessionId, SessionManager};

#[cfg(feature = "macros")]
mod macro_ui;

// ── App state ─────────────────────────────────────────────────────────────────

#[derive(PartialEq)]
enum ConnState {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}


/// Storage key for [`OptiVncApp::vnc_file_password`].
const VNC_FILE_PASSWORD_KEY: &str = "vnc_file_password";

/// What the post-connect "save this connection?" prompt should offer.
enum SaveConnectionPrompt {
    /// host:port isn't in the saved-connections list at all.
    New,
    /// host:port is already saved as `nickname`, but we just connected with
    /// a password the keyring didn't already have on file for it.
    UpdatedCredential { nickname: String },
}

/// A save-under-`nickname` request that collided with an existing entry —
/// staged until the user confirms (or cancels) overwriting it.
struct PendingOverwrite {
    nickname: String,
    host: String,
    port: u16,
    /// The entry's `(host, port)` when the prompt was raised.
    replaces: Option<(String, u16)>,
}

// ── Main app struct ───────────────────────────────────────────────────────────

/// Per-connection state: the connection form, the live bridge and the macro
/// recorder/player/overlays of ONE VNC session. Shared preferences stay on
/// [`OptiVncApp`].
pub struct VncSession {
    // ── Connection form ───────────────────────────────────────────────────────
    host: String,
    port_str: String,
    password: String,
    show_password: bool,
    /// Give the password field keyboard focus on the next frame.
    focus_password: bool,
    /// The `host:port` the most recent Connect was actually sent to. The form
    /// fields can be edited while connected, so this (not the form) says
    /// which endpoint the live connection talks to.
    connect_target: Option<(String, u16)>,
    /// The endpoint of the attempt whose `Connected` event the bridge has
    /// confirmed; only this (never the merely requested `connect_target`)
    /// says what the live connection talks to.
    confirmed_target: Option<(String, u16)>,
    /// Id of the most recent Connect sent (0 = none yet). Never reused, also
    /// advanced on disconnect, and carried through the bridge so only the
    /// matching attempt's `Connected` event confirms an endpoint.
    attempt_seq: u64,
    /// Set right before sending Connect: true if the password we're about to
    /// try is *not* what the keyring already has on file for this host:port
    /// (i.e. the user typed it fresh, or corrected a stale/missing one).
    connecting_with_new_credential: bool,
    /// The password that attempt was sent with; the form may change meanwhile.
    connect_password: String,
    /// The password in the form was typed there, not looked up for its host.
    password_typed: bool,
    /// The remote screen was drawn on the last frame, and got the keyboard.
    /// Otherwise keys held there are released: their release is not seen.
    canvas_drawn: bool,
    keyboard_live: bool,
    /// Tab went to the remote on the last frame.
    tab_sent: bool,
    /// The current session runs inside a TLS tunnel.
    encrypted: bool,
    /// Set when the server's certificate differs from the pinned one and the
    /// user has to decide whether to trust the new one.
    cert_prompt: Option<CertPrompt>,
    /// Path of the `.vnc` file this session was opened from, if any — lets
    /// "save as .vnc file" update that same file instead of always prompting
    /// for a fresh location.
    current_vnc_path: Option<std::path::PathBuf>,
    /// The saved host the name of the opened `.vnc` file points at (by the
    /// rules' file-name marker), with the endpoint the file gave. Once a
    /// connection to exactly that endpoint succeeds, it is recorded as
    /// another address of that host.
    vnc_file_host: Option<(u64, String, u16)>,
    // Drafts belong to the session that is editing or connecting.
    selected_connection: Option<String>,
    new_nickname: String,
    pending_save_connection: Option<SaveConnectionPrompt>,
    pending_overwrite: Option<PendingOverwrite>,
    /// Id and nickname of the saved host a delete prompt shows.
    pending_delete: Option<crate::hosts::ShownHost>,

    // ── Runtime state ─────────────────────────────────────────────────────────
    conn: ConnState,
    vnc_w: u16,
    vnc_h: u16,
    vnc_name: String,

    // ── Bridge ────────────────────────────────────────────────────────────────
    bridge: Option<Bridge>,

    // ── Framebuffer display ───────────────────────────────────────────────────
    texture: Option<TextureHandle>,
    /// Latest raw RGBA bytes (kept for colour sampling when adding regions)
    last_frame: Vec<u8>,

    #[cfg(feature = "macros")]
    mac: macro_ui::MacroState,

    /// Last (x, y) sent as a hover/move PointerEvent — used to suppress
    /// redundant duplicate sends on frames where the mouse hasn't moved
    /// (egui reports `hovered()` every repaint, not just on movement).
    last_pointer_sent: Option<(u16, u16)>,
    /// Where the mouse button now down (or just let go) was pressed.
    press_pos: Option<egui::Pos2>,
    /// Where the remote pointer is while a drag holds the left button there.
    drag_at: Option<(u16, u16)>,
    /// How far the wheel has turned (in steps, up is positive) since the last
    /// step that was sent: a touchpad turns it a little at a time.
    wheel: f32,

    // ── Read-only ─────────────────────────────────────────────────────────────
    /// View only: mouse and keyboard input is not sent to the remote.
    read_only: bool,
    /// When (in egui seconds) the latest clicks and key presses that
    /// read-only held back happened, within [`BLOCKED_INPUT_WINDOW`].
    blocked_input: Vec<f64>,
    /// Until when the "not responding to input" notice shows.
    read_only_notice_until: f64,
    /// Keys whose press reached the remote and whose release has not yet,
    /// released when read-only is switched on so none stays down there.
    keys_down: std::cell::RefCell<Vec<u32>>,
    /// Keys to release as soon as the bridge has room for it, last one first.
    to_release: std::cell::RefCell<Vec<u32>>,

    // ── Status bar ────────────────────────────────────────────────────────────
    status: String,

}

/// How far a touchpad scrolls (in points) for one step of the wheel.
const WHEEL_STEP_POINTS: f32 = 40.0;

/// Clicks and key presses on a read-only session this close together (in
/// seconds) count as the user trying to control it.
const BLOCKED_INPUT_WINDOW: f64 = 5.0;
/// This many of them show the read-only notice.
const BLOCKED_INPUT_LIMIT: usize = 3;
/// How long the notice stays, in seconds; more attempts keep it up.
const READ_ONLY_NOTICE_SECS: f64 = 8.0;
/// What the read-only notice says, in the window title and on the screen.
const READ_ONLY_NOTICE: &str =
    "Read-only: not responding to your mouse and keyboard. Untick Read-only in the toolbar to control it";

impl VncSession {
    /// Start a new connection attempt to the form's host on `port`: records the
    /// requested target, invalidates any earlier confirmation and returns the
    /// id to tag the Connect command with.
    fn begin_attempt(&mut self, port: u16) -> u64 {
        self.attempt_seq += 1;
        self.connect_target = Some((self.host.clone(), port));
        self.connect_password = self.password.clone();
        self.confirmed_target = None;
        self.attempt_seq
    }

    /// The status line of a connection.
    fn connected_status(&self) -> String {
        let (lock, note) = if self.encrypted { ("🔒", "") } else { ("🔓", "  not encrypted") };
        format!("{lock} Connected — {}  ({}×{}){note}", self.vnc_name, self.vnc_w, self.vnc_h)
    }

    /// The port in the form; an empty field stands for the usual one.
    fn form_port(&self) -> Option<u16> {
        match self.port_str.trim() {
            "" => Some(crate::hosts::DEFAULT_VNC_PORT),
            port => port.parse().ok().filter(|&port| port != 0),
        }
    }

    /// Put a password that belongs to the form's host in the form.
    fn fill_password(&mut self, password: String) {
        self.password = password;
        self.password_typed = false;
    }

    /// The form may have been edited since the last attempt: back to what
    /// that was made with.
    fn restore_attempt(&mut self) {
        let Some((host, port)) = self.connect_target.clone() else {
            return;
        };
        let port = port.to_string();
        if self.host != host || self.port_str != port {
            (self.host, self.port_str) = (host, port);
            self.selected_connection = None;
            self.current_vnc_path = None;
        }
        self.fill_password(self.connect_password.clone());
    }

    /// A `Connected` event for `attempt` arrived. Confirms the requested target
    /// and returns true only if it is the latest attempt.
    fn confirm_attempt(&mut self, attempt: u64) -> bool {
        if attempt == 0 || attempt != self.attempt_seq {
            return false;
        }
        self.confirmed_target = self.connect_target.clone();
        self.confirmed_target.is_some()
    }

    /// Send a command to this session's bridge. Errors (like a closed
    /// channel) are returned so call sites can keep their `.ok()`.
    /// A read-only session refuses mouse and keyboard input this way.
    fn send_cmd(&self, cmd: VncCommand) -> Result<(), std::sync::mpsc::SendError<VncCommand>> {
        if self.read_only && cmd.is_remote_input() {
            return Err(std::sync::mpsc::SendError(cmd));
        }
        self.send_past_read_only(cmd)
    }

    /// [`Self::send_cmd`] without the read-only check: only for releasing
    /// what was pressed before (keys, mouse buttons), never for new input.
    fn send_past_read_only(
        &self,
        cmd: VncCommand,
    ) -> Result<(), std::sync::mpsc::SendError<VncCommand>> {
        if let VncCommand::Key { keysym, down } = cmd {
            let mut keys_down = self.keys_down.borrow_mut();
            keys_down.retain(|&k| k != keysym);
            self.to_release.borrow_mut().retain(|&k| k != keysym);
            if down {
                keys_down.push(keysym);
            }
        }
        match &self.bridge {
            Some(b) => b.cmd_tx.send(cmd),
            None => Err(std::sync::mpsc::SendError(cmd)),
        }
    }

    /// Move the remote pointer. Unlike a click or a key, a move is dropped
    /// rather than waited for when the bridge is behind (a stalled connection):
    /// there are so many that the window would freeze. False if it was not sent.
    fn send_move(&self, x: u16, y: u16) -> bool {
        self.send_move_with(x, y, 0)
    }

    /// [`Self::send_move`] with these buttons down, besides that of a drag.
    fn send_move_with(&self, x: u16, y: u16, buttons: u8) -> bool {
        let buttons = buttons | if self.drag_at.is_some() { button::LEFT } else { 0 };
        let cmd = VncCommand::Pointer { x, y, buttons };
        !(self.read_only && cmd.is_remote_input())
            && self.bridge.as_ref().is_some_and(|b| b.cmd_tx.try_send(cmd).is_ok())
    }

    /// Send the wheel steps of this frame, each a press and release of a
    /// button. Like moves, they are dropped when the bridge is behind.
    fn send_wheel(&mut self, ctx: &egui::Context, (x, y): (u16, u16)) {
        let turned: f32 = ctx.input(|i| {
            i.events
                .iter()
                .map(|event| match event {
                    egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => {
                        delta.y / WHEEL_STEP_POINTS
                    }
                    egui::Event::MouseWheel { delta, .. } => delta.y,
                    _ => 0.0,
                })
                .sum()
        });
        if turned * self.wheel < 0.0 {
            self.wheel = 0.0;
        }
        self.wheel += turned;
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        let button = if steps > 0.0 { button::SCROLL_UP } else { button::SCROLL_DOWN };
        for _ in 0..steps.abs() as u32 {
            if !self.send_move_with(x, y, button) {
                return;
            }
            if !self.send_move(x, y) {
                // The next frame's move lets go of it.
                self.last_pointer_sent = None;
                return;
            }
        }
    }

    /// Let go of the left button a drag holds, also when read-only. If the
    /// bridge has no room now, the next frame tries again.
    fn end_drag(&mut self) {
        let Some((x, y)) = self.drag_at else { return };
        let release = VncCommand::Pointer { x, y, buttons: 0 };
        let sent = self.bridge.as_ref().map(|b| b.cmd_tx.try_send(release));
        if !matches!(sent, Some(Err(std::sync::mpsc::TrySendError::Full(_)))) {
            self.drag_at = None;
            self.last_pointer_sent = Some((x, y));
        }
    }

    /// A click or key press the read-only session held back, at `now`
    /// (egui seconds). The third within [`BLOCKED_INPUT_WINDOW`] shows the
    /// notice, and every later one while it shows keeps it up.
    fn note_blocked_input(&mut self, now: f64) {
        self.blocked_input.retain(|&t| now - t < BLOCKED_INPUT_WINDOW);
        self.blocked_input.push(now);
        if self.read_only_notice(now) || self.blocked_input.len() >= BLOCKED_INPUT_LIMIT {
            self.read_only_notice_until = now + READ_ONLY_NOTICE_SECS;
        }
    }

    /// Release on the remote the keys whose press reached it and whose
    /// release has not, past the read-only check. What the bridge has no room
    /// for now is sent later (see `poll_session_events`): the window must not
    /// freeze until a long text is typed.
    fn release_keys_down(&self) {
        self.to_release.borrow_mut().append(&mut self.keys_down.borrow_mut());
        self.send_releases();
    }

    fn send_releases(&self) {
        use std::sync::mpsc::TrySendError;
        let mut keys = self.to_release.borrow_mut();
        while let Some(&keysym) = keys.last() {
            let release = VncCommand::Key { keysym, down: false };
            let sent = self.bridge.as_ref().map(|b| b.cmd_tx.try_send(release));
            if matches!(sent, Some(Err(TrySendError::Full(_)))) {
                return;
            }
            keys.pop();
        }
    }

    /// [`Self::release_keys_down`], unless a macro is playing: the bridge
    /// then drops the keys, and they are released when it ends.
    fn release_keys_when_possible(&self) {
        if !self.drops_keys() {
            self.release_keys_down();
        }
    }

    /// Whether a macro is playing, so that the bridge drops keys.
    fn drops_keys(&self) -> bool {
        #[cfg(feature = "macros")]
        return self.mac.play_ending;
        #[cfg(not(feature = "macros"))]
        false
    }

    /// Whether the read-only notice shows at `now`.
    fn read_only_notice(&self, now: f64) -> bool {
        self.read_only && now < self.read_only_notice_until
    }

    /// Stop a playing or paused macro, if there is one.
    #[cfg(feature = "macros")]
    fn stop_macro(&mut self) {
        if self.mac.stop_playback() {
            self.send_cmd(VncCommand::PlayStop).ok();
        }
    }

    /// Switch read-only on or off; either way the count of held-back input
    /// starts over. Switching it on releases the keys still down on the
    /// remote and stops a macro that is playing, also a paused one.
    fn set_read_only(&mut self, read_only: bool) {
        if read_only && !self.read_only {
            // A playing macro is stopped first: its stop flag before any
            // send that could wait for room in the command queue. Until the
            // bridge reports the end of a playback (`play_ending`, also after
            // the macro module stopped it) it drops everything but play
            // controls, so the keys are released then (see
            // `on_playback_event`), not now.
            #[cfg(feature = "macros")]
            {
                self.stop_macro();
                if !self.mac.play_ending {
                    self.release_keys_down();
                }
            }
            #[cfg(not(feature = "macros"))]
            self.release_keys_down();
        }
        self.read_only = read_only;
        self.blocked_input.clear();
        self.read_only_notice_until = 0.0;
    }

    /// The window title while connecting or connected (None otherwise):
    /// the saved host's `nickname`, the address and the remote desktop's
    /// own name, whether the connection is encrypted and read-only. While
    /// the read-only notice shows, it comes first.
    fn window_title(&self, nickname: Option<&str>, now: f64) -> Option<String> {
        let (host, port) = self.title_endpoint();
        let address = format!("{host}:{port}");
        let mut parts: Vec<&str> = Vec::new();
        // A nickname that is just the address again adds nothing.
        if let Some(nickname) =
            nickname.filter(|n| !n.is_empty() && !crate::hosts::same_host(n, &host))
        {
            parts.push(nickname);
        }
        parts.push(&address);
        let desktop = self.vnc_name.trim();
        match self.conn {
            ConnState::Connecting => Some(format!(
                "Connecting to {}{} — OptiVNC",
                parts.join(" · "),
                if self.read_only { " — Read-only" } else { "" }
            )),
            ConnState::Connected => {
                if !desktop.is_empty() && !parts.contains(&desktop) {
                    parts.push(desktop);
                }
                let label = parts.join(" · ");
                let security = if self.encrypted { "Encrypted" } else { "Not encrypted" };
                if self.read_only_notice(now) {
                    return Some(format!("{READ_ONLY_NOTICE} — {label} — {security} — OptiVNC"));
                }
                let read_only = if self.read_only { " — Read-only" } else { "" };
                Some(format!("{label} — {security}{read_only} — OptiVNC"))
            }
            _ => None,
        }
    }

    /// The endpoint the title names: the confirmed one once connected, the
    /// one being connected to while connecting (the form may have been
    /// edited since), else the form's.
    fn title_endpoint(&self) -> (String, String) {
        let target = match self.conn {
            ConnState::Connecting => self.connect_target.as_ref(),
            _ => self.confirmed_target.as_ref(),
        };
        match target {
            Some((host, port)) => (host.clone(), port.to_string()),
            None => (self.host.clone(), self.port_str.clone()),
        }
    }

    /// Next pending bridge event, if any.
    fn try_event(&self) -> Option<BridgeEvent> {
        self.bridge.as_ref().and_then(Bridge::try_event)
    }

    /// Cheap stand-in (no bridge thread) parked in `OptiVncApp::s` while no
    /// session is swapped in.
    fn placeholder() -> Self {
        Self {
            host: String::new(),
            port_str: String::new(),
            password: String::new(),
            show_password: false,
            focus_password: false,
            connect_target: None,
            confirmed_target: None,
            attempt_seq: 0,
            connecting_with_new_credential: false,
            connect_password: String::new(),
            password_typed: false,
            canvas_drawn: false,
            keyboard_live: false,
            tab_sent: false,
            encrypted: false,
            cert_prompt: None,
            current_vnc_path: None,
            vnc_file_host: None,
            selected_connection: None,
            new_nickname: String::new(),
            pending_save_connection: None,
            pending_overwrite: None,
            pending_delete: None,
            conn: ConnState::Disconnected,
            vnc_w: 0,
            vnc_h: 0,
            vnc_name: String::new(),
            bridge: None,
            texture: None,
            last_frame: Vec::new(),
            last_pointer_sent: None,
            press_pos: None,
            drag_at: None,
            wheel: 0.0,
            #[cfg(feature = "macros")]
            mac: macro_ui::MacroState::default(),
            read_only: false,
            blocked_input: Vec::new(),
            read_only_notice_until: 0.0,
            keys_down: Default::default(),
            to_release: Default::default(),
            status: "Disconnected".into(),
        }
    }

    /// Fresh session for `host:port` (spawns its bridge).
    fn fresh(host: String, port_str: String, password: String) -> Self {
        let mut s = Self::placeholder();
        s.host = host;
        s.port_str = port_str;
        s.password = password;
        s.bridge = Some(Bridge::spawn());
        s
    }
}

/// Viewport-id namespace of the embedded VNC sessions' detached windows.
pub const VNC_WINDOW_NS: &str = "vnc";

pub struct OptiVncApp {

    // ── Saved hosts ───────────────────────────────────────────────────────────
    /// The host list shared with the SFTP workspace. Its change flag, consumed
    /// by [`OptiVncApp::take_connections_dirty`], lets an embedding host
    /// re-import on the frame something actually changed, instead of polling.
    hosts: HostList,
    /// The user's rules, for telling which saved host a `.vnc` file
    /// belongs to from its name.
    rules: Rules,
    /// Show "Open SFTP to this host"; only the standalone desktop app, which
    /// has an SFTP workspace to answer it, turns this on.
    sftp_switch: bool,
    /// Endpoint of a connected session whose SFTP button was clicked.
    sftp_request: Option<(String, u16)>,
    /// Whether to use TLS (VeNCrypt) when the server offers it.
    tls_policy: TlsPolicy,

    // ── Connection persistence ────────────────────────────────────────────────
    /// Auto-connect to the last host on startup
    auto_connect: bool,
    /// Text typed into the saved-hosts filter on the start page.
    host_filter: String,
    /// Whether a saved .vnc file carries the password (obfuscated as the
    /// format requires, not encrypted). Remembered between runs.
    vnc_file_password: bool,
    /// The host has rolled the bars up (see [`Self::set_bars_rolled_up`]).
    bars_rolled_up: bool,
    /// True only while the docked session's UI is drawn with its bars
    /// rolled up; detached windows are drawn with it false.
    drawing_rolled_up: bool,
    /// Set for exactly one frame on launch to fire the automatic connect
    connect_on_first_frame: bool,

    // ── OCR engine (loaded lazily on first use) ───────────────────────────────
    #[cfg(feature = "macros")]
    ocr_engine: Option<ocrs::OcrEngine>,
    /// Error message from the last attempt to load the OCR engine
    #[cfg(feature = "macros")]
    ocr_load_error: Option<String>,
    /// Whether the macro module is switched on (see `crate::modules`). Off
    /// by default: the macro toolbar, panel and overlays stay hidden.
    #[cfg(feature = "macros")]
    macros_enabled: bool,

    // ── Session state ─────────────────────────────────────────────────────────
    /// Every open connection (docked tab or detached window).
    sessions: SessionManager<VncSession>,
    /// The session currently "swapped in" while its UI / events run; a
    /// cheap placeholder otherwise. All per-connection code uses `self.s`.
    s: VncSession,
    /// Id of the session currently swapped into `s` (None outside).
    cur_id: Option<SessionId>,
    /// egui time (seconds) of the frame being drawn, for the read-only
    /// notice in the window titles.
    now: f64,
}

/// A refused certificate change awaiting the user's decision.
struct CertPrompt {
    host: String,
    port: u16,
    stored: String,
    presented: String,
}

/// `ab12cd…` → `AB:12:CD:…` for display.
fn format_fingerprint(hex: &str) -> String {
    hex.as_bytes()
        .chunks(2)
        .map(|c| String::from_utf8_lossy(c).to_uppercase())
        .collect::<Vec<_>>()
        .join(":")
}

impl OptiVncApp {
    /// Set the default encryption policy (e.g. from the embedding host).
    pub fn set_tls_policy(&mut self, policy: TlsPolicy) {
        self.tls_policy = policy;
    }

    /// True while the current session runs inside a TLS tunnel.
    pub fn is_encrypted(&self) -> bool {
        self.focused_state().is_some_and(|s| matches!(s.conn, ConnState::Connected) && s.encrypted)
    }

    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial: Option<crate::gui::InitialSettings>,
    ) -> Self {
        Self::with_rules(cc, initial, &Rules::default())
    }

    /// [`Self::new`], with the user's rules available to the one-time
    /// migration of the older VNC and SFTP lists into the host list.
    pub(crate) fn with_rules(
        cc: &eframe::CreationContext<'_>,
        initial: Option<crate::gui::InitialSettings>,
        rules: &Rules,
    ) -> Self {
        crate::keyring_pins::install();
        // Restore connection details saved by the previous session
        let stored_host = cc
            .storage
            .and_then(|s| eframe::get_value::<String>(s, "host"))
            .unwrap_or_else(|| "localhost".into());
        let stored_port = cc
            .storage
            .and_then(|s| eframe::get_value::<String>(s, "port"))
            .unwrap_or_else(|| "5900".into());
        let stored_auto_connect = cc
            .storage
            .and_then(|s| eframe::get_value::<bool>(s, "auto_connect"))
            .unwrap_or(false);

        // Command-line / .vnc file settings override stored ones
        let (host, port_str, cli_password, cli_auto_connect) = match initial {
            Some(ref init) => (
                init.host.clone(),
                init.port.to_string(),
                init.password.clone(),
                init.auto_connect,
            ),
            None => (stored_host, stored_port, None, false),
        };

        // Retrieve the saved password from the OS credential store.
        // We distinguish three states:
        //   • No entry in keyring   → password unknown, do NOT auto-connect (avoids
        //                             failed attempts that could trigger firewalls)
        //   • Entry == "__no_auth__" → server needs no password, auto-connect is safe
        //   • Entry == <actual pw>  → use it, auto-connect is safe
        debug!(
            "startup: restored host='{host}' port='{port_str}' (checking keyring for this exact key)"
        );
        let (keyring_password, keyring_ready) = Self::keyring_lookup(&host, &port_str);
        // A password supplied in memory by the launch source (.vnc file / CLI)
        // is the device's real credential — used to connect now, and persisted
        // to the keyring on a successful connect like any other working one.
        let from_file = initial.as_ref().is_some_and(|init| init.vnc_file.is_some());
        let password = launch_password(cli_password, from_file, keyring_password);

        let hosts = HostList::load(cc.storage, rules);
        let vnc_file = initial.as_ref().and_then(|init| init.vnc_file.clone());

        // Only fire the stored auto-connect when keyring has a usable credential.
        // For CLI / file-association opens the user explicitly asked, so always fire.
        let connect_on_first_frame = cli_auto_connect || (stored_auto_connect && keyring_ready);

        let s = VncSession {
            host,
            port_str,
            password,
            show_password: false,
            focus_password: false,
            connect_target: None,
            confirmed_target: None,
            attempt_seq: 0,
            connecting_with_new_credential: false,
            connect_password: String::new(),
            password_typed: false,
            canvas_drawn: false,
            keyboard_live: false,
            tab_sent: false,
            encrypted: false,
            cert_prompt: None,
            current_vnc_path: None,
            vnc_file_host: None,
            selected_connection: None,
            new_nickname: String::new(),
            pending_save_connection: None,
            pending_overwrite: None,
            pending_delete: None,
            conn: ConnState::Disconnected,
            vnc_w: 0,
            vnc_h: 0,
            vnc_name: String::new(),
            bridge: Some(Bridge::spawn()),
            texture: None,
            last_frame: Vec::new(),
            last_pointer_sent: None,
            press_pos: None,
            drag_at: None,
            wheel: 0.0,
            #[cfg(feature = "macros")]
            mac: macro_ui::MacroState::default(),
            read_only: false,
            blocked_input: Vec::new(),
            read_only_notice_until: 0.0,
            keys_down: Default::default(),
            to_release: Default::default(),
            status: "Disconnected".into(),
        };
        let tls_policy = cc
            .storage
            .and_then(|s| eframe::get_value::<TlsPolicy>(s, "tls_policy"))
            .unwrap_or_default();
        let mut app = Self::assemble(s, hosts, tls_policy, stored_auto_connect, connect_on_first_frame);
        app.rules = rules.clone();
        app.vnc_file_password = cc
            .storage
            .and_then(|s| eframe::get_value::<bool>(s, VNC_FILE_PASSWORD_KEY))
            .unwrap_or(true);
        if let Some(path) = vnc_file {
            app.with_focused(|a| a.note_vnc_file(&path));
        }
        app
    }

    /// The rules changed (a file was imported).
    pub(crate) fn set_rules(&mut self, rules: &Rules) {
        self.rules = rules.clone();
    }

    /// Fill in the form from the `.vnc` file at `path`. The password is the
    /// file's, or the one the keyring holds for that server: never what was
    /// in the form, which belongs to another one.
    fn fill_from_vnc_file(&mut self, path: std::path::PathBuf, file: crate::vnc_file::VncFileConfig) {
        self.s.host = file.host;
        self.s.port_str = file.port.to_string();
        let (stored, _ready) = Self::keyring_lookup(&self.s.host, &self.s.port_str);
        self.s.fill_password(crate::vnc_file::password_to_use(file.password, stored));
        self.s.selected_connection =
            self.hosts.find_vnc(&self.s.host, file.port).map(|host| host.nickname.clone());
        self.s.status = "Loaded .vnc file — click Connect to proceed".into();
        self.note_vnc_file(&path);
        self.s.current_vnc_path = Some(path);
    }

    /// "Open .vnc file…": the user picked `path`.
    fn open_vnc_file(&mut self, path: std::path::PathBuf) {
        match crate::vnc_file::read_vnc_file(&path) {
            Ok(file) => self.fill_from_vnc_file(path, file),
            Err(error) => self.s.status = error,
        }
    }

    /// The form was just filled from the `.vnc` file at `path`. When its
    /// name points at a saved host that does not have the file's address
    /// yet, show that host as selected and remember to add the address
    /// once the connection succeeds.
    fn note_vnc_file(&mut self, path: &std::path::Path) {
        self.s.vnc_file_host = None;
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let Ok(port) = self.s.port_str.trim().parse::<u16>() else {
            return;
        };
        let Some(host) = self.hosts.find_for_vnc_file(name, &self.rules) else {
            return;
        };
        self.s.selected_connection = Some(host.nickname.clone());
        if host.vnc_address(&self.s.host, port).is_none() {
            self.s.status = format!(
                "This file is for \"{}\"; its address is added to that host once connected",
                host.nickname
            );
            self.s.vnc_file_host = Some((host.id, self.s.host.clone(), port));
        }
    }

    /// After a successful connection to `host:port`: record it as another
    /// address of the saved host the opened `.vnc` file belongs to.
    fn adopt_vnc_file_address(&mut self, host: &str, port: u16) {
        let Some((id, file_host, file_port)) = self.s.vnc_file_host.take() else {
            return;
        };
        if file_port != port || !crate::hosts::same_host(&file_host, host) {
            return;
        }
        let nickname = self.hosts.get_id(id).map(|host| host.nickname.clone());
        match (self.hosts.add_address(id, host, port, None), nickname) {
            (Ok(()), Some(nickname)) => {
                self.s.selected_connection = Some(nickname.clone());
                self.s.status
                    .push_str(&format!("  ·  now an address of \"{nickname}\""));
            }
            (Err(error), _) => warn!("address from .vnc file not recorded: {error}"),
            _ => {}
        }
    }

    /// Build the app around its first session.
    fn assemble(
        first: VncSession,
        hosts: HostList,
        tls_policy: TlsPolicy,
        auto_connect: bool,
        connect_on_first_frame: bool,
    ) -> Self {
        let mut sessions = SessionManager::new();
        let label = format!("{}:{}", first.host, first.port_str);
        sessions.open(label.clone(), label, first);
        Self {
            auto_connect,
            host_filter: String::new(),
            vnc_file_password: true,
            bars_rolled_up: false,
            drawing_rolled_up: false,
            connect_on_first_frame,
            hosts,
            rules: Rules::default(),
            sftp_switch: false,
            sftp_request: None,
            tls_policy,
            #[cfg(feature = "macros")]
            ocr_engine: None,
            #[cfg(feature = "macros")]
            ocr_load_error: None,
            #[cfg(feature = "macros")]
            macros_enabled: false,
            sessions,
            s: VncSession::placeholder(),
            cur_id: None,
            now: 0.0,
        }
    }

    /// Look up a saved credential for `host:port`. Classifies the keyring
    /// entry into: no usable credential (`ready == false`, don't auto-connect
    /// so we never send a blank password and trigger firewalls), a server
    /// that needs no password (`"__no_auth__"`), or a real saved password.
    fn keyring_lookup(host: &str, port_str: &str) -> (String, bool) {
        let key = format!("{host}:{port_str}");
        let entry = keyring::Entry::new("optivnc", &key);
        let raw = match &entry {
            Ok(e) => match noted(e.get_password()) {
                Ok(pw) => Some(pw),
                Err(e) => {
                    debug!("keyring: no credential for '{key}' ({e})");
                    None
                }
            },
            Err(e) => {
                warn!("keyring: could not open entry for '{key}': {e}");
                None
            }
        };
        match raw.as_deref() {
            Some("__no_auth__") => {
                debug!("keyring: '{key}' -> no-auth marker");
                (String::new(), true)
            }
            Some(pw) if !pw.is_empty() => {
                debug!(
                    "keyring: '{key}' -> found a stored password ({} chars)",
                    pw.len()
                );
                (pw.to_string(), true)
            }
            _ => (String::new(), false),
        }
    }

    // ── Bridge event pump ─────────────────────────────────────────────────────

    fn drain_events(&mut self, ctx: &egui::Context) {
        // Of a run of back-to-back frames only the newest is shown, so only it
        // is decoded and uploaded: after the window was hidden a while, the
        // queue can hold several full-screen frames. A held frame is applied
        // before any other event, keeping events in order.
        let mut pending_frame: Option<(Vec<u8>, u16, u16)> = None;
        while let Some(evt) = self.s.try_event() {
            if let BridgeEvent::Frame {
                data,
                width,
                height,
            } = evt
            {
                pending_frame = Some((data, width, height));
                continue;
            }
            if let Some((data, width, height)) = pending_frame.take() {
                self.apply_frame(ctx, data, width, height);
            }
            match evt {
                BridgeEvent::CertificateChanged {
                    host,
                    port,
                    stored,
                    presented,
                } => {
                    self.s.conn = ConnState::Error(if stored == STORE_UNAVAILABLE {
                        format!("Confirm the certificate of {host}:{port} to connect")
                    } else {
                        format!("The TLS certificate of {host}:{port} changed — connection refused")
                    });
                    self.s.cert_prompt = Some(CertPrompt {
                        host,
                        port,
                        stored,
                        presented,
                    });
                }
                BridgeEvent::Connected {
                    width,
                    height,
                    name,
                    encrypted,
                    attempt,
                } => {
                    // An earlier attempt that finished after a newer Connect
                    // (or a Disconnect) was sent says nothing about the
                    // current target: ignore it entirely.
                    if !self.s.confirm_attempt(attempt) {
                        continue;
                    }
                    // What follows is about this server and its password.
                    self.s.restore_attempt();
                    self.s.encrypted = encrypted;
                    self.s.cert_prompt = None;
                    // Save the credential that just worked — this is the only
                    // place we write to the keyring so failed attempts can never
                    // corrupt a previously working password. Passwords supplied
                    // in memory by a launch source (.vnc file / CLI) are the
                    // device's real credential and get persisted here too.
                    let keyring_key = format!("{}:{}", self.s.host, self.s.port_str);
                    match keyring::Entry::new("optivnc", &keyring_key) {
                        Ok(entry) => {
                            let stored = if self.s.password.is_empty() {
                                "__no_auth__"
                            } else {
                                &self.s.password
                            };
                            match noted(entry.set_password(stored)) {
                                Ok(()) => {
                                    debug!("keyring: saved credential for '{keyring_key}'")
                                }
                                Err(e) => warn!(
                                    "keyring: failed to save credential for '{keyring_key}': {e}"
                                ),
                            }
                        }
                        Err(e) => {
                            warn!("keyring: could not open entry for '{keyring_key}': {e}")
                        }
                    }
                    // The picture, sent before this event, knows the size better.
                    if self.s.texture.is_none() {
                        self.s.vnc_w = width;
                        self.s.vnc_h = height;
                    }
                    self.s.vnc_name = name.clone();
                    self.s.conn = ConnState::Connected;
                    self.s.status = self.s.connected_status();

                    // Offer to save this connection: either it's brand new, or it's
                    // an existing saved connection we just connected to using a
                    // password the keyring didn't already have (e.g. it was
                    // missing/stale and the user just typed the working one).
                    let port_num: u16 = self.s.port_str.parse().unwrap_or(0);
                    let connected_host = self.s.host.clone();
                    self.adopt_vnc_file_address(&connected_host, port_num);
                    let existing = self.hosts.find_vnc(&self.s.host, port_num);
                    self.s.pending_save_connection = match existing {
                        Some(c) if self.s.connecting_with_new_credential => {
                            Some(SaveConnectionPrompt::UpdatedCredential {
                                nickname: c.nickname.clone(),
                            })
                        }
                        Some(_) => None,
                        None => {
                            self.s.new_nickname.clear();
                            Some(SaveConnectionPrompt::New)
                        }
                    };
                }
                // While connecting, this can only be about the connection the
                // new attempt replaced: a failed attempt reports `Error`.
                BridgeEvent::Disconnected if self.s.conn == ConnState::Connecting => {}
                BridgeEvent::Disconnected => {
                    self.s.confirmed_target = None;
                    self.s.pending_save_connection = None;
                    self.s.texture = None;
                    // An error just before says why; keep it in view.
                    if !matches!(self.s.conn, ConnState::Error(_)) {
                        self.s.conn = ConnState::Disconnected;
                        self.s.status = "Disconnected".into();
                    }
                }
                BridgeEvent::Frame { .. } => unreachable!("frames are handled above"),
                BridgeEvent::Clipboard(text) => {
                    // Mirror the remote's clipboard locally so a remote copy can be
                    // pasted back with Ctrl+V: egui only raises a Paste event (which
                    // we forward as a Ctrl+V chord) when the local clipboard is set.
                    if !text.is_empty() {
                        ctx.copy_text(text);
                    }
                }
                #[cfg(feature = "macros")]
                evt @ (BridgeEvent::PlaybackStep { .. }
                | BridgeEvent::PlaybackDone
                | BridgeEvent::PlaybackStopped
                | BridgeEvent::PlaybackFailed { .. }
                | BridgeEvent::PlaybackPaused { .. }) => self.on_playback_event(evt),
                BridgeEvent::Error(e) => {
                    self.s.conn = ConnState::Error(e.clone());
                    self.s.status = format!("Error: {e}");
                }
            }
        }
        if let Some((data, width, height)) = pending_frame {
            self.apply_frame(ctx, data, width, height);
        }
    }

    /// Show one remote-screen frame.
    fn apply_frame(&mut self, ctx: &egui::Context, data: Vec<u8>, width: u16, height: u16) {
        if width == 0 || height == 0 {
            return;
        }
        let img =
            egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &data);
        // The remote screen can change size at any time.
        let shows_size = self.s.status == self.s.connected_status();
        self.s.vnc_w = width;
        self.s.vnc_h = height;
        if shows_size {
            self.s.status = self.s.connected_status();
        }
        self.s.last_frame = data;
        self.s.texture = Some(ctx.load_texture("vnc-fb", img, TextureOptions::LINEAR));
    }

    // ── Connect / disconnect ──────────────────────────────────────────────────

    fn do_connect(&mut self) {
        let Some(port) = self.s.form_port() else {
            let error = format!("\"{}\" is not a port number", self.s.port_str.trim());
            self.s.status = format!("Error: {error}");
            self.s.conn = ConnState::Error(error);
            return;
        };
        self.s.port_str = port.to_string();
        self.s.host = self.s.host.trim().to_string();
        // A certificate question belongs to the attempt that raised it.
        self.s.cert_prompt = None;

        // Is the password we're about to try different from (or better than)
        // what the keyring already has on file? If so, a successful connect
        // is worth prompting to save — even for an already-saved connection
        // whose stored credential was missing or stale. Not for a host
        // without a password: there is no password to tell the user about
        // (the no-auth marker is still stored once connected).
        let (keyring_password, keyring_ready) = Self::keyring_lookup(&self.s.host, &self.s.port_str);
        self.s.connecting_with_new_credential = !self.s.password.is_empty()
            && (!keyring_ready || keyring_password != self.s.password);

        // NOTE: we do NOT write to the keyring here.  We write only on a
        // *successful* connection (BridgeEvent::Connected) so that failed
        // attempts — including those with an empty password — can never
        // overwrite a previously working credential.
        let attempt = self.s.begin_attempt(port);
        self.s.send_cmd(VncCommand::Connect {
                attempt,
                host: self.s.host.clone(),
                port,
                password: if self.s.password.is_empty() {
                    None
                } else {
                    Some(self.s.password.clone())
                },
                tls: self.tls_policy,
            })
            .ok();
        self.s.conn = ConnState::Connecting;
        self.s.status = format!("Connecting to {}:{}…", self.s.host, port);
    }

    fn do_disconnect(&mut self) {
        // Before the command, which waits in the queue behind the macro.
        #[cfg(feature = "macros")]
        {
            self.s.mac.stop_playback();
            self.s.mac.halt();
        }
        self.s.send_cmd(VncCommand::Disconnect).ok();
        self.s.conn = ConnState::Disconnected;
        self.s.connect_target = None;
        self.s.confirmed_target = None;
        self.s.pending_save_connection = None;
        self.s.attempt_seq += 1; // a late `Connected` must not match
        self.s.texture = None;
        self.s.status = "Disconnected".into();
    }

    // ── Toolbar ───────────────────────────────────────────────────────────────

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let connected = self.s.conn == ConnState::Connected;

            // Connect / Disconnect
            if connected {
                if ui.button("⏏ Disconnect").clicked() {
                    self.do_disconnect();
                }
                if self.s.encrypted {
                    ui.label(
                        RichText::new("🔒 Encrypted (TLS)").color(Color32::from_rgb(90, 200, 120)),
                    )
                    .on_hover_text("This session runs inside a TLS (VeNCrypt) tunnel");
                } else {
                    ui.label(
                        RichText::new("🔓 Not encrypted").color(Color32::from_rgb(230, 170, 60)),
                    )
                    .on_hover_text(
                        "The server did not offer TLS (or TLS failed and policy was Prefer); \
                         traffic is plaintext",
                    );
                }
                if self.sftp_switch
                    && ui
                        .button("Open SFTP to this host")
                        .on_hover_text(
                            "Open this host in the SFTP workspace, using the saved SFTP \
                             port and account (or your rules)",
                        )
                        .clicked()
                {
                    self.sftp_request = self.s.confirmed_target.clone();
                    ui.ctx().request_repaint();
                }
            }
            self.read_only_switch(ui);
            #[cfg(feature = "macros")]
            if self.macros_enabled {
                self.macro_toolbar(ui, connected);
            }
        });
    }

    /// The Read-only checkbox, in the toolbar and on the connection form.
    fn read_only_switch(&mut self, ui: &mut egui::Ui) {
        let mut read_only = self.s.read_only;
        if ui
            .checkbox(&mut read_only, "👁 Read-only")
            .on_hover_text(
                "View only: your mouse and keyboard are not sent to the remote, \
                 so nothing happens there by accident",
            )
            .changed()
        {
            self.s.set_read_only(read_only);
            self.s.status = if read_only {
                "Read-only: your mouse and keyboard are not sent to the remote".into()
            } else {
                "Read-only is off: your mouse and keyboard control the remote again".into()
            };
        }
    }


    // ── Connection form (shown when not connected) ────────────────────────────

    fn connection_form(&mut self, ui: &mut egui::Ui) {
        // Scrolls, so on a short window the cards cannot push the form's
        // controls out of reach.
        egui::ScrollArea::vertical()
            .id_salt("connection_form")
            .auto_shrink([false, false])
            .show(ui, |ui| self.connection_form_contents(ui));
    }

    fn connection_form_contents(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(RichText::new("OptiVNC").size(28.0).strong());
            ui.add_space(20.0);
            self.host_cards(ui);
            ui.add_space(20.0);

            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(20, 16))
                .corner_radius(8)
                .stroke(Stroke::new(1.0, Color32::from_gray(70)))
                .show(ui, |ui| {
                    ui.set_width(280.0);
                    let mut host_resp: Option<egui::Response> = None;
                    let mut port_resp: Option<egui::Response> = None;
                    let mut pw_resp: Option<egui::Response> = None;
                    egui::Grid::new("conn")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Host:");
                            host_resp = Some(ui.text_edit_singleline(&mut self.s.host));
                            ui.end_row();

                            ui.label("Port:");
                            port_resp = Some(ui.text_edit_singleline(&mut self.s.port_str));
                            ui.end_row();

                            ui.label("Encryption:");
                            egui::ComboBox::from_id_salt("tls_policy_combo")
                                .selected_text(match self.tls_policy {
                                    TlsPolicy::Off => "Off",
                                    TlsPolicy::Prefer => "Prefer",
                                    TlsPolicy::Require => "Require",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut self.tls_policy, TlsPolicy::Off, "Off")
                                        .on_hover_text("Plaintext types first; TLS only if nothing else is offered");
                                    ui.selectable_value(
                                        &mut self.tls_policy,
                                        TlsPolicy::Prefer,
                                        "Prefer",
                                    )
                                    .on_hover_text("Use TLS when the server offers it, else connect unencrypted");
                                    ui.selectable_value(
                                        &mut self.tls_policy,
                                        TlsPolicy::Require,
                                        "Require",
                                    )
                                    .on_hover_text("Connect only over TLS; fail otherwise");
                                });
                            ui.end_row();

                            ui.label("Input:");
                            self.read_only_switch(ui);
                            ui.end_row();

                            ui.label("Password:");
                            ui.horizontal(|ui| {
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut self.s.password)
                                        .password(!self.s.show_password),
                                );
                                if std::mem::take(&mut self.s.focus_password) {
                                    response.request_focus();
                                }
                                pw_resp = Some(response);
                                ui.checkbox(&mut self.s.show_password, "Show");
                            });
                            ui.end_row();
                        });
                    crate::credentials::notice(ui);

                    self.keep_password_with_its_host(&host_resp, &port_resp, &pw_resp);

                    // Enter in any field triggers connect
                    let enter = ui.ctx().input(|i| i.key_pressed(egui::Key::Enter));
                    let field_lost_focus = [&host_resp, &port_resp, &pw_resp]
                        .iter()
                        .any(|r| r.as_ref().map_or(false, |r| r.lost_focus()));
                    if enter && field_lost_focus && self.s.conn != ConnState::Connecting {
                        self.do_connect();
                    }

                    ui.add_space(8.0);
                    self.address_controls(ui);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.s.new_nickname)
                                .hint_text("nickname")
                                .desired_width(120.0),
                        );
                        if ui.button("💾 Save as…").clicked()
                            && !self.s.new_nickname.trim().is_empty()
                            && let Some(port) = self.s.form_port()
                        {
                            let nickname = std::mem::take(&mut self.s.new_nickname);
                            self.s.port_str = port.to_string();
                            let host = self.s.host.clone();
                            self.request_save_connection(nickname, host, port);
                        }
                        if let Some(shown) = self
                            .s
                            .selected_connection
                            .as_deref()
                            .and_then(|nickname| self.hosts.get(nickname))
                            .map(crate::hosts::HostProfile::shown)
                            && ui
                                .button("🗑")
                                .on_hover_text("Delete this host from the VNC and SFTP lists")
                                .clicked()
                        {
                            self.s.pending_delete = Some(shown);
                        }
                    });

                    ui.add_space(6.0);
                    ui.checkbox(&mut self.auto_connect, "Auto-connect on launch");

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        // Load a .vnc config file
                        if ui.button("📂 Open .vnc file…").clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("VNC config", &["vnc"])
                                .pick_file()
                            {
                                self.open_vnc_file(path);
                            }
                        }

                        // One-click Windows file-association registration
                        #[cfg(target_os = "windows")]
                        if ui.button("🔗 Register .vnc").clicked() {
                            match crate::vnc_file::register_file_association() {
                                Ok(()) => {
                                    self.s.status =
                                        "Registered: .vnc files now open with OptiVNC".into()
                                }
                                Err(e) => self.s.status = format!("Registration failed: {e}"),
                            }
                        }

                        // Hand this connection to a standalone VNC client
                        // instead of the embedded viewer.
                        #[cfg(target_os = "windows")]
                        if ui
                            .add_enabled(
                                !self.s.host.trim().is_empty() && self.s.form_port().is_some(),
                                egui::Button::new("🖥 Open in external viewer…"),
                            )
                            .on_hover_text(
                                "Write a .vnc file for this host/port (with the saved \
                                 password) and open the Windows \"Open with\" dialog, so \
                                 you can connect with a standalone client such as TightVNC, \
                                 RealVNC or UltraVNC",
                            )
                            .clicked()
                        {
                            let port = self.s.form_port().unwrap_or(5900);
                            self.s.status = match crate::vnc_file::open_with_external_viewer(
                                &self.s.host,
                                port,
                                &self.s.password,
                            ) {
                                Ok(path) => format!(
                                    "Wrote {path} — pick your VNC client in the \"Open with\" dialog"
                                ),
                                Err(e) => format!("External viewer: {e}"),
                            };
                        }
                    });

                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        let connecting = self.s.conn == ConnState::Connecting;
                        let btn = ui.add_enabled(
                            !connecting,
                            egui::Button::new(if connecting {
                                "Connecting…"
                            } else {
                                "   Connect   "
                            }),
                        );
                        if btn.clicked() {
                            self.do_connect();
                        }
                    });
                });

            if let ConnState::Error(msg) = &self.s.conn {
                ui.add_space(12.0);
                ui.label(RichText::new(msg).color(Color32::LIGHT_RED));
                if ui.button("Retry").clicked() {
                    self.do_connect();
                }
            }

            // Pinned-certificate mismatch: let the user decide.
            let mut trust = false;
            let mut cancel = false;
            if let Some(p) = &self.s.cert_prompt {
                let unknown = p.stored == STORE_UNAVAILABLE;
                egui::Window::new(if unknown {
                    "⚠ Is this the right server?"
                } else {
                    "⚠ Server certificate changed"
                })
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ui.ctx(), |ui| {
                        if unknown {
                            ui.label(format!(
                                "OptiVNC cannot use your system's password store, so it cannot \
                                 tell whether {}:{} is the server you connected to before.",
                                p.host, p.port
                            ));
                            ui.label(
                                "Compare this with the certificate on the server itself. If it \
                                 cannot be saved, you will be asked again the next time you \
                                 start OptiVNC.",
                            );
                            ui.add_space(6.0);
                        } else {
                            ui.label(format!(
                                "The TLS certificate presented by {}:{} differs from the one \
                                 saved earlier.",
                                p.host, p.port
                            ));
                            ui.label(
                                "This is expected if the device's certificate was renewed or the \
                                 device was replaced or reset. It can also mean someone is \
                                 intercepting the connection.",
                            );
                            ui.add_space(6.0);
                            ui.label("Saved:");
                            ui.monospace(format_fingerprint(&p.stored));
                        }
                        ui.label("Now presented:");
                        ui.monospace(format_fingerprint(&p.presented));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button(if unknown { "Trust this certificate" } else { "Trust new certificate" }).clicked() {
                                trust = true;
                            }
                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                    });
            }
            if trust {
                if let Some(p) = self.s.cert_prompt.take() {
                    // If it cannot be saved, it holds until OptiVNC closes.
                    crate::vnc::vencrypt::pin_certificate(&p.host, p.port, &p.presented);
                    self.s.restore_attempt();
                    self.do_connect();
                }
            } else if cancel {
                self.s.cert_prompt = None;
            }

            if ui
                .small_button("Forget saved certificate")
                .on_hover_text("Delete the pinned TLS certificate for this host:port")
                .clicked()
            {
                self.s.status = if self
                    .s
                    .form_port()
                    .is_some_and(|port| crate::vnc::vencrypt::forget_pin(self.s.host.trim(), port))
                {
                    "Saved certificate removed — the next TLS connection will be trusted on first use".into()
                } else {
                    "No saved certificate for this host".into()
                };
            }
        });
    }

    // ── VNC canvas ────────────────────────────────────────────────────────────

    fn vnc_canvas(&mut self, ui: &mut egui::Ui) {
        // Clone ctx (cheap Arc bump) so we can use it after ui borrows end
        let ctx = ui.ctx().clone();
        // Clone texture handle (cheap Arc bump) to release the borrow on self
        let texture = match self.s.texture.clone() {
            Some(t) => t,
            None => {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
        };

        let avail = ui.available_size();
        let scale = (avail.x / self.s.vnc_w as f32).min(avail.y / self.s.vnc_h as f32);
        let disp = vec2(self.s.vnc_w as f32 * scale, self.s.vnc_h as f32 * scale);

        // Centre vertically
        ui.add_space(((avail.y - disp.y) * 0.5).max(0.0));

        let resp = ui.add(
            egui::Image::from_texture(&texture)
                .fit_to_exact_size(disp)
                .sense(Sense::click_and_drag()),
        );
        let img = resp.rect;
        self.s.canvas_drawn = true;
        let painter = ui.painter_at(img);

        // Frame the screen so its edges stay visible against a black
        // remote background (otherwise "where does the screen end" is
        // ambiguous against the app's own dark theme).
        painter.rect_stroke(
            img,
            0.0,
            egui::Stroke::new(1.5, Color32::from_gray(110)),
            egui::StrokeKind::Middle,
        );

        #[cfg(feature = "macros")]
        if self.macros_enabled {
            self.paint_macro_overlays(ui, &painter, img);
        }


        // ── Input handling ────────────────────────────────────────────────────
        #[cfg(feature = "macros")]
        if self.macros_enabled {
            self.handle_canvas_input(&resp, img, &ctx);
        } else {
            self.handle_normal_input(&resp, img);
        }
        #[cfg(not(feature = "macros"))]
        self.handle_normal_input(&resp, img);

        // Forward keyboard events to VNC whenever no egui text-field is focused.
        // ctx.wants_keyboard_input() is true only when a TextEdit/similar widget
        // has focus (e.g. the label dialog or the macro-name field), so this
        // naturally avoids stealing those keystrokes.
        // Tab belongs to the remote too: egui uses it to focus a button, on
        // this frame or the next. Not when something here had the keyboard.
        let tab = self.s.keyboard_live
            && ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, .. })
                })
            });
        if std::mem::replace(&mut self.s.tab_sent, tab) || tab {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        self.s.keyboard_live = !ctx.egui_wants_keyboard_input();
        if self.s.keyboard_live {
            self.handle_keyboard(&ctx);
        }

        if self.s.read_only {
            self.read_only_attempts(&ctx, &resp);
            let now = ctx.input(|i| i.time);
            if self.s.read_only_notice(now) {
                read_only_banner(&painter, img);
                ctx.request_repaint_after(Duration::from_secs_f64(
                    (self.s.read_only_notice_until - now).max(0.0),
                ));
            }
        }
    }

    /// Count the clicks and key presses read-only held back this frame: a
    /// few in a row show the notice (see [`VncSession::note_blocked_input`]).
    fn read_only_attempts(&mut self, ctx: &egui::Context, resp: &egui::Response) {
        let clicks = [
            resp.clicked(),
            resp.secondary_clicked(),
            resp.middle_clicked(),
            resp.drag_started(),
        ]
        .into_iter()
        .filter(|&attempt| attempt)
        .count();
        let keys = if ctx.egui_wants_keyboard_input() {
            0
        } else {
            ctx.input(|i| {
                // A printable key brings both a Key and a Text event: count
                // the Key, and Text only where no key came with it (input
                // methods, on-screen keyboards).
                let presses = i
                    .events
                    .iter()
                    .filter(|event| match event {
                        egui::Event::Key { pressed, repeat, .. } => *pressed && !*repeat,
                        egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                        | egui::Event::PasteImage(_) => true,
                        _ => false,
                    })
                    .count();
                // A held key's repeats bring Key (repeat) and Text events,
                // so a frame with any Key event never counts its Text.
                let any_key = i.events.iter().any(|event| matches!(event, egui::Event::Key { .. }));
                let text = i
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Text(text) if !text.is_empty()));
                if !any_key && text { 1 } else { presses }
            })
        };
        let now = ctx.input(|i| i.time);
        for _ in 0..clicks + keys {
            self.s.note_blocked_input(now);
        }
    }

    fn handle_normal_input(&mut self, resp: &egui::Response, img: Rect) {
        // egui ends its own drag on Escape or when any button is let go, so a
        // drag here follows the left button itself.
        let (pressed, any_down, held, released, origin, pointer) = resp.ctx.input(|i| {
            let p = &i.pointer;
            (
                p.any_pressed(),
                p.any_down(),
                p.primary_down(),
                p.primary_released(),
                p.press_origin(),
                p.interact_pos(),
            )
        });
        if pressed {
            self.s.press_pos = origin.filter(|_| resp.is_pointer_button_down_on());
        }
        let press = self.s.press_pos;
        if !any_down {
            self.s.press_pos = None;
        }
        let (vnc_w, vnc_h) = (self.s.vnc_w, self.s.vnc_h);
        if let (Some(press), Some(to)) = (press, pointer)
            && self.s.drag_at.is_none()
            && (held || released)
            && press.distance(to) > 6.0
            // The bridge would drop the press.
            && !self.s.drops_keys()
        {
            // One drag per press, also when read-only ends it early.
            self.s.press_pos = None;
            let (x, y) = screen_to_vnc(press, img, vnc_w, vnc_h);
            let hold = VncCommand::Pointer { x, y, buttons: button::LEFT };
            if self.s.send_cmd(hold).is_ok() {
                self.s.drag_at = Some((x, y));
                self.s.last_pointer_sent = Some((x, y));
                #[cfg(feature = "macros")]
                {
                    self.s.mac.drag_from = (x, y);
                }
            }
        }
        if let Some(mut at) = self.s.drag_at {
            // Past the edge the drag goes on along it.
            if let Some(pointer) = pointer
                && (held || released)
                && !self.s.read_only
            {
                at = screen_to_vnc(pointer, img, vnc_w, vnc_h);
                self.s.drag_at = Some(at);
            }
            if !held || self.s.read_only {
                self.s.end_drag();
                #[cfg(feature = "macros")]
                if self.s.drag_at.is_none() {
                    self.record_drag(at);
                }
            } else {
                if self.s.last_pointer_sent != Some(at) && self.s.send_move(at.0, at.1) {
                    self.s.last_pointer_sent = Some(at);
                }
                self.s.send_wheel(&resp.ctx, at);
            }
            return;
        }

        // The first is only set while a button is involved.
        let Some(pos) = resp.interact_pointer_pos().or_else(|| resp.hover_pos()) else {
            return;
        };
        if !img.contains(pos) {
            return;
        }

        let (vx, vy) = screen_to_vnc(pos, img, vnc_w, vnc_h);

        // A button held longer than egui's click limit is still a click when
        // the mouse stayed where it was.
        let slow_click = |button| {
            resp.drag_stopped_by(button)
                && !resp.clicked_by(button)
                && press.is_some_and(|press| press.distance(pos) <= 6.0)
                && !resp.ctx.input(|i| i.has_touch_screen())
        };
        if resp.clicked() || slow_click(egui::PointerButton::Primary) {
            self.s.send_cmd(VncCommand::Pointer {
                    x: vx,
                    y: vy,
                    buttons: button::LEFT,
                })
                .ok();
            self.s.send_cmd(VncCommand::Pointer {
                    x: vx,
                    y: vy,
                    buttons: 0,
                })
                .ok();
            #[cfg(feature = "macros")]
            self.record_click(vx, vy);
        }
        if resp.secondary_clicked() || slow_click(egui::PointerButton::Secondary) {
            self.s.send_cmd(VncCommand::Pointer {
                    x: vx,
                    y: vy,
                    buttons: button::RIGHT,
                })
                .ok();
            self.s.send_cmd(VncCommand::Pointer {
                    x: vx,
                    y: vy,
                    buttons: 0,
                })
                .ok();
            #[cfg(feature = "macros")]
            self.record_right_click(vx, vy);
            // A long touch is a right click: moving on after it is no drag.
            self.s.press_pos = None;
        }
        #[cfg(feature = "macros")]
        if resp.double_clicked() {
            self.record_double_click(vx, vy);
        }
        // Move (no buttons). egui reports `hovered()` on
        // every repaint (~60/s) even when the pointer hasn't moved, so gate on an actual position
        // change — otherwise a stationary mouse floods the link with
        // identical PointerEvents, and on a slow/high-latency link (e.g. the
        // cloud relay) that backlog delays real clicks/keys behind it.
        if resp.hovered()
            && self.s.last_pointer_sent != Some((vx, vy))
            && self.s.send_move(vx, vy)
        {
            self.s.last_pointer_sent = Some((vx, vy));
        }
        if resp.hovered() {
            self.s.send_wheel(&resp.ctx, (vx, vy));
        }
    }

    /// Saved hosts as a grid of cards above the connection form: click one to
    /// fill in the form, double-click to connect, right-click for its other
    /// addresses and Delete. With many hosts a filter box appears, and the
    /// grid scrolls past a few rows so the form stays in view.
    fn host_cards(&mut self, ui: &mut egui::Ui) {
        // What the user did to a card, acted on once the grid is drawn.
        enum Action {
            Fill(String, HostAddress),
            Connect(String, HostAddress),
            Delete(usize),
        }
        let mut action = None;
        super::host_cards::host_grid(
            ui,
            &self.hosts,
            &mut self.host_filter,
            5,
            super::host_cards::rows_height(3.0),
            "Saved hosts appear here. Connect to a host and save it, \
             or type a nickname below and click Save as…",
            |ui, i| {
                let host = &self.hosts.hosts()[i];
                let nickname = host.nickname.clone();
                let main = host.main_address();
                let others = host.other_addresses.clone();
                // The host whose address (any of them) is in the form now,
                // so editing the form moves the highlight along.
                let port = self.s.port_str.trim();
                let selected = std::iter::once(&main).chain(&others).any(|address| {
                    crate::hosts::same_host(&self.s.host, &address.host)
                        && port == address.vnc_port.to_string()
                });
                let response = super::host_cards::host_card(
                    ui,
                    &nickname,
                    &format!("{}:{}", main.host, main.vnc_port),
                    selected,
                )
                .on_hover_text(format!(
                    "{}:{}\nClick to fill in, double-click to connect, right-click for more",
                    main.host, main.vnc_port
                ));
                if response.double_clicked() {
                    action = Some(Action::Connect(nickname.clone(), main.clone()));
                } else if response.clicked() {
                    action = Some(Action::Fill(nickname.clone(), main.clone()));
                }
                response.context_menu(|ui| {
                    if ui.button("Connect").clicked() {
                        action = Some(Action::Connect(nickname.clone(), main.clone()));
                        ui.close();
                    }
                    if !others.is_empty() {
                        ui.separator();
                        ui.label(RichText::new("Other addresses").small().weak());
                        for address in &others {
                            let label = format!("{}:{}", address.host, address.vnc_port);
                            if ui.button(label).clicked() {
                                action = Some(Action::Fill(nickname.clone(), address.clone()));
                                ui.close();
                            }
                        }
                    }
                    ui.separator();
                    if ui
                        .button("🗑 Delete…")
                        .on_hover_text("Delete this host from the VNC and SFTP lists")
                        .clicked()
                    {
                        action = Some(Action::Delete(i));
                        ui.close();
                    }
                });
            },
        );

        match action {
            Some(Action::Fill(nickname, address)) => self.use_saved_address(nickname, address),
            Some(Action::Connect(nickname, address)) => {
                self.use_saved_address(nickname, address);
                if self.s.conn != ConnState::Connecting {
                    self.do_connect();
                }
            }
            Some(Action::Delete(i)) => {
                self.s.pending_delete = Some(self.hosts.hosts()[i].shown());
            }
            None => {}
        }
    }

    /// Fill in the form from one of a saved host's addresses, with the
    /// password the keyring holds for it.
    fn use_saved_address(&mut self, nickname: String, address: HostAddress) {
        self.s.selected_connection = Some(nickname);
        self.s.host = address.host;
        self.s.port_str = address.vnc_port.to_string();
        let (pw, _ready) = Self::keyring_lookup(&self.s.host, &self.s.port_str);
        self.s.fill_password(pw);
        // A list-backed connection: a .vnc file opened earlier no longer applies.
        self.s.current_vnc_path = None;
    }

    /// Under the host cards: record the address in the form as
    /// another address of the selected host, or forget / promote one.
    fn address_controls(&mut self, ui: &mut egui::Ui) {
        let Some(selected) = self
            .s
            .selected_connection
            .as_deref()
            .and_then(|nickname| self.hosts.get(nickname))
        else {
            return;
        };
        let (id, nickname) = (selected.id, selected.nickname.clone());
        let host = self.s.host.trim().to_string();
        let Ok(port) = self.s.port_str.trim().parse::<u16>() else {
            return;
        };
        if host.is_empty() {
            return;
        }
        let is_main = crate::hosts::same_host(&selected.host, &host) && selected.vnc_port == port;
        let is_other = !is_main && selected.vnc_address(&host, port).is_some();
        if is_main {
            return;
        }
        let mut outcome = None;
        ui.horizontal(|ui| {
            if is_other {
                ui.label(RichText::new(format!("Another address of \"{nickname}\"")).small());
                if ui
                    .small_button("Make main")
                    .on_hover_text("Use this address when the host is picked by name")
                    .clicked()
                {
                    self.hosts.make_main_address(id, &host, port);
                }
                if ui
                    .small_button("Forget")
                    .on_hover_text("Remove this address from the host; the host itself stays")
                    .clicked()
                {
                    self.hosts.remove_address(id, &host, port);
                }
            } else if ui
                .button(format!("＋ Address of \"{nickname}\""))
                .on_hover_text(format!(
                    "Remember {host}:{port} as another address of the same machine as \
                     \"{nickname}\": it shares that host's name and SFTP accounts"
                ))
                .clicked()
            {
                outcome = Some(self.hosts.add_address(id, &host, port, None));
            }
        });
        match outcome {
            Some(Ok(())) => {
                self.s.status = format!("{host}:{port} is now an address of \"{nickname}\"");
            }
            Some(Err(error)) => self.s.status = error,
            None => {}
        }
    }

    // ── Saved-connections list: add / overwrite ──────────────────────────────

    /// Another host or port was typed into the form: a password that was
    /// filled in for the one before goes, and once the field is left the
    /// stored one for the new host comes. A typed password stays.
    fn keep_password_with_its_host(
        &mut self,
        host: &Option<egui::Response>,
        port: &Option<egui::Response>,
        password: &Option<egui::Response>,
    ) {
        let any = |test: fn(&egui::Response) -> bool| [host, port].into_iter().flatten().any(test);
        if password.as_ref().is_some_and(|field| field.changed()) {
            self.s.password_typed = !self.s.password.is_empty();
        }
        if self.s.password_typed {
            return;
        }
        if any(|field| field.changed()) {
            self.s.password.clear();
        }
        if any(|field| field.lost_focus())
            && self.s.password.is_empty()
            && let Some(port) = self.s.form_port()
        {
            let (stored, _ready) = Self::keyring_lookup(self.s.host.trim(), &port.to_string());
            self.s.fill_password(stored);
        }
    }

    /// Save `nickname` -> host:port to the connections list. If `nickname`
    /// is already used by another entry, stage an overwrite-confirmation
    /// prompt instead of silently creating a duplicate.
    fn request_save_connection(&mut self, nickname: String, host: String, port: u16) {
        // Saving a connection is an explicit request to remember it: persist the
        // current password now for this host:port so the saved connection has a
        // usable credential even if the user hasn't connected yet this session.
        if self.s.host == host && self.s.port_str == port.to_string() && !self.s.password.is_empty() {
            if let Ok(entry) = keyring::Entry::new("optivnc", &format!("{host}:{port}")) {
                noted(entry.set_password(&self.s.password)).ok();
            }
        }
        if let Some(existing) = self.hosts.get(&nickname) {
            let replaces = Some((existing.host.clone(), existing.vnc_port));
            self.s.pending_overwrite = Some(PendingOverwrite {
                nickname,
                host,
                port,
                replaces,
            });
        } else {
            // A new nickname: nothing is split off.
            let _ = self.hosts.save_vnc(&nickname, &host, port);
            self.s.selected_connection = Some(nickname);
        }
    }

    fn overwrite_connection_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.s.pending_overwrite else {
            return;
        };
        let nickname = pending.nickname.clone();
        let mut confirmed: Option<bool> = None;

        egui::Window::new("Overwrite connection?")
            .id(egui::Id::unique(("overwrite_connection_dlg", self.cur_id)))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!(
                    "A connection named \"{nickname}\" already exists. Overwrite its VNC \
                     address? Its SFTP accounts are kept; if the host name changes, they \
                     stay with the old host name as a separate entry."
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Overwrite").clicked() {
                        confirmed = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        confirmed = Some(false);
                    }
                });
            });

        match confirmed {
            Some(true) => {
                let pending = self.s.pending_overwrite.take().unwrap();
                if let Some(current) = self.hosts.get(&pending.nickname) {
                    if pending.replaces != Some((current.host.clone(), current.vnc_port)) {
                        self.s.status = format!(
                            "\"{}\" changed in the meantime and was not overwritten",
                            pending.nickname
                        );
                        return;
                    }
                    // Only the VNC endpoint changes. SFTP accounts stay with
                    // their host name, on a separate entry if it changed.
                    if let Some(kept) =
                        self.hosts
                            .save_vnc(&pending.nickname, &pending.host, pending.port)
                    {
                        self.s.status = format!(
                            "Saved. The SFTP accounts for the old host name are now under \"{kept}\"."
                        );
                    }
                    self.s.selected_connection = Some(pending.nickname);
                }
            }
            Some(false) => self.s.pending_overwrite = None,
            None => {}
        }
    }

    /// Delete exactly the host the prompt showed, or nothing (and say so)
    /// if it was replaced, renamed or removed in the meantime.
    fn confirm_delete(&mut self) {
        let Some(shown) = self.s.pending_delete.take() else {
            return;
        };
        let nickname = shown.nickname.clone();
        if self.hosts.remove_exact(&shown).is_some() {
            self.s.status = format!("Deleted \"{nickname}\"");
            if self.s.selected_connection.as_deref() == Some(nickname.as_str()) {
                self.s.selected_connection = None;
            }
        } else {
            self.s.status = format!(
                "\"{nickname}\" changed or was removed in the meantime; nothing was deleted"
            );
        }
    }

    /// Confirm deleting a saved host. It disappears from the VNC and SFTP
    /// lists alike; keyring entries are deliberately kept, since the same
    /// `host:port` (or SFTP login) can still be used without a saved host and
    /// a silent credential loss would be worse than a stale entry.
    fn delete_host_dialog(&mut self, ctx: &egui::Context) {
        let Some(nickname) = self.s.pending_delete.as_ref().map(|shown| shown.nickname.clone()) else {
            return;
        };
        let mut confirmed: Option<bool> = None;
        egui::Window::new("Delete host?")
            .id(egui::Id::unique(("delete_host_dlg", self.cur_id)))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!(
                    "Delete \"{nickname}\" from the saved hosts? It is removed from both the \
                     VNC and the SFTP lists, including its SFTP accounts."
                ));
                ui.label(
                    RichText::new(
                        "Saved passwords stay in the system keyring and trusted host keys \
                         are kept.",
                    )
                    .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        confirmed = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        confirmed = Some(false);
                    }
                });
            });
        match confirmed {
            Some(true) => self.confirm_delete(),
            Some(false) => self.s.pending_delete = None,
            None => {}
        }
    }

    // ── Post-connect "save this connection?" prompt ──────────────────────────

    fn save_connection_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &self.s.pending_save_connection else {
            return;
        };
        // Extract owned data up front — `prompt` must not still be borrowed
        // from `self.s.pending_save_connection` once the closure below calls
        // `&mut self` methods like `request_save_connection`.
        let is_new = matches!(prompt, SaveConnectionPrompt::New);
        let updated_credential_nickname = match prompt {
            SaveConnectionPrompt::New => None,
            SaveConnectionPrompt::UpdatedCredential { nickname } => Some(nickname.clone()),
        };
        let mut dismiss = false;

        let title = if is_new {
            "Save this connection?"
        } else {
            "Password saved"
        };
        egui::Window::new(title)
            .id(egui::Id::unique(("save_connection_dlg", self.cur_id)))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if is_new {
                    ui.label(format!(
                        "{}:{} isn't in your saved connections yet.",
                        self.s.host, self.s.port_str
                    ));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Nickname:");
                        ui.text_edit_singleline(&mut self.s.new_nickname);
                    });
                } else if let Some(nickname) = &updated_credential_nickname {
                    ui.label(format!(
                        "The password for \"{nickname}\" was missing or out of date — the \
                         working one you just entered has been saved."
                    ));
                }
                if !self.s.password.is_empty() {
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.vnc_file_password, "Include password in .vnc file")
                        .on_hover_text(
                            "The .vnc format only obfuscates the password: anyone with the \
                             file can read it. Leave this off to keep it out of the file; \
                             OptiVNC then uses the password saved on this computer, and \
                             other viewers ask for it.",
                        );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if is_new && ui.button("💾 Save to list").clicked() {
                        let port = self.s.port_str.parse().unwrap_or(5900);
                        let nickname = self.s.new_nickname.trim();
                        let nickname = if nickname.is_empty() {
                            self.s.host.clone()
                        } else {
                            nickname.to_string()
                        };
                        let host = self.s.host.clone();
                        self.request_save_connection(nickname, host, port);
                        dismiss = true;
                    }
                    // If this session came from an opened .vnc file, update that
                    // same file directly instead of prompting for a location every
                    // time — otherwise this button silently writes a *different*
                    // file and the one the user actually opened stays stale.
                    let update_label = self.s.current_vnc_path.as_ref().map(|p| {
                        format!(
                            "📄 Update {}",
                            p.file_name()
                                .map(|n| n.to_string_lossy())
                                .unwrap_or_default()
                        )
                    });
                    let label = update_label.as_deref().unwrap_or("📄 Save as .vnc file…");
                    if ui.button(label).clicked() {
                        let path = match &self.s.current_vnc_path {
                            Some(p) => Some(p.clone()),
                            None => rfd::FileDialog::new()
                                .add_filter("VNC config", &["vnc"])
                                .set_file_name(format!("{}.vnc", self.s.host))
                                .save_file(),
                        };
                        if let Some(path) = path {
                            let port = self.s.port_str.parse().unwrap_or(5900);
                            let password = &self.s.password;
                            let include = self.vnc_file_password;
                            let written = if self.s.current_vnc_path.is_some() {
                                let password = include.then_some(password.as_str());
                                crate::vnc_file::update_vnc_file(&path, &self.s.host, port, password)
                            } else {
                                let content = vnc_file_content(&self.s.host, port, password, include);
                                std::fs::write(&path, content).map_err(|e| e.to_string())
                            };
                            match written {
                                Ok(()) => {
                                    self.s.status = format!("Saved {}", path.display());
                                    self.s.current_vnc_path = Some(path);
                                }
                                Err(e) => self.s.status = format!("Could not save .vnc file: {e}"),
                            }
                        }
                        dismiss = true;
                    }
                    if ui.button(if is_new { "Not now" } else { "OK" }).clicked() {
                        dismiss = true;
                    }
                });
            });

        if dismiss {
            self.s.pending_save_connection = None;
        }
    }

    // ── Keyboard forwarding ───────────────────────────────────────────────────

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        // Snapshot the event list so we can iterate without holding an input lock
        let events: Vec<egui::Event> = ctx.input(|i| i.events.clone());

        let mut events = events.into_iter().peekable();
        while let Some(event) = events.next() {
            match event {
                // No release follows for a key held now.
                egui::Event::WindowFocused(false) => self.s.release_keys_when_possible(),

                // ── Printable text ────────────────────────────────────────────
                egui::Event::Text(ref text) if !text.is_empty() => {
                    self.send_text(text);
                }

                // ── Special keys and modifier combos ──────────────────────────
                egui::Event::Key {
                    key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    // Cmd stands for Ctrl, as it does for copy, cut and paste.
                    let ctrl = modifiers.ctrl || modifiers.mac_cmd;
                    let has_mod = ctrl || modifiers.alt;
                    let special = is_special_key(key);

                    // Plain printable key without modifiers → Event::Text handles it
                    if !special && !(pressed && has_mod) {
                        continue;
                    }

                    let Some(sym) = egui_key_to_keysym(key) else {
                        continue;
                    };

                    if pressed {
                        // With Alt the character comes too, right after the
                        // key: it is not typed a second time. It says best
                        // what the key gives (another layout, or Shift).
                        // Option on a Mac is for typing other characters.
                        let mut sym = sym;
                        if modifiers.alt
                            && !special
                            && let Some(egui::Event::Text(text)) = events.peek()
                        {
                            // An accent key before it that does not go with
                            // it comes first in the same text (Windows).
                            let mut accent = text.clone();
                            if let Some(ch) = accent.pop() {
                                let same = ch.eq_ignore_ascii_case(&char::from_u32(sym).unwrap_or(ch));
                                if cfg!(target_os = "macos") && !(same && accent.is_empty()) {
                                    continue;
                                }
                                if !accent.is_empty() {
                                    self.send_text(&accent);
                                }
                                if !same {
                                    sym = keysym::from_char(ch);
                                }
                            }
                            events.next();
                        }
                        // Press modifiers first, then the key
                        let held = [
                            (modifiers.shift, keysym::SHIFT_L),
                            (ctrl, keysym::CTRL_L),
                            (modifiers.alt, keysym::ALT_L),
                        ];
                        let held = held.into_iter().filter(|(down, _)| *down).map(|(_, sym)| sym);
                        for modifier in held.clone() {
                            self.send_key(modifier, true);
                        }
                        self.send_key(sym, true);
                        // A letter is let go at once, as when it is typed: its
                        // release can name another key once Shift is up.
                        if !special {
                            self.send_key(sym, false);
                            for modifier in held.rev() {
                                self.send_key(modifier, false);
                            }
                        }

                        #[cfg(feature = "macros")]
                        self.record_key(egui::Modifiers { ctrl, ..modifiers }, sym);
                    } else {
                        // Release key first, then modifiers: what is down, as
                        // the modifier may have been let go before the key.
                        for sym in [sym, keysym::ALT_L, keysym::CTRL_L, keysym::SHIFT_L] {
                            if self.s.keys_down.borrow().contains(&sym) {
                                self.send_key(sym, false);
                            }
                        }
                    }
                }

                // ── Clipboard chords ──────────────────────────────────────────
                // egui-winit intercepts Ctrl+C/X/V and turns them into these
                // semantic events *instead of* an Event::Key (see egui-winit
                // fn on_keyboard_input), so the only way to forward the chord to
                // the remote is to re-synthesise it here. The remote then does its
                // own copy/paste — the same action as its right-click menu.
                egui::Event::Copy => self.send_ctrl_combo(keysym::from_char('c')),
                egui::Event::Cut => self.send_ctrl_combo(keysym::from_char('x')),
                egui::Event::Paste(_) | egui::Event::PasteImage(_) => self.send_ctrl_combo(keysym::from_char('v')),

                _ => {}
            }
        }
    }

    /// Type `text` on the remote.
    fn send_text(&mut self, text: &str) {
        for ch in text.chars() {
            // Uppercase: hold Shift and send the *uppercase* keysym
            // (for 'A' that's XK_A 0x41). Embedded RFB servers map a
            // keysym straight to a glyph, so sending the lowercase
            // keysym + Shift yields 'a' — the separate Shift keysym is
            // ignored. The X keysym for an ASCII char equals its code
            // point; `from_char` knows the others.
            let sym = keysym::from_char(ch);
            if ch.is_uppercase() {
                self.send_key(keysym::SHIFT_L, true);
                self.send_key(sym, true);
                self.send_key(sym, false);
                self.send_key(keysym::SHIFT_L, false);
            } else {
                self.send_key(sym, true);
                self.send_key(sym, false);
            }
        }
        #[cfg(feature = "macros")]
        self.record_text(text);
    }

    /// Forward a Ctrl+<key> chord to the remote: Ctrl_L down, key down/up, Ctrl_L up.
    #[inline]
    fn send_ctrl_combo(&mut self, sym: u32) {
        self.send_key(keysym::CTRL_L, true);
        self.send_key(sym, true);
        self.send_key(sym, false);
        self.send_key(keysym::CTRL_L, false);
        #[cfg(feature = "macros")]
        self.record_key(egui::Modifiers::CTRL, sym);
    }

    #[inline]
    fn send_key(&self, sym: u32, down: bool) {
        self.s.send_cmd(VncCommand::Key { keysym: sym, down })
            .ok();
    }

}

// ── eframe::App impl ─────────────────────────────────────────────────────────

impl OptiVncApp {
    // ── Session plumbing ──────────────────────────────────────────────────────

    /// Swap the parked state of session `id` with the active slot `self.s`
    /// (symmetric: calling it twice puts everything back).
    fn swap_slot(&mut self, id: SessionId) -> bool {
        match self.sessions.get_mut(id) {
            Some(sess) => {
                std::mem::swap(&mut self.s, &mut sess.state);
                true
            }
            None => false,
        }
    }

    /// Run `f` with session `id` swapped into `self.s`, so every per-connection
    /// method operates on it.
    fn with_session<R>(&mut self, id: SessionId, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        if !self.swap_slot(id) {
            return None;
        }
        let prev = self.cur_id.replace(id);
        let r = f(self);
        self.cur_id = prev;
        self.swap_slot(id);
        Some(r)
    }

    fn with_focused<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let id = self.sessions.focused()?;
        self.with_session(id, f)
    }

    /// State of the focused session (the one the host-facing API acts on).
    fn focused_state(&self) -> Option<&VncSession> {
        let id = self.sessions.focused()?;
        self.sessions.get(id).map(|s| &s.state)
    }

    /// Keep each session's tab label / dedupe key in step with its form.
    /// Only call while no session is swapped in.
    fn sync_session_labels(&mut self) {
        for sess in self.sessions.iter_mut() {
            let st = &sess.state;
            let label = if st.host.is_empty() {
                "New".to_string()
            } else {
                format!("{}:{}", st.host, st.port_str)
            };
            if sess.title != label {
                sess.title = label.clone();
            }
            if sess.key != label {
                sess.key = label;
            }
            let (host, port) = st.title_endpoint();
            let nickname = port
                .parse()
                .ok()
                .and_then(|port| self.hosts.find_vnc(&host, port))
                .map(|host| host.nickname.as_str());
            let window_title = st
                .window_title(nickname, self.now)
                .unwrap_or_else(|| format!("{} — OptiVNC", sess.title));
            if sess.window_title != window_title {
                sess.window_title = window_title;
            }
        }
    }

    /// The main window's title for the docked session in view: what it is
    /// connected to (see [`VncSession::window_title`]), or just "OptiVNC".
    pub fn window_title(&self) -> String {
        self.sessions
            .active_docked()
            .and_then(|id| self.sessions.get(id))
            .filter(|session| {
                matches!(session.state.conn, ConnState::Connecting | ConnState::Connected)
            })
            .map_or_else(|| "OptiVNC".to_string(), |session| session.window_title.clone())
    }

    /// Open (or focus, when `host:port` is already open) a session for
    /// `host:port`. A new session's password comes from the keyring.
    pub fn open_session(&mut self, host: impl Into<String>, port: u16) -> SessionId {
        let host = host.into();
        let port_str = port.to_string();
        let key = format!("{host}:{port_str}");
        let (id, _new) = self.sessions.open_or_focus(&key, key.clone(), || {
            let (password, _ready) = Self::keyring_lookup(&host, &port_str);
            VncSession::fresh(host.clone(), port_str.clone(), password)
        });
        id
    }

    /// Open a blank session (default host form) and focus it.
    fn open_blank_session(&mut self) -> SessionId {
        let s = VncSession::fresh("localhost".into(), "5900".into(), String::new());
        self.sessions.open("New", "New", s)
    }

    /// Close a session (dropping its bridge/tunnel); the last one is kept.
    fn close_session(&mut self, id: SessionId) {
        if self.sessions.len() <= 1 {
            return;
        }
        self.sessions.close(id);
    }

    // ── Host-facing API (acts on the focused session) ─────────────────────────

    /// The host currently shown in the connection form (whether or not a
    /// connection is active). Lets embedding hosts (e.g. CommCenterII) offer
    /// "use this host" shortcuts elsewhere in their own UI.
    pub fn current_host(&self) -> &str {
        self.focused_state().map_or("", |s| s.host.as_str())
    }

    /// The live in-memory saved-connections list — reflects nicknames the
    /// user has saved *this session*, unlike the `eframe::get_value` snapshot
    /// embedding hosts read from storage at startup (storage is only written
    /// back out on save/exit). Lets an embedding host (e.g. CommCenterII)
    /// re-import newly saved connections without waiting for a restart.
    pub fn saved_connections(&self) -> &[SavedConnection] {
        self.hosts.saved_connections()
    }

    /// True the first time this is called after `connections` changed
    /// (saved/overwritten/deleted); false otherwise. Lets an embedding host
    /// re-import only on the frame something actually changed, rather than
    /// re-scanning every frame.
    pub fn take_connections_dirty(&mut self) -> bool {
        self.hosts.take_dirty()
    }

    /// Programmatically set the host/port shown in the focused session's
    /// connection form — e.g. an embedding host jumping here with a
    /// freshly-computed address. Drops any active connection first, and
    /// re-runs the keyring lookup so the password field matches the new
    /// host/port instead of the old one.
    pub fn set_host_port(&mut self, host: impl Into<String>, port: u16) {
        let host = host.into();
        self.with_focused(|a| {
            a.do_disconnect();
            a.s.host = host;
            a.s.port_str = port.to_string();
            a.s.current_vnc_path = None;
            a.s.vnc_file_host = None;
            a.s.selected_connection = None;
            let (password, _ready) = Self::keyring_lookup(&a.s.host, &a.s.port_str);
            a.s.fill_password(password);
            a.s.status.clear();
        });
        self.sync_session_labels();
    }

    /// True while the focused session's VNC connection is established.
    pub fn is_connected(&self) -> bool {
        self.focused_state()
            .is_some_and(|s| matches!(s.conn, ConnState::Connected))
    }

    /// Type `text` into the focused session's remote as keystrokes (no-op
    /// when not connected).
    pub fn type_text(&self, text: &str) {
        self.try_type_text(text);
    }

    /// [`Self::type_text`] reporting whether the command was actually queued
    /// to the bridge (false when not connected or the bridge is gone).
    fn try_type_text(&self, text: &str) -> bool {
        match self.focused_state() {
            Some(s) if matches!(s.conn, ConnState::Connected) => s
                .send_cmd(VncCommand::TypeText {
                    text: text.to_string(),
                })
                .is_ok(),
            _ => false,
        }
    }

    /// The `(host, port)` the focused session is actually connected to, or
    /// `None` when it is not in the connected state. Unlike
    /// [`Self::current_host`] this ignores later edits of the form fields.
    pub fn connected_endpoint(&self) -> Option<(&str, u16)> {
        let s = self.focused_state()?;
        if !matches!(s.conn, ConnState::Connected) {
            return None;
        }
        s.confirmed_target.as_ref().map(|(h, p)| (h.as_str(), *p))
    }

    /// Whether the focused session is connected to exactly `host:port`
    /// (host compared case-insensitively). Use before offering to send
    /// per-device secrets.
    pub fn is_connected_to(&self, host: &str, port: u16) -> bool {
        self.connected_endpoint()
            .is_some_and(|(h, p)| p == port && h.eq_ignore_ascii_case(host))
    }

    /// Like [`Self::type_text`] but only sends when the focused session is
    /// connected to exactly `host:port`. Returns whether it was queued.
    pub fn type_text_to(&self, host: &str, port: u16, text: &str) -> bool {
        if !self.is_connected_to(host, port) {
            return false;
        }
        self.try_type_text(text)
    }

    /// Connect the focused session immediately if its form already has enough
    /// to try: a host and a password (from the keyring, typically just
    /// populated by `set_host_port`), and no connection already in flight.
    /// Lets an embedding host auto-connect (e.g. on tab switch) without ever
    /// forcing a connection attempt with an empty/unknown password.
    pub fn connect_if_ready(&mut self) {
        self.with_focused(|a| {
            if !a.s.host.is_empty()
                && !a.s.password.is_empty()
                && matches!(a.s.conn, ConnState::Disconnected | ConnState::Error(_))
            {
                a.do_connect();
            }
        });
    }

    // ── Desktop shell API (shared host list, VNC ↔ SFTP switching) ───────────

    pub(crate) fn hosts(&self) -> &HostList {
        &self.hosts
    }

    pub(crate) fn hosts_mut(&mut self) -> &mut HostList {
        &mut self.hosts
    }

    /// Do not connect to the last used host on the first frame: the program
    /// was started for something else.
    pub(crate) fn skip_startup_connect(&mut self) {
        self.connect_on_first_frame = false;
    }

    /// Switch the macro module on or off (off unless the user's
    /// `modules.toml` asks for it).
    #[cfg(feature = "macros")]
    pub fn set_macros_enabled(&mut self, enabled: bool) {
        self.macros_enabled = enabled;
        if !enabled {
            // Every session: the tabs, the detached windows and the one
            // swapped in, if any.
            let sessions = self.sessions.iter_mut().map(|session| &mut session.state);
            for session in std::iter::once(&mut self.s).chain(sessions) {
                if let Some(stopped) = session.mac.switch_off() {
                    session.status = stopped;
                }
            }
        }
    }

    /// Offer "Open SFTP to this host" on connected sessions.
    pub(crate) fn enable_sftp_switch(&mut self) {
        self.sftp_switch = true;
    }

    /// The confirmed endpoint of a session whose SFTP button was clicked.
    pub(crate) fn take_sftp_request(&mut self) -> Option<(String, u16)> {
        self.sftp_request.take()
    }

    /// Bring `host:port` up in the VNC workspace without disturbing other
    /// work. A session already on that endpoint is focused: a connected one
    /// by the endpoint it confirmed, a connecting one by the endpoint it is
    /// trying, an idle one by its form. Otherwise the focused form is reused
    /// when idle, or a new session is opened when the focused one is busy.
    /// It connects only when the keyring has a password for `host:port`, or
    /// says that endpoint needs none and no password is typed; else the
    /// password field is focused and any typed draft is left as is.
    pub(crate) fn show_endpoint(&mut self, host: &str, port: u16) {
        let credential = Self::keyring_lookup(host, &port.to_string());
        self.show_endpoint_with(host, port, credential);
    }

    /// [`Self::show_endpoint`] for a target another copy of the program
    /// handed over, with the password of a `.vnc` file if it had one. With
    /// `auto_connect` (a link or file opened on purpose) it connects even
    /// when the keyring knows no password, as the first copy does, unless a
    /// password draft is typed. A session that had to be added for it (the
    /// focused one was in use) gets a window of its own. Returns whether it
    /// did.
    pub(crate) fn show_launched(
        &mut self,
        host: &str,
        port: u16,
        password: Option<String>,
        auto_connect: bool,
        vnc_file: Option<&std::path::Path>,
    ) -> bool {
        let before = self.sessions.ids();
        let (saved, ready) = Self::keyring_lookup(host, &port.to_string());
        let ready = ready || auto_connect || password.is_some();
        let credential = (launch_password(password, vnc_file.is_some(), saved), ready);
        self.show_endpoint_with(host, port, credential);
        if let Some(path) = vnc_file {
            self.with_focused(|a| a.note_vnc_file(path));
        }
        let added = self
            .sessions
            .ids()
            .into_iter()
            .find(|id| !before.contains(id));
        added.is_some_and(|id| self.sessions.detach(id))
    }

    /// [`Self::show_endpoint`] with the keyring's answer for `host:port`
    /// (see [`Self::keyring_lookup`]).
    fn show_endpoint_with(&mut self, host: &str, port: u16, (saved, ready): (String, bool)) {
        let on = |target: &Option<(String, u16)>| {
            target
                .as_ref()
                .is_some_and(|(h, p)| *p == port && crate::hosts::same_host(h, host))
        };
        let find = |want: fn(&VncSession) -> bool, matches: &dyn Fn(&VncSession) -> bool| {
            self.sessions.ids().into_iter().find(|id| {
                self.sessions
                    .get(*id)
                    .is_some_and(|session| want(&session.state) && matches(&session.state))
            })
        };
        let connected = find(
            |s| matches!(s.conn, ConnState::Connected),
            &|s| on(&s.confirmed_target),
        )
        .or_else(|| {
            find(
                |s| matches!(s.conn, ConnState::Connecting),
                &|s| on(&s.connect_target),
            )
        });
        if let Some(id) = connected {
            self.sessions.focus(id);
            return;
        }
        // A session asking about a changed certificate is in use too: the
        // question stays with the endpoint that raised it.
        let asking = self.focused_state().is_some_and(|s| s.cert_prompt.is_some());
        let idle = find(
            |s| !matches!(s.conn, ConnState::Connected | ConnState::Connecting),
            &|s| {
                s.port_str.trim().parse::<u16>().ok() == Some(port)
                    && crate::hosts::same_host(&s.host, host)
            },
        );
        let port_str = port.to_string();
        if let Some(id) = idle {
            self.sessions.focus(id);
            // The form may differ in spacing or case: use the one endpoint
            // the password was looked up for, for the connection too. The
            // typed password stays.
            self.with_focused(|a| {
                a.s.host = host.to_string();
                a.s.port_str = port_str.clone();
            });
        } else if asking
            || self.focused_state().is_some_and(|s| {
                matches!(s.conn, ConnState::Connected | ConnState::Connecting)
            })
        {
            // Always a new session: `open_session` would reuse any session
            // whose form merely shows this endpoint, busy or not.
            let key = format!("{host}:{port_str}");
            self.sessions.open(
                key.clone(),
                key,
                VncSession::fresh(host.to_string(), port_str, String::new()),
            );
        } else {
            self.with_focused(|a| {
                a.do_disconnect();
                // Another endpoint now: the `.vnc` file the form was loaded
                // from is not this one's to update.
                if a.s.port_str.trim() != port_str || !crate::hosts::same_host(&a.s.host, host) {
                    a.s.current_vnc_path = None;
                    a.s.vnc_file_host = None;
                }
                a.s.host = host.to_string();
                a.s.port_str = port_str;
                a.s.fill_password(String::new());
                a.s.status.clear();
            });
        }
        self.sync_session_labels();
        self.with_focused(|a| {
            // Not while its certificate question is open: that is answered
            // first (trusting it connects).
            let idle = matches!(a.s.conn, ConnState::Disconnected | ConnState::Error(_))
                && a.s.cert_prompt.is_none();
            // A saved password is sent; the no-auth marker (ready, but no
            // password) only while nothing is typed, so a draft is never sent.
            let send = idle && ready && (!saved.is_empty() || a.s.password.is_empty());
            if ready && !saved.is_empty() {
                a.s.fill_password(saved);
            }
            if send {
                a.do_connect();
            } else if idle {
                a.s.focus_password = true;
            }
        });
    }

    // ── Session strip ─────────────────────────────────────────────────────────

    /// One tab per docked session, a chip per detached one, plus New /
    /// Detach / Close (mirrors the CommCenterII sFTP strip).
    fn session_strip(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("vnc_sessions").show(ui, |ui| self.session_strip_row(ui));
    }

    /// The session tabs and their buttons, in whatever `ui` the caller gives:
    /// the tab panel, or the rolled-down bars (see [`Self::rolled_bars`]).
    fn session_strip_row(&mut self, ui: &mut egui::Ui) {
        let current = self.sessions.active_docked();
        let docked = self.sessions.docked_ids();
        let detached = self.sessions.detached_ids();
        let can_close = self.sessions.len() > 1;
        let mut focus = None;
        let mut detach = None;
        let mut close = None;
        let mut dock = None;
        let mut new = false;
        {
            ui.horizontal_wrapped(|ui| {
                for id in &docked {
                    let Some(s) = self.sessions.get(*id) else { continue };
                    if ui
                        .selectable_label(Some(*id) == current, &s.title)
                        .on_hover_text(&s.key)
                        .clicked()
                    {
                        focus = Some(*id);
                    }
                }
                if ui.button("➕").on_hover_text("Open another host").clicked() {
                    new = true;
                }
                if let Some(cur) = current {
                    if ui
                        .button("⧉")
                        .on_hover_text("Move this host into its own window")
                        .clicked()
                    {
                        detach = Some(cur);
                    }
                    if can_close
                        && ui
                            .button("✖")
                            .on_hover_text("Close this host session")
                            .clicked()
                    {
                        close = Some(cur);
                    }
                }
                if !detached.is_empty() {
                    ui.separator();
                    ui.weak("In windows:");
                    for id in &detached {
                        let Some(s) = self.sessions.get(*id) else { continue };
                        if ui
                            .small_button(&s.title)
                            .on_hover_text("Bring this window to the front")
                            .clicked()
                        {
                            focus = Some(*id);
                        }
                        if ui
                            .small_button("↩")
                            .on_hover_text("Move back into a tab")
                            .clicked()
                        {
                            dock = Some(*id);
                        }
                    }
                }
            });
        }
        if new {
            self.open_blank_session();
        }
        if let Some(id) = detach {
            self.sessions.detach(id);
            // Detaching the focused tab keeps focus on it (now a window).
            self.sessions.focus(id);
        }
        if let Some(id) = dock {
            self.sessions.dock(id);
        }
        if let Some(id) = close {
            self.close_session(id);
        }
        if let Some(id) = focus {
            self.sessions.focus(id);
        }
    }

    /// The full per-session UI (toolbar, status, sidebar, viewer / form and
    /// dialogs) for the session currently swapped into `self.s`. Used for the
    /// active tab and for every detached window.
    fn session_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();

        // Toolbar. Without macros it only holds the connected-state controls, so
        // it would be an empty strip otherwise.
        // Rolled up, the host draws both in its rolled-down bars instead.
        let bars = !self.drawing_rolled_up;
        if bars && (cfg!(feature = "macros") || self.s.conn == ConnState::Connected) {
            egui::Panel::top("toolbar").min_size(32.0).show(ui, |ui| {
                ui.add_space(4.0);
                self.toolbar(ui);
                ui.add_space(2.0);
            });
        }

        // Status bar
        if bars {
            let status = self.s.status.clone();
            egui::Panel::bottom("status").show(ui, |ui| {
                ui.add_space(2.0);
                ui.label(RichText::new(&status).weak().small());
            });
        }

        // Sidebar / flow panel
        #[cfg(feature = "macros")]
        if self.macros_enabled {
            self.macro_panel(ui);
        }

        // Central panel
        egui::CentralPanel::default().show(ui, |ui| match &self.s.conn {
            ConnState::Connected => self.vnc_canvas(ui),
            _ => self.connection_form(ui),
        });

        #[cfg(feature = "macros")]
        if self.macros_enabled {
            self.macro_dialogs(&ctx);
        }


        self.save_connection_dialog(&ctx);
        self.overwrite_connection_dialog(&ctx);
        self.delete_host_dialog(&ctx);
    }

    pub(super) fn poll_session_events(&mut self, ctx: &egui::Context) {
        // Fire auto-connect exactly once on the first frame after launch
        if self.connect_on_first_frame {
            self.connect_on_first_frame = false;
            self.with_focused(|a| a.do_connect());
        }

        self.now = ctx.input(|i| i.time);
        // A session that did not get the keyboard on the last frame (its tab or
        // workspace is hidden, or a text field has the focus) will not see the
        // release of a key held there.
        for session in self.sessions.iter_mut() {
            let s = &mut session.state;
            let drawn = std::mem::take(&mut s.canvas_drawn);
            if !drawn {
                s.press_pos = None;
                s.end_drag();
            }
            s.keyboard_live &= drawn;
            if !s.keyboard_live {
                s.release_keys_when_possible();
            }
            if !s.drops_keys() {
                s.send_releases();
            }
        }
        // Poll bridge events for ALL sessions, not just the visible one.
        for id in self.sessions.ids() {
            self.with_session(id, |a| a.drain_events(ctx));
        }
        self.sync_session_labels();

        if self.sessions.iter().any(|session| {
            matches!(session.state.conn, ConnState::Connecting | ConnState::Connected)
        }) {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    pub(super) fn show_detached_sessions(&mut self, ctx: &egui::Context) {
        // Detached sessions: one window each. The manager is taken out of
        // `self` meanwhile so the draw closure can borrow the whole app.
        let mut mgr = std::mem::take(&mut self.sessions);
        let outcome = session_windows::show_detached(ctx, VNC_WINDOW_NS, &mut mgr, [1100.0, 760.0], |ui, id, st| {
            std::mem::swap(&mut self.s, st);
            let prev = self.cur_id.replace(id);
            self.session_ui(ui);
            self.cur_id = prev;
            std::mem::swap(&mut self.s, st);
        });
        self.sessions = mgr;
        if let Some(id) = outcome.focused {
            self.sessions.note_focused(id);
        }
        // Closing a window re-docks its session; nothing is lost.
        for id in outcome.close_requested {
            self.sessions.dock(id);
        }

    }

    /// Whether the session in the docked tab is connected: what the host
    /// checks before rolling its bars up.
    pub fn docked_session_connected(&self) -> bool {
        self.sessions
            .active_docked()
            .and_then(|id| self.sessions.get(id))
            .is_some_and(|session| session.state.conn == ConnState::Connected)
    }

    /// Roll the session tabs, toolbar and status line of the docked session
    /// up (or not) from this frame on. While rolled up, [`Self::ui`] leaves
    /// them out so the remote screen gets the room, and the host shows them
    /// on demand with [`Self::rolled_bars`].
    pub fn set_bars_rolled_up(&mut self, rolled_up: bool) {
        self.bars_rolled_up = rolled_up;
    }

    /// The rows [`Self::ui`] leaves out while rolled up, for the host's
    /// rolled-down overlay: the session tabs, then the docked session's
    /// toolbar and status line.
    pub fn rolled_bars(&mut self, ui: &mut egui::Ui) {
        self.session_strip_row(ui);
        if let Some(id) = self.sessions.active_docked() {
            self.with_session(id, |a| {
                ui.separator();
                a.toolbar(ui);
                ui.label(RichText::new(&a.s.status).weak().small());
            });
        }
    }

    /// Keeps the sessions alive on a frame where the host app is not showing
    /// [`Self::ui`] (another of its tabs is in front): polls every session and
    /// draws the detached windows. Call it instead of `ui`, never as well.
    pub fn ui_in_background(&mut self, ctx: &egui::Context) {
        self.poll_session_events(ctx);
        self.show_detached_sessions(ctx);
    }

    /// Renders the VNC workspace inside an existing panel.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.poll_session_events(&ctx);
        if !self.bars_rolled_up {
            self.session_strip(ui);
        }
        self.show_detached_sessions(&ctx);

        // Working in the main window makes its tab the focused session.
        // Embedded windows have the same input, so there it says nothing.
        if !ctx.embed_viewports()
            && session_windows::in_use(&ctx)
            && let Some(id) = self.sessions.active_docked()
        {
            self.sessions.note_focused(id);
        }

        // Docked: the active tab fills the panel.
        match self.sessions.active_docked() {
            Some(id) => {
                // Only the docked session gives up its bars; detached windows
                // (drawn above) keep theirs.
                self.drawing_rolled_up = self.bars_rolled_up;
                self.with_session(id, |a| a.session_ui(ui));
                self.drawing_rolled_up = false;
            }
            None => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.weak("All sessions are in their own windows. Use ↩ to dock one.");
                    });
                });
            }
        }

    }
}

impl eframe::App for OptiVncApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Inherent `OptiVncApp::ui` is the embeddable UI; call it explicitly so
        // it is not confused with this trait method.
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| OptiVncApp::ui(self, ui));
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(st) = self.focused_state() {
            eframe::set_value(storage, "host", &st.host);
            eframe::set_value(storage, "port", &st.port_str);
        }
        eframe::set_value(storage, "auto_connect", &self.auto_connect);
        eframe::set_value(storage, "tls_policy", &self.tls_policy);
        eframe::set_value(storage, VNC_FILE_PASSWORD_KEY, &self.vnc_file_password);
        // The shared host list, plus `saved_connections` derived from it.
        self.hosts.store(storage);
        // Password is stored in the OS credential store, not here
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// The read-only notice, across the top of the remote screen `img`.
fn read_only_banner(painter: &egui::Painter, img: Rect) {
    let galley = painter.layout(
        READ_ONLY_NOTICE.to_string(),
        egui::FontId::proportional(15.0),
        Color32::WHITE,
        (img.width() - 32.0).max(120.0),
    );
    let rect = Rect::from_center_size(
        egui::pos2(img.center().x, img.top() + 16.0 + galley.size().y / 2.0 + 8.0),
        galley.size() + vec2(24.0, 16.0),
    );
    painter.rect_filled(rect, 8.0, Color32::from_rgba_unmultiplied(160, 60, 20, 235));
    painter.galley(rect.min + vec2(12.0, 8.0), galley, Color32::WHITE);
}

/// The password to start with: the `given` one, else the `stored` one. Only
/// a `.vnc` file can hold a password that was cut short.
fn launch_password(given: Option<String>, from_file: bool, stored: String) -> String {
    if from_file {
        crate::vnc_file::password_to_use(given, stored)
    } else {
        given.unwrap_or(stored)
    }
}

/// The .vnc file saved for `host:port`: with the password only when there
/// is one and the user chose to include it.
fn vnc_file_content(host: &str, port: u16, password: &str, include_password: bool) -> String {
    let password = include_password.then_some(password);
    crate::vnc_file::write_vnc_file(host, port, password)
}

/// Returns true for keys that must always be forwarded to VNC (not printable chars).
fn is_special_key(key: egui::Key) -> bool {
    matches!(
        key,
        egui::Key::Enter
            | egui::Key::Escape
            | egui::Key::Tab
            | egui::Key::Backspace
            | egui::Key::Delete
            | egui::Key::Insert
            | egui::Key::Home
            | egui::Key::End
            | egui::Key::PageUp
            | egui::Key::PageDown
            | egui::Key::ArrowLeft
            | egui::Key::ArrowRight
            | egui::Key::ArrowUp
            | egui::Key::ArrowDown
            | egui::Key::F1
            | egui::Key::F2
            | egui::Key::F3
            | egui::Key::F4
            | egui::Key::F5
            | egui::Key::F6
            | egui::Key::F7
            | egui::Key::F8
            | egui::Key::F9
            | egui::Key::F10
            | egui::Key::F11
            | egui::Key::F12
    )
}

/// Map an egui key to an X11 keysym value.
/// Returns None for keys we don't care about (they are handled via Event::Text).
fn egui_key_to_keysym(key: egui::Key) -> Option<u32> {
    use crate::input::keysym as ks;
    Some(match key {
        egui::Key::Enter => ks::RETURN,
        egui::Key::Escape => ks::ESCAPE,
        egui::Key::Tab => ks::TAB,
        egui::Key::Backspace => ks::BACKSPACE,
        egui::Key::Delete => ks::DELETE,
        egui::Key::Insert => ks::INSERT,
        egui::Key::Home => ks::HOME,
        egui::Key::End => ks::END,
        egui::Key::PageUp => ks::PAGE_UP,
        egui::Key::PageDown => ks::PAGE_DOWN,
        egui::Key::ArrowLeft => ks::LEFT,
        egui::Key::ArrowRight => ks::RIGHT,
        egui::Key::ArrowUp => ks::UP,
        egui::Key::ArrowDown => ks::DOWN,
        egui::Key::F1 => ks::F1,
        egui::Key::F2 => ks::F2,
        egui::Key::F3 => ks::F3,
        egui::Key::F4 => ks::F4,
        egui::Key::F5 => ks::F5,
        egui::Key::F6 => ks::F6,
        egui::Key::F7 => ks::F7,
        egui::Key::F8 => ks::F8,
        egui::Key::F9 => ks::F9,
        egui::Key::F10 => ks::F10,
        egui::Key::F11 => ks::F11,
        egui::Key::F12 => ks::F12,
        // Printable ASCII keys used in modifier combos (Ctrl+C, Ctrl+V, etc.)
        egui::Key::A => 0x61,
        egui::Key::B => 0x62,
        egui::Key::C => 0x63,
        egui::Key::D => 0x64,
        egui::Key::E => 0x65,
        egui::Key::F => 0x66,
        egui::Key::G => 0x67,
        egui::Key::H => 0x68,
        egui::Key::I => 0x69,
        egui::Key::J => 0x6A,
        egui::Key::K => 0x6B,
        egui::Key::L => 0x6C,
        egui::Key::M => 0x6D,
        egui::Key::N => 0x6E,
        egui::Key::O => 0x6F,
        egui::Key::P => 0x70,
        egui::Key::Q => 0x71,
        egui::Key::R => 0x72,
        egui::Key::S => 0x73,
        egui::Key::T => 0x74,
        egui::Key::U => 0x75,
        egui::Key::V => 0x76,
        egui::Key::W => 0x77,
        egui::Key::X => 0x78,
        egui::Key::Y => 0x79,
        egui::Key::Z => 0x7A,
        egui::Key::Num0 => 0x30,
        egui::Key::Num1 => 0x31,
        egui::Key::Num2 => 0x32,
        egui::Key::Num3 => 0x33,
        egui::Key::Num4 => 0x34,
        egui::Key::Num5 => 0x35,
        egui::Key::Num6 => 0x36,
        egui::Key::Num7 => 0x37,
        egui::Key::Num8 => 0x38,
        egui::Key::Num9 => 0x39,
        egui::Key::Space => 0x20,
        egui::Key::Comma => 0x2c,
        egui::Key::Period => 0x2e,
        egui::Key::Slash => 0x2f,
        egui::Key::Backslash => 0x5c,
        egui::Key::Pipe => 0x7c,
        egui::Key::Questionmark => 0x3f,
        egui::Key::Exclamationmark => 0x21,
        egui::Key::OpenBracket => 0x5b,
        egui::Key::CloseBracket => 0x5d,
        egui::Key::OpenCurlyBracket => 0x7b,
        egui::Key::CloseCurlyBracket => 0x7d,
        egui::Key::Backtick => 0x60,
        egui::Key::Minus => 0x2d,
        egui::Key::Plus => 0x2b,
        egui::Key::Equals => 0x3d,
        egui::Key::Colon => 0x3a,
        egui::Key::Semicolon => 0x3b,
        egui::Key::Quote => 0x27,
        _ => return None,
    })
}

#[cfg(test)]
mod input_tests;

#[cfg(test)]
mod session_tests {
    use super::*;

    fn app() -> OptiVncApp {
        let mut first = VncSession::placeholder();
        first.host = "a.example".into();
        first.port_str = "5900".into();
        OptiVncApp::assemble(first, HostList::default(), TlsPolicy::default(), false, false)
    }

    fn connected(host: &str, port: u16, desktop: &str, encrypted: bool) -> VncSession {
        let mut s = VncSession::placeholder();
        s.host = host.into();
        s.port_str = port.to_string();
        s.confirmed_target = Some((host.into(), port));
        s.vnc_name = desktop.into();
        s.encrypted = encrypted;
        s.conn = ConnState::Connected;
        s
    }

    #[test]
    fn the_window_title_names_the_host_and_says_whether_it_is_secure() {
        let s = connected("10.0.0.5", 5901, "jo's desktop (tower:1)", true);
        assert_eq!(
            s.window_title(Some("Tower"), 0.0).unwrap(),
            "Tower · 10.0.0.5:5901 · jo's desktop (tower:1) — Encrypted — OptiVNC"
        );
        let s = connected("tower.lan", 5900, "", false);
        assert_eq!(
            s.window_title(Some("tower.lan"), 0.0).unwrap(),
            "tower.lan:5900 — Not encrypted — OptiVNC"
        );

        let mut s = VncSession::placeholder();
        s.host = "tower.lan".into();
        s.port_str = "5900".into();
        assert_eq!(s.window_title(None, 0.0), None);
        s.conn = ConnState::Connecting;
        assert_eq!(s.window_title(Some("Tower"), 0.0).unwrap(), "Connecting to Tower · tower.lan:5900 — OptiVNC");
        // The endpoint being connected to, not the form edited since.
        s.connect_target = Some(("tower.lan".into(), 5900));
        s.host = "other.lan".into();
        s.set_read_only(true);
        assert_eq!(
            s.window_title(None, 0.0).unwrap(),
            "Connecting to tower.lan:5900 — Read-only — OptiVNC"
        );
    }

    #[test]
    fn a_few_clicks_on_a_read_only_session_put_the_notice_in_the_title() {
        let mut s = connected("tower.lan", 5900, "", true);
        s.set_read_only(true);
        assert_eq!(
            s.window_title(None, 0.0).unwrap(),
            "tower.lan:5900 — Encrypted — Read-only — OptiVNC"
        );
        // Two attempts, then a third too late to count with the first.
        s.note_blocked_input(1.0);
        s.note_blocked_input(2.0);
        s.note_blocked_input(1.0 + BLOCKED_INPUT_WINDOW + 0.1);
        assert!(!s.read_only_notice(6.2));
        // A third within the window of the other two shows it, for a while.
        s.note_blocked_input(6.5);
        assert!(s.read_only_notice(7.0));
        let title = s.window_title(None, 7.0).unwrap();
        assert!(title.starts_with(READ_ONLY_NOTICE), "{title}");
        assert!(title.contains("Untick Read-only"));
        assert!(title.ends_with("tower.lan:5900 — Encrypted — OptiVNC"), "{title}");
        // While it shows, every attempt keeps it up, also one that would not
        // have started it.
        s.note_blocked_input(6.5 + READ_ONLY_NOTICE_SECS - 1.0);
        assert!(s.read_only_notice(6.5 + READ_ONLY_NOTICE_SECS + 1.0));
        s.read_only_notice_until = 0.0;
        assert!(!s.read_only_notice(6.5 + READ_ONLY_NOTICE_SECS));
        // Switching read-only off clears it at once.
        s.note_blocked_input(8.0);
        s.set_read_only(false);
        assert!(!s.read_only_notice(8.0));
        assert!(!s.window_title(None, 8.0).unwrap().contains("Read-only"));
    }

    #[test]
    fn a_read_only_session_sends_no_mouse_or_keyboard_input() {
        let mut s = VncSession::fresh("tower.lan".into(), "5900".into(), String::new());
        let pointer = || VncCommand::Pointer { x: 1, y: 1, buttons: 0 };
        assert!(s.send_cmd(pointer()).is_ok());
        s.set_read_only(true);
        assert!(s.send_cmd(pointer()).is_err());
        assert!(s.send_cmd(VncCommand::Key { keysym: 0x61, down: true }).is_err());
        assert!(s.send_cmd(VncCommand::TypeText { text: "x".into() }).is_err());
        // Everything else still goes through.
        assert!(s.send_cmd(VncCommand::FullRefresh).is_ok());
        s.set_read_only(false);
        // A key held down when read-only goes on is released on the remote.
        s.send_cmd(VncCommand::Key { keysym: 0xff54, down: true }).unwrap();
        assert_eq!(*s.keys_down.borrow(), vec![0xff54]);
        s.set_read_only(true);
        assert!(s.keys_down.borrow().is_empty());
        // With a macro playing, it is stopped, and the keys wait for the
        // bridge to report the end of the playback.
        #[cfg(feature = "macros")]
        {
            s.set_read_only(false);
            s.send_cmd(VncCommand::Key { keysym: 0xff54, down: true }).unwrap();
            s.mac.playing = true;
            s.mac.play_ending = true;
            s.set_read_only(true);
            assert!(!s.mac.playing);
            assert!(s.mac.play_stop.load(std::sync::atomic::Ordering::Relaxed));
            assert_eq!(*s.keys_down.borrow(), vec![0xff54]);
            s.release_keys_down();
            assert!(s.keys_down.borrow().is_empty());
        }
        assert!(s.send_cmd(VncCommand::FullRefresh).is_ok());
        assert!(s.send_cmd(VncCommand::Disconnect).is_ok());
    }

    #[cfg(feature = "macros")]
    #[test]
    fn stop_and_disconnect_end_a_playing_macro_at_once() {
        for disconnect in [false, true] {
            let mut app = app();
            let id = app.sessions.focused().unwrap();
            app.with_session(id, |a| {
                a.s.mac.playing = true;
                if disconnect {
                    a.do_disconnect();
                } else {
                    a.s.stop_macro();
                }
                assert!(a.s.mac.play_stop.load(std::sync::atomic::Ordering::Relaxed));
                assert!(!a.s.mac.playing);
            });
        }
    }

    #[cfg(feature = "macros")]
    #[test]
    fn keys_held_while_a_macro_plays_are_released_when_it_ends() {
        let mut app = app();
        app.with_focused(|a| {
            a.s.send_cmd(VncCommand::Key { keysym: 0xff54, down: true }).ok();
            a.s.mac.playing = true;
            a.s.mac.play_ending = true;
            a.s.set_read_only(true);
            assert!(!a.s.mac.playing);
            assert_eq!(*a.s.keys_down.borrow(), vec![0xff54]);
            a.on_playback_event(BridgeEvent::PlaybackStopped);
            assert!(a.s.keys_down.borrow().is_empty());

            // Switching macros off ends the playback here, not yet in the
            // bridge: the keys still wait for its end.
            a.s.set_read_only(false);
            a.s.send_cmd(VncCommand::Key { keysym: 0xff54, down: true }).ok();
            a.s.mac.playing = true;
            a.s.mac.play_ending = true;
            a.s.mac.switch_off();
            a.s.set_read_only(true);
            assert_eq!(*a.s.keys_down.borrow(), vec![0xff54]);
            a.on_playback_event(BridgeEvent::PlaybackStopped);
            assert!(a.s.keys_down.borrow().is_empty());
        });
    }

    #[test]
    fn a_vnc_file_never_gets_the_password_of_the_server_before() {
        let mut app = app();
        app.hosts.save_vnc("A", "a.example", 5900);
        app.with_focused(|a| {
            a.s.password = "password of a".into();
            a.s.selected_connection = Some("A".into());
            for (password, expected) in [(None, ""), (Some("of b"), "of b"), (None, "")] {
                let text = crate::vnc_file::write_vnc_file("b.optivnc.invalid", 5901, password);
                let file = crate::vnc_file::parse_vnc_file(&text).unwrap();
                a.fill_from_vnc_file("b.vnc".into(), file);
                assert_eq!((a.s.host.as_str(), a.s.port_str.as_str()), ("b.optivnc.invalid", "5901"));
                assert_eq!(a.s.password, expected);
                assert_eq!(a.s.selected_connection, None);
            }
        });
    }

    #[test]
    fn a_password_from_another_program_is_used_as_given() {
        let given = || Some("12345678".to_string());
        let stored = || "12345678-old".to_string();
        assert_eq!(launch_password(given(), false, stored()), "12345678");
        assert_eq!(launch_password(given(), true, stored()), "12345678-old");
        assert_eq!(launch_password(None, false, stored()), "12345678-old");
    }

    #[test]
    fn vnc_file_has_the_password_only_when_asked() {
        let with = vnc_file_content("tower.lan", 5901, "secret", true);
        let without = vnc_file_content("tower.lan", 5901, "secret", false);
        assert!(with.contains("Password="));
        assert!(!without.contains("Password"));
        assert!(without.contains("Host=tower.lan") && without.contains("Port=5901"));
        let parsed = crate::vnc_file::parse_vnc_file(&with).unwrap();
        assert_eq!(parsed.password.as_deref(), Some("secret"));
        assert_eq!(crate::vnc_file::parse_vnc_file(&without).unwrap().password, None);
    }

    #[test]
    fn a_vnc_file_named_for_a_saved_host_adds_its_address_once_connected() {
        let mut app = app();
        app.set_rules(
            &Rules::parse(
                "[[rule]]\nname = \"Relay\"\nhosts = [\"relay.example.com\"]\n\
                 vnc_port = \"5####\"\nvnc_file_marker = \"SN\"\n",
            )
            .unwrap(),
        );
        app.hosts.save_vnc("Tower", "relay.example.com", 50306);
        let file = std::path::Path::new("downloads/Tower SN0306.vnc");
        app.with_focused(|a| {
            a.s.host = "10.1.2.3".into();
            a.s.port_str = "5900".into();
            a.note_vnc_file(file);
            assert_eq!(a.s.selected_connection.as_deref(), Some("Tower"));
            // Connected somewhere else than the file said: nothing is added.
            a.adopt_vnc_file_address("10.9.9.9", 5900);
            assert_eq!(a.hosts.hosts()[0].other_addresses.len(), 0);
            assert!(a.s.vnc_file_host.is_none());

            a.note_vnc_file(file);
            a.adopt_vnc_file_address("10.1.2.3", 5900);
            assert_eq!(a.hosts.find_vnc("10.1.2.3", 5900).unwrap().nickname, "Tower");
            assert_eq!(a.hosts.hosts().len(), 1);

            // Already an address of that host: selected, nothing pending.
            a.note_vnc_file(file);
            assert!(a.s.vnc_file_host.is_none());
            // A name that points at no saved host leaves everything alone.
            a.s.selected_connection = None;
            a.note_vnc_file(std::path::Path::new("SN9999.vnc"));
            assert!(a.s.selected_connection.is_none() && a.s.vnc_file_host.is_none());
        });
    }

    #[test]
    fn host_api_acts_on_focused_session() {
        let mut app = app();
        assert_eq!(app.current_host(), "a.example");
        let b = app.open_blank_session();
        assert_eq!(app.sessions.focused(), Some(b));
        assert_eq!(app.current_host(), "localhost");
        // Focusing the first tab again switches the API target.
        let first = app.sessions.docked_ids()[0];
        app.sessions.focus(first);
        assert_eq!(app.current_host(), "a.example");
        assert!(!app.is_connected());
    }

    #[test]
    fn with_session_swaps_and_restores() {
        let mut app = app();
        let b = app.open_blank_session();
        let seen = app.with_session(b, |a| {
            a.s.status = "marker".into();
            (a.s.host.clone(), a.cur_id)
        });
        assert_eq!(seen, Some(("localhost".to_string(), Some(b))));
        // Back to a placeholder slot, and the change landed in session b.
        assert!(app.s.bridge.is_none() && app.s.host.is_empty());
        assert_eq!(app.cur_id, None);
        assert_eq!(app.sessions.get(b).unwrap().state.status, "marker");
    }

    #[test]
    fn open_session_dedupes_and_last_cannot_close() {
        let mut app = app();
        let first = app.sessions.docked_ids()[0];
        // Same host:port focuses the existing session.
        let again = app.open_session("a.example", 5900);
        assert_eq!(again, first);
        assert_eq!(app.sessions.len(), 1);
        app.close_session(first);
        assert_eq!(app.sessions.len(), 1, "last session cannot be closed");
        let b = app.open_blank_session();
        app.close_session(b);
        assert_eq!(app.sessions.len(), 1);
        assert_eq!(app.current_host(), "a.example");
    }

    fn connected_app(
        host: &str,
        port: u16,
    ) -> (OptiVncApp, std::sync::mpsc::Receiver<VncCommand>) {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::sync_channel(8);
        let (_event_tx, event_rx) = std::sync::mpsc::channel();
        let mut first = VncSession::placeholder();
        first.host = host.into();
        first.port_str = port.to_string();
        first.connect_target = Some((host.into(), port));
        first.confirmed_target = Some((host.into(), port));
        first.conn = ConnState::Connected;
        first.bridge = Some(Bridge {
            cmd_tx,
            event_rx,
            queue: Default::default(),
        });
        let app = OptiVncApp::assemble(first, HostList::default(), TlsPolicy::default(), false, false);
        (app, cmd_rx)
    }

    #[test]
    fn type_text_to_checks_actual_endpoint() {
        let (mut app, rx) = connected_app("relay.example", 5901);
        assert!(app.is_connected_to("RELAY.example", 5901));
        // Same relay host, different port: not the same device.
        assert!(!app.is_connected_to("relay.example", 5902));
        assert!(!app.type_text_to("relay.example", 5902, "secret"));
        assert!(!app.type_text_to("other.example", 5901, "secret"));
        assert!(rx.try_recv().is_err(), "nothing may be sent to a mismatch");
        assert!(app.type_text_to("relay.example", 5901, "pw"));
        assert!(matches!(rx.try_recv(), Ok(VncCommand::TypeText { text }) if text == "pw"));
        // Editing the form afterwards does not change the live endpoint.
        let id = app.sessions.focused().unwrap();
        app.sessions.get_mut(id).unwrap().state.port_str = "5902".into();
        assert!(!app.is_connected_to("relay.example", 5902));
        assert!(app.is_connected_to("relay.example", 5901));
        // Not connected: unverifiable.
        app.sessions.get_mut(id).unwrap().state.conn = ConnState::Disconnected;
        assert_eq!(app.connected_endpoint(), None);
        assert!(!app.type_text_to("relay.example", 5901, "pw"));
    }

    #[test]
    fn type_text_to_reports_queue_failure() {
        let (app, rx) = connected_app("relay.example", 5901);
        drop(rx); // the bridge is gone: nothing can be queued
        assert!(!app.type_text_to("relay.example", 5901, "pw"));
    }

    #[test]
    fn only_the_latest_attempt_confirms_the_endpoint() {
        let mut s = VncSession::placeholder();
        s.host = "a.example".into();
        let a = s.begin_attempt(5900);
        s.host = "b.example".into();
        let b = s.begin_attempt(5901);
        assert_ne!(a, b);
        assert_eq!(s.confirmed_target, None);
        // A's late Connected must not confirm B.
        assert!(!s.confirm_attempt(a));
        assert_eq!(s.confirmed_target, None);
        assert!(s.confirm_attempt(b));
        assert_eq!(s.confirmed_target, Some(("b.example".into(), 5901)));
        // A fresh attempt drops the old confirmation until it connects.
        let c = s.begin_attempt(5902);
        assert_eq!(s.confirmed_target, None);
        assert!(!s.confirm_attempt(0));
        assert!(s.confirm_attempt(c));
    }

    #[test]
    fn disconnect_never_lets_an_attempt_id_be_reused() {
        let (mut app, _rx) = connected_app("relay.example", 5901);
        let id = app.sessions.focused().unwrap();
        app.with_session(id, |a| {
            let first = a.s.begin_attempt(5901);
            a.do_disconnect();
            assert!(!a.s.confirm_attempt(first));
            assert_ne!(a.s.begin_attempt(5901), first);
            assert!(!a.s.confirm_attempt(first));
        });
    }

    #[test]
    fn relay_endpoint_launch_is_the_connected_endpoint() {
        // A cloud launch connects to the resolved relay address; paste checks
        // must see exactly that, not the saved profile's LAN address.
        let (app, _rx) = connected_app("cloud.example", 54001);
        assert_eq!(app.connected_endpoint(), Some(("cloud.example", 54001)));
        assert!(app.is_connected_to("cloud.example", 54001));
        assert!(!app.is_connected_to("192.168.1.20", 5900));
    }

    #[test]
    fn show_endpoint_leaves_a_matching_connection_alone() {
        let (mut app, rx) = connected_app("relay.example", 5901);
        let first = app.sessions.focused().unwrap();
        let other = app.open_blank_session();
        app.show_endpoint("RELAY.example", 5901);
        assert_eq!(app.sessions.focused(), Some(first));
        assert_eq!(app.sessions.len(), 2);
        assert!(rx.try_recv().is_err(), "the live session is not touched");
        app.sessions.focus(other);
        assert_eq!(app.connected_endpoint(), None);
    }

    #[test]
    fn show_endpoint_focuses_a_session_already_showing_it() {
        let mut app = app();
        let first = app.sessions.focused().unwrap();
        app.open_blank_session();
        // No password is known, so nothing connects.
        app.show_endpoint("a.example", 5900);
        assert_eq!(app.sessions.focused(), Some(first));
        assert_eq!(app.sessions.len(), 2);
        assert!(!app.is_connected());
    }

    #[test]
    fn show_endpoint_keeps_a_typed_password_without_a_saved_one() {
        let mut app = app();
        let first = app.sessions.focused().unwrap();
        app.sessions.get_mut(first).unwrap().state.password = "typed".into();
        app.open_blank_session();
        // No keyring entry for this endpoint: the draft is not sent.
        app.show_endpoint_with("A.example", 5900, (String::new(), false));
        assert_eq!(app.sessions.focused(), Some(first));
        let state = &app.sessions.get(first).unwrap().state;
        assert!(matches!(state.conn, ConnState::Disconnected));
        assert_eq!(state.password, "typed");
        assert!(state.focus_password);
    }

    /// One idle session showing `host`/`port_str` with a typed `password`,
    /// whose bridge commands the test reads.
    fn idle_app(
        host: &str,
        port_str: &str,
        password: &str,
    ) -> (OptiVncApp, std::sync::mpsc::Receiver<VncCommand>) {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::sync_channel(8);
        let (_event_tx, event_rx) = std::sync::mpsc::channel();
        let mut first = VncSession::placeholder();
        first.host = host.into();
        first.port_str = port_str.into();
        first.password = password.into();
        first.bridge = Some(Bridge {
            cmd_tx,
            event_rx,
            queue: Default::default(),
        });
        let app = OptiVncApp::assemble(first, HostList::default(), TlsPolicy::default(), false, false);
        (app, cmd_rx)
    }

    #[test]
    fn show_endpoint_connects_a_reused_form_to_the_resolved_port() {
        let (mut app, rx) = idle_app("a.example", " 5901 ", "typed");
        app.show_endpoint_with("a.example", 5901, ("pw5901".into(), true));
        match rx.try_recv() {
            Ok(VncCommand::Connect {
                host,
                port,
                password,
                ..
            }) => {
                assert_eq!((host.as_str(), port), ("a.example", 5901));
                assert_eq!(password.as_deref(), Some("pw5901"));
            }
            _ => panic!("expected a Connect to a.example:5901"),
        }
        assert_eq!(app.sessions.len(), 1);
    }

    #[test]
    fn show_endpoint_never_sends_a_draft_for_a_no_auth_marker() {
        let (mut app, rx) = idle_app("a.example", "5900", "typed");
        app.show_endpoint_with("a.example", 5900, (String::new(), true));
        assert!(rx.try_recv().is_err(), "the typed draft must not be sent");
        let state = &app.sessions.get(app.sessions.focused().unwrap()).unwrap().state;
        assert_eq!(state.password, "typed");
        assert!(state.focus_password);
        // With nothing typed, the no-auth endpoint connects without a password.
        let (mut app, rx) = idle_app("a.example", "5900", "");
        app.show_endpoint_with("a.example", 5900, (String::new(), true));
        assert!(matches!(
            rx.try_recv(),
            Ok(VncCommand::Connect { password: None, port: 5900, .. })
        ));
    }

    #[test]
    fn a_certificate_question_stays_with_the_endpoint_that_raised_it() {
        let (mut app, rx) = idle_app("a.example", "5900", "");
        let first = app.sessions.focused().unwrap();
        {
            let state = &mut app.sessions.get_mut(first).unwrap().state;
            state.conn = ConnState::Error("certificate changed".into());
            state.cert_prompt = Some(CertPrompt {
                host: "a.example".into(),
                port: 5900,
                stored: "aa".into(),
                presented: "bb".into(),
            });
        }
        // Another endpoint gets a session of its own.
        app.show_endpoint_with("b.example", 5900, (String::new(), false));
        let second = app.sessions.focused().unwrap();
        assert_ne!(second, first);
        assert_eq!(app.current_host(), "b.example");
        assert!(app.sessions.get(second).unwrap().state.cert_prompt.is_none());
        let asked = &app.sessions.get(first).unwrap().state;
        assert_eq!(asked.host, "a.example");
        assert!(asked.cert_prompt.is_some());
        // The same endpoint shows the question again and does not retry
        // under it, even with a saved password.
        app.show_endpoint_with("a.example", 5900, ("pw".into(), true));
        assert_eq!(app.sessions.focused(), Some(first));
        assert!(app.sessions.get(first).unwrap().state.cert_prompt.is_some());
        assert!(rx.try_recv().is_err());
        // A new attempt drops the question of the one before.
        app.with_session(first, |a| a.do_connect());
        assert!(app.sessions.get(first).unwrap().state.cert_prompt.is_none());
    }

    #[test]
    fn a_reused_form_forgets_the_vnc_file_of_the_endpoint_before() {
        let (mut app, _rx) = idle_app("a.example", "5900", "");
        let id = app.sessions.focused().unwrap();
        let file = std::path::PathBuf::from("A.vnc");
        app.sessions.get_mut(id).unwrap().state.current_vnc_path = Some(file.clone());
        // The same endpoint keeps it.
        app.show_endpoint_with("A.example", 5900, (String::new(), false));
        assert_eq!(app.sessions.get(id).unwrap().state.current_vnc_path, Some(file));
        // Another one does not: "Update A.vnc" would write B into it.
        app.show_endpoint_with("b.example", 5900, (String::new(), false));
        assert_eq!(app.sessions.focused(), Some(id));
        assert_eq!(app.sessions.get(id).unwrap().state.current_vnc_path, None);
    }

    #[test]
    fn delete_prompt_removes_only_the_record_it_showed() {
        let mut app = app();
        app.hosts.save_vnc("A", "a.example", 5900);
        let shown = app.hosts.get("A").unwrap().shown();
        let id = app.sessions.focused().unwrap();
        // Deleted and saved again under the same nickname meanwhile.
        app.hosts.remove("A");
        app.hosts.save_vnc("A", "other.example", 5900);
        app.with_session(id, |a| {
            a.s.pending_delete = Some(shown);
            a.confirm_delete();
            assert!(a.s.status.contains("nothing was deleted"));
            assert!(a.s.pending_delete.is_none());
        });
        assert_eq!(app.hosts.hosts().len(), 1);
        // Overwritten with another endpoint while the prompt was open.
        let stale = app.hosts.get("A").unwrap().shown();
        app.hosts.save_vnc("A", "b.example", 5900);
        app.with_session(id, |a| {
            a.s.pending_delete = Some(stale);
            a.confirm_delete();
            assert!(a.s.status.contains("nothing was deleted"));
        });
        assert_eq!(app.hosts.hosts().len(), 1);
        let current = app.hosts.get("A").unwrap().shown();
        app.with_session(id, |a| {
            a.s.pending_delete = Some(current);
            a.confirm_delete();
        });
        assert!(app.hosts.is_empty());
    }

    #[test]
    fn show_endpoint_matches_busy_sessions_by_their_live_target() {
        let (mut app, rx) = connected_app("a.example", 5900);
        let first = app.sessions.focused().unwrap();
        // Connected to a.example:5900 while its form was edited to b.example.
        {
            let state = &mut app.sessions.get_mut(first).unwrap().state;
            state.host = "b.example".into();
            state.port_str = "5901".into();
        }
        app.sync_session_labels();
        // Trying c.example:5902 while its form shows b.example as well.
        let mut connecting = VncSession::placeholder();
        connecting.host = "b.example".into();
        connecting.port_str = "5901".into();
        connecting.connect_target = Some(("c.example".into(), 5902));
        connecting.conn = ConnState::Connecting;
        let second = app.sessions.open("b.example:5901", "b.example:5901", connecting);

        app.show_endpoint("C.example", 5902);
        assert_eq!(app.sessions.focused(), Some(second));
        app.show_endpoint("a.example", 5900);
        assert_eq!(app.sessions.focused(), Some(first));
        // No session is really on b.example:5901 and the focused one is
        // busy: a new session, not one whose form merely shows it.
        app.show_endpoint("b.example", 5901);
        let third = app.sessions.focused().unwrap();
        assert!(third != first && third != second);
        assert_eq!(app.sessions.len(), 3);
        assert_eq!(app.current_host(), "b.example");
        assert!(rx.try_recv().is_err(), "the live session is not touched");
    }

    #[test]
    fn placeholder_has_no_bridge() {
        let p = VncSession::placeholder();
        assert!(p.send_cmd(VncCommand::Disconnect).is_err());
        assert!(p.try_event().is_none());
    }
}
