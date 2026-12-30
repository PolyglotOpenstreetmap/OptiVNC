mod worker;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc;

use egui::{Color32, Context, Frame, Id, RichText, Ui};
use serde::{Deserialize, Serialize};

use crate::credentials::noted;
use crate::gui::session_windows;
use crate::hosts::{HostList, HostProfile, SftpAccount, rule_accounts, same_host};
use crate::rules::{Port, Rules};
use crate::session_manager::{SessionId, SessionManager};
use crate::ssh::SftpEntry;
use worker::{Event, Job, Output, Worker};

const CLIENT_ID: &str = concat!("SSH-2.0-OptiVNC_", env!("CARGO_PKG_VERSION"));
const WORKSPACE_KEY: &str = crate::hosts::SFTP_WORKSPACE_KEY;
const VIEWPORT_NS: &str = "sftp";

#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    host: String,
    username: String,
    port: u16,
    remote: String,
}

impl Profile {
    fn endpoint(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    fn label(&self) -> String {
        format!("{}@{}", self.username, self.endpoint())
    }

    #[cfg(not(test))]
    fn credential_entry(&self) -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new("optivnc_sftp", &self.label())
    }

    /// In tests an entry of its own that holds nothing, so no test can
    /// read, write or remove a password in the real keyring.
    #[cfg(test)]
    fn credential_entry(&self) -> Result<keyring::Entry, keyring::Error> {
        let credential = keyring::mock::MockCredential::default();
        Ok(keyring::Entry::new_with_credential(Box::new(credential)))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Preferences {
    /// Profiles of earlier versions. The shared host list took them over
    /// (see `crate::hosts`); they are kept unchanged so a downgrade still
    /// finds them, and never read otherwise.
    #[serde(default)]
    profiles: Vec<Profile>,
    host_keys: BTreeMap<String, String>,
}

/// What a tab works with besides itself: the workspace's host-key pins and
/// the host list and rules shared with the VNC workspace.
struct Env<'a> {
    prefs: &'a mut Preferences,
    hosts: &'a mut HostList,
    rules: &'a Rules,
}

/// An SFTP endpoint and login, as the VNC ↔ SFTP switch passes it around.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: String,
    /// Id of the saved host the tab is associated with; the caller checks
    /// it still fits the endpoint before using it.
    pub(super) host_id: Option<u64>,
}

/// Where the VNC → SFTP switch wants a tab.
pub(super) struct Target {
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) account: Option<SftpAccount>,
    /// Id of the saved host it came from, if any.
    pub(super) host_id: Option<u64>,
    /// The VNC port the switch came from: the rules are asked for accounts
    /// by it, to offer in the account list while the form stays on this
    /// endpoint.
    pub(super) source: Option<Port>,
    /// A folder the link named: opened even in a tab that is reused.
    pub(super) folder: Option<String>,
}

pub(super) struct Workspace {
    preferences: Preferences,
    sessions: SessionManager<Tab>,
}

impl Workspace {
    pub(super) fn new(storage: Option<&dyn eframe::Storage>) -> Self {
        let preferences = storage
            .and_then(|storage| eframe::get_value(storage, WORKSPACE_KEY))
            .unwrap_or_default();
        let mut workspace = Self {
            preferences,
            sessions: SessionManager::new(),
        };
        workspace.new_session();
        workspace
    }

    pub(super) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, WORKSPACE_KEY, &self.preferences);
    }

    fn new_session(&mut self) {
        self.sessions.open("", "New connection", Tab::new());
    }

    pub(super) fn poll(&mut self, ctx: &Context) {
        for session in self.sessions.iter_mut() {
            session.state.poll(ctx);
            session.title = session.state.title();
        }
    }

    /// The endpoint of the focused tab, while it is connected.
    pub(super) fn connected_endpoint(&self) -> Option<Endpoint> {
        let id = self.sessions.focused()?;
        self.sessions.get(id)?.state.connected_endpoint()
    }

    /// The endpoint of a tab whose "Open VNC to this host" was clicked.
    pub(super) fn take_vnc_request(&mut self) -> Option<Endpoint> {
        self.sessions.iter_mut().find_map(|session| {
            std::mem::take(&mut session.state.vnc_request)
                .then(|| session.state.connected_endpoint())
                .flatten()
        })
    }

    /// Focus a tab for `target`: one already connected to (or set up for)
    /// that endpoint and account is reused, else the focused blank tab or a
    /// new one is filled in. Connects at once only when a password is saved
    /// for the account; the host-key check runs as for any connection.
    pub(super) fn open(&mut self, ctx: &Context, target: Target) {
        let username = target.account.as_ref().map(|a| a.username.as_str());
        let existing = self
            .sessions
            .ids()
            .into_iter()
            .filter(|id| {
                self.sessions
                    .get(*id)
                    .is_some_and(|s| s.state.targets(&target.host, target.port, username))
            })
            .max_by_key(|id| self.sessions.get(*id).is_some_and(|s| s.state.connected));
        let id = match existing {
            Some(id) => {
                if let Some(session) = self.sessions.get_mut(id) {
                    session.state.associate(&target);
                    if let Some(folder) = &target.folder {
                        session.state.open_folder(folder);
                    }
                }
                id
            }
            None => {
                let blank = self
                    .sessions
                    .focused()
                    .filter(|id| self.sessions.get(*id).is_some_and(|s| s.state.is_blank()));
                let id = blank.unwrap_or_else(|| {
                    self.sessions.open("", "New connection", Tab::new())
                });
                if let Some(session) = self.sessions.get_mut(id) {
                    session.state.prefill(ctx, &target);
                    session.title = session.state.title();
                }
                id
            }
        };
        self.sessions.focus(id);
        if let Some(session) = self.sessions.get_mut(id) {
            session.state.connect_or_ask(ctx, &self.preferences);
        }
    }

    /// [`Self::open`] for a target another copy of the program handed over:
    /// a tab that had to be added for it (the focused one was in use) gets a
    /// window of its own. Returns whether it did.
    pub(super) fn open_launched(&mut self, ctx: &Context, target: Target) -> bool {
        let before = self.sessions.ids();
        self.open(ctx, target);
        let added = self
            .sessions
            .ids()
            .into_iter()
            .find(|id| !before.contains(id));
        added.is_some_and(|id| self.sessions.detach(id))
    }

    pub(super) fn show_detached(&mut self, ctx: &Context, hosts: &mut HostList, rules: &Rules) {
        let mut env = Env {
            prefs: &mut self.preferences,
            hosts,
            rules,
        };
        let outcome = session_windows::show_detached(
            ctx,
            VIEWPORT_NS,
            &mut self.sessions,
            [1150.0, 720.0],
            |ui, id, tab| ui.push_id(id, |ui| tab.ui(ui, id, &mut env)).inner,
        );
        for id in outcome.close_requested {
            self.sessions.dock(id);
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, hosts: &mut HostList, rules: &Rules) {
        let current = self.sessions.active_docked();
        let mut focus = None;
        let mut dock = None;
        let mut detach = false;
        let mut close = false;
        let mut new = false;
        ui.horizontal_wrapped(|ui| {
            for id in self.sessions.docked_ids() {
                if let Some(session) = self.sessions.get(id) {
                    let tab = ui.selectable_label(Some(id) == current, &session.title);
                    if tab.clicked() {
                        focus = Some(id);
                    }
                }
            }
            new = ui.button("+ New connection").clicked();
            if current.is_some() {
                detach = ui.button("Detach").clicked();
                close = ui.button("Close tab").clicked();
            }
            for id in self.sessions.detached_ids() {
                if let Some(session) = self.sessions.get(id) {
                    if ui.button(format!("Show {}", session.title)).clicked() {
                        focus = Some(id);
                    }
                    if ui.small_button("Dock").clicked() {
                        dock = Some(id);
                    }
                }
            }
        });
        if let Some(id) = focus {
            self.sessions.focus(id);
        }
        if let Some(id) = dock {
            self.sessions.dock(id);
        }
        if let Some(id) = current {
            if detach {
                self.sessions.detach(id);
                self.sessions.focus(id);
            } else if close {
                self.sessions.close(id);
            }
        }
        if new || self.sessions.is_empty() {
            self.new_session();
        }

        ui.add_space(8.0);
        if let Some(id) = self.sessions.active_docked() {
            if let Some(session) = self.sessions.get_mut(id) {
                let mut env = Env {
                    prefs: &mut self.preferences,
                    hosts,
                    rules,
                };
                ui.push_id(id, |ui| session.state.ui(ui, id, &mut env));
            }
        } else {
            ui.label("Your connections are in separate windows.");
        }
    }
}

struct LocalEntry {
    path: PathBuf,
    name: String,
    directory: bool,
    size: u64,
}

struct LocalPane {
    path: PathBuf,
    input: String,
    rows: Vec<LocalEntry>,
    waiting: Option<mpsc::Receiver<Result<(PathBuf, Vec<LocalEntry>), String>>>,
    /// The path `waiting` lists, as requested.
    pending: Option<PathBuf>,
    /// Whether `path` itself was listed, or that was tried.
    listed: bool,
    selection: Selection,
}

impl LocalPane {
    fn new() -> Self {
        let path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            input: path.to_string_lossy().into_owned(),
            path,
            rows: Vec::new(),
            waiting: None,
            pending: None,
            listed: false,
            selection: Selection::default(),
        }
    }

    fn open(&mut self, ctx: &Context, path: PathBuf) {
        self.pending = Some(path.clone());
        let (sender, receiver) = mpsc::channel();
        let worker_ctx = ctx.clone();
        let worker = std::thread::Builder::new()
            .name("optivnc-local-list".into())
            .spawn(move || {
                let _ = sender.send(list_local(path));
                worker_ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
        self.waiting = Some(receiver);
        if worker.is_err() {
            // The dropped sender shows a local read error on the next poll.
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

fn list_local(path: PathBuf) -> Result<(PathBuf, Vec<LocalEntry>), String> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
    let entries = std::fs::read_dir(&path)
        .map_err(|error| format!("Cannot list {}: {error}", path.display()))?;
    let mut rows = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("Could not read local folder entry: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Follows links, so that a link to a folder can be opened.
        let metadata = std::fs::metadata(entry.path()).ok();
        rows.push(LocalEntry {
            path: entry.path(),
            name,
            directory: metadata.as_ref().is_some_and(|metadata| metadata.is_dir()),
            size: metadata.map_or(0, |metadata| metadata.len()),
        });
    }
    rows.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok((path, rows))
}

#[derive(Default)]
struct Selection {
    indices: BTreeSet<usize>,
    anchor: Option<usize>,
}

impl Selection {
    fn click(&mut self, index: usize, modifiers: egui::Modifiers) {
        if let (true, Some(anchor)) = (modifiers.shift, self.anchor) {
            if !modifiers.command {
                self.indices.clear();
            }
            self.indices.extend(anchor.min(index)..=anchor.max(index));
        } else {
            if !modifiers.command {
                self.indices.clear();
            }
            if !self.indices.remove(&index) {
                self.indices.insert(index);
            }
            self.anchor = Some(index);
        }
    }
}

struct Activity {
    label: &'static str,
    progress: Option<(usize, usize)>,
}

struct Confirmation {
    heading: &'static str,
    message: String,
    button: &'static str,
    job: Job,
}

/// A connection field to give keyboard focus on the next frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusField {
    Username,
    Password,
}

struct Tab {
    host: String,
    username: String,
    port: String,
    password: String,
    remember: bool,
    /// The user set "Remember password" for this login themself, so a
    /// saved password that is loaded does not tick it again.
    remember_chosen: bool,
    /// A folder asked for while another operation ran; opened after it.
    pending_folder: Option<String>,
    profile: Option<Profile>,
    /// Id of the saved host the form is associated with (picked, saved to,
    /// or passed by the VNC switch).
    selected_host: Option<u64>,
    /// The SFTP endpoint a VNC switch filled in and the port the rules are
    /// asked by for its accounts. They are looked up when shown, so they
    /// follow the rules in use.
    suggestions: Option<(String, u16, Port)>,
    /// The account's remote folder, opened after connecting.
    start_remote: String,
    /// The account's local folder, shown in the local pane.
    start_local: String,
    focus: Option<FocusField>,
    /// "Open VNC to this host" was clicked; the workspace collects it.
    vnc_request: bool,
    /// Id and nickname of the saved host a delete prompt shows.
    pending_delete: Option<crate::hosts::ShownHost>,
    /// What the host cards in the remote pane are filtered by.
    host_filter: String,
    trust_request: Option<String>,
    /// Saved and presented fingerprints of a server whose key changed.
    key_change: Option<(String, String)>,
    worker: Option<Worker>,
    /// The events of a worker that finishes an upload after Disconnect.
    finishing: Option<mpsc::Receiver<Event>>,
    connected: bool,
    activity: Option<Activity>,
    notice: String,
    error: bool,
    confirmation: Option<Confirmation>,
    directory_name: Option<String>,
    local: LocalPane,
    local_initial: bool,
    remote_path: String,
    remote_input: String,
    remote_rows: Vec<SftpEntry>,
    /// Listed items left out of `remote_rows` for their names.
    remote_hidden: usize,
    remote_ready: bool,
    remote_selection: Selection,
}

impl Tab {
    fn new() -> Self {
        Self {
            host: String::new(),
            username: String::new(),
            port: "22".into(),
            password: String::new(),
            remember: false,
            remember_chosen: false,
            pending_folder: None,
            profile: None,
            selected_host: None,
            suggestions: None,
            start_remote: String::new(),
            start_local: String::new(),
            focus: None,
            vnc_request: false,
            pending_delete: None,
            host_filter: String::new(),
            trust_request: None,
            key_change: None,
            worker: None,
            finishing: None,
            connected: false,
            activity: None,
            notice: String::new(),
            error: false,
            confirmation: None,
            directory_name: None,
            local: LocalPane::new(),
            local_initial: true,
            remote_path: "/".into(),
            remote_input: "/".into(),
            remote_rows: Vec::new(),
            remote_hidden: 0,
            remote_ready: false,
            remote_selection: Selection::default(),
        }
    }

    fn title(&self) -> String {
        if self.host.trim().is_empty() {
            "New connection".into()
        } else if self.username.trim().is_empty() {
            self.host.trim().into()
        } else {
            format!(
                "{}@{}:{}",
                self.username.trim(),
                self.host.trim(),
                self.port
            )
        }
    }

    /// A tab nobody has started to fill in.
    fn is_blank(&self) -> bool {
        self.host.trim().is_empty() && self.worker.is_none() && !self.connected
    }

    fn connected_endpoint(&self) -> Option<Endpoint> {
        let profile = self.profile.as_ref().filter(|_| self.connected)?;
        Some(Endpoint {
            host: profile.host.clone(),
            port: profile.port,
            username: profile.username.clone(),
            host_id: self.selected_host,
        })
    }

    /// Take over the switch's host association and rule suggestions.
    fn associate(&mut self, target: &Target) {
        if target.host_id.is_some() {
            self.selected_host = target.host_id;
        }
        self.suggestions = target
            .source
            .map(|source| (target.host.clone(), target.port, source));
    }

    /// Show the remote folder a link named: now when connected, else once
    /// the connection is there.
    fn open_folder(&mut self, path: &str) {
        self.start_remote = path.to_string();
        self.remote_input = remote_start(path);
        if let Some(profile) = &mut self.profile {
            profile.remote = folder(path).into();
        }
        if self.connected {
            if self.activity.is_some() {
                // Busy: asking now would be dropped, and the operation's
                // own listing would put the old folder back.
                self.pending_folder = Some(self.remote_input.clone());
            } else {
                self.list_remote(self.remote_input.clone());
            }
        }
    }

    /// Forget the "Remember password" choice: the form is on another login.
    fn reset_remember(&mut self) {
        self.remember = false;
        self.remember_chosen = false;
    }

    /// Use the password the keyring has for this login. It stays saved
    /// unless the user cleared "Remember password" themself.
    fn use_saved_password(&mut self, password: String) {
        self.password = password;
        if !self.remember_chosen {
            self.remember = true;
        }
    }

    /// The selected saved host, only while the form is on its SFTP
    /// endpoint.
    fn selected_record<'a>(&self, hosts: &'a HostList, rules: &Rules) -> Option<&'a HostProfile> {
        let port = self.port.trim().parse::<u16>().ok()?;
        self.selected_host
            .and_then(|id| hosts.get_id(id))
            .filter(|host| host.sftp_address(&self.host, port, rules).is_some())
    }

    /// Whether this tab is connected to, or set up for, `host:port` (and
    /// `username`, when given).
    fn targets(&self, host: &str, port: u16, username: Option<&str>) -> bool {
        let live = self
            .profile
            .as_ref()
            .filter(|_| self.connected || self.worker.is_some());
        let (tab_host, tab_port, tab_user) = match live {
            Some(profile) => (profile.host.as_str(), Some(profile.port), profile.username.as_str()),
            None => (
                self.host.trim(),
                self.port.trim().parse().ok(),
                self.username.trim(),
            ),
        };
        same_host(tab_host, host)
            && tab_port == Some(port)
            && username.is_none_or(|username| username == tab_user)
    }

    fn prefill(&mut self, ctx: &Context, target: &Target) {
        self.host = target.host.clone();
        self.port = target.port.to_string();
        self.selected_host = target.host_id;
        self.associate(target);
        self.password.clear();
        self.reset_remember();
        match &target.account {
            Some(account) => self.apply_account(ctx, account),
            None => {
                self.username.clear();
                self.start_remote.clear();
                self.start_local.clear();
                self.remote_input = "/".into();
            }
        }
    }

    /// Take over an account's username and folders.
    fn apply_account(&mut self, ctx: &Context, account: &SftpAccount) {
        if self.username != account.username {
            self.password.clear();
            self.reset_remember();
        }
        self.username = account.username.clone();
        self.start_remote = account.remote_dir.clone();
        self.start_local = account.local_dir.clone();
        self.remote_input = remote_start(&account.remote_dir);
        self.open_start_local(ctx);
    }

    /// Show the account's local folder, unless the pane shows it and no
    /// listing of another folder is pending (that would replace it).
    fn open_start_local(&mut self, ctx: &Context) {
        let local = folder(&self.start_local);
        if local.is_empty() {
            return;
        }
        let path = PathBuf::from(local);
        let shown = match &self.local.pending {
            Some(pending) => *pending == path,
            None => path == self.local.path,
        };
        if !shown {
            // Replaces the initial listing of the working directory.
            self.local_initial = false;
            self.local.open(ctx, path);
        }
    }

    /// Connect when the keyring has a password for this login; otherwise
    /// put the cursor where the user has to type next.
    fn connect_or_ask(&mut self, ctx: &Context, prefs: &Preferences) {
        if self.connected || self.worker.is_some() || self.trust_request.is_some() {
            return;
        }
        if self.username.trim().is_empty() {
            self.focus = Some(FocusField::Username);
            return;
        }
        let saved = self
            .draft()
            .ok()
            .and_then(|profile| profile.credential_entry().ok())
            .and_then(|entry| noted(entry.get_password()).ok());
        self.connect_with_saved(ctx, prefs, saved);
    }

    /// Connect with the password just read from the keyring, through the
    /// usual host-key check; it replaces anything typed into the field.
    fn connect_with_saved(&mut self, ctx: &Context, prefs: &Preferences, saved: Option<String>) {
        match saved {
            Some(password) => {
                self.use_saved_password(password);
                self.connect(ctx, prefs);
            }
            None => {
                self.focus = Some(FocusField::Password);
                if crate::credentials::unavailable() {
                    self.set_notice(crate::credentials::NOTICE, true);
                } else {
                    self.set_notice("Enter the password to connect.", false);
                }
            }
        }
    }

    fn draft(&self) -> Result<Profile, String> {
        let host = self.host.trim();
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        if host.is_empty()
            || host
                .chars()
                .any(|c| c.is_whitespace() || "/\\@".contains(c))
        {
            return Err("Enter a server name or IP address.".into());
        }
        let username = self.username.trim();
        if username.is_empty() {
            return Err("Enter an SSH username.".into());
        }
        let port = self
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or("Enter a port between 1 and 65535.")?;
        Ok(Profile {
            host: host.to_ascii_lowercase(),
            username: username.into(),
            port,
            remote: folder(&self.start_remote).into(),
        })
    }

    fn set_notice(&mut self, notice: impl Into<String>, error: bool) {
        self.notice = notice.into();
        self.error = error;
    }

    fn start(&mut self, ctx: &Context, profile: Profile, expected: Option<String>) {
        if self.password.is_empty() {
            match profile
                .credential_entry()
                .and_then(|entry| noted(entry.get_password()))
            {
                Ok(password) => self.use_saved_password(password),
                Err(keyring::Error::NoEntry) => {}
                Err(error) => {
                    tracing::warn!("keyring: could not read the SFTP password: {error}");
                    self.focus = Some(FocusField::Password);
                    self.set_notice(crate::credentials::NOTICE, true);
                    return;
                }
            }
        }
        match Worker::start(
            ctx.clone(),
            profile.host.clone(),
            profile.port,
            profile.username.clone(),
            self.password.clone(),
            CLIENT_ID,
            expected,
        ) {
            Ok(worker) => {
                self.profile = Some(profile);
                self.worker = Some(worker);
                self.activity = Some(Activity {
                    label: "Connecting",
                    progress: None,
                });
            }
            Err(error) => {
                self.password.clear();
                self.set_notice(error, true);
            }
        }
    }

    fn connect(&mut self, ctx: &Context, prefs: &Preferences) {
        if self.finishing.is_some() {
            self.set_notice("The last upload is still being finished. Connect again when it is done.", true);
            return;
        }
        match self.draft() {
            Ok(profile) => {
                self.set_notice("", false);
                // The account's local folder applies to every fresh
                // connection; its remote folder is opened once connected.
                self.open_start_local(ctx);
                let key = prefs.host_keys.get(&profile.endpoint()).cloned();
                self.start(ctx, profile, key);
            }
            Err(error) => self.set_notice(error, true),
        }
    }

    fn disconnect(&mut self) {
        let uploading = self.activity.as_ref().is_some_and(|activity| activity.label == "Uploading");
        self.finishing = self.worker.take().filter(|_| uploading).map(Worker::finish);
        self.connected = false;
        self.activity = None;
        self.trust_request = None;
        self.key_change = None;
        self.remote_ready = false;
        self.remote_rows.clear();
        self.remote_hidden = 0;
        self.remote_selection = Selection::default();
        self.pending_folder = None;
        self.password.clear();
        let notice = if uploading {
            "Disconnected. The file being uploaded is finished first; keep OptiVNC open until then."
        } else {
            "Disconnected."
        };
        self.set_notice(notice, false);
    }

    fn submit(&mut self, job: Job) {
        if self.activity.is_some() {
            return;
        }
        let label = job.activity();
        if self.worker.as_ref().is_some_and(|worker| worker.send(job)) {
            self.activity = Some(Activity {
                label,
                progress: None,
            });
        } else {
            self.connection_lost();
        }
    }

    fn connection_lost(&mut self) {
        self.disconnect();
        self.finishing = None;
        self.set_notice("Connection closed. Reconnect to continue.", true);
    }

    /// Report the end of an upload that went on after Disconnect.
    fn poll_finishing(&mut self) {
        while let Some(events) = &self.finishing {
            match events.try_recv() {
                Ok(Event::Complete(Err(error))) => {
                    self.finishing = None;
                    self.set_notice(format!("The last upload failed: {error}"), true);
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finishing = None;
                    self.set_notice("Disconnected. The file being uploaded has finished.", false);
                }
            }
        }
    }

    fn poll(&mut self, ctx: &Context) {
        self.poll_finishing();
        if self.local_initial {
            self.local_initial = false;
            self.local.open(ctx, self.local.path.clone());
        }
        if let Some(receive) = &self.local.waiting {
            let result = match receive.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Local file listing stopped.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.local.waiting = None;
                self.local.pending = None;
                match result {
                    Ok((path, rows)) => {
                        self.local.input = path.to_string_lossy().into_owned();
                        self.local.path = path;
                        self.local.rows = rows;
                        self.local.selection = Selection::default();
                        self.local.listed = true;
                    }
                    Err(error) => {
                        self.set_notice(error, true);
                        self.local.input = self.local.path.to_string_lossy().into_owned();
                        if !self.local.listed {
                            self.local.listed = true;
                            self.local.open(ctx, self.local.path.clone());
                        }
                    }
                }
            }
        }
        loop {
            let event = match self.worker.as_ref().map(|worker| worker.events.try_recv()) {
                Some(Ok(event)) => event,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.connection_lost();
                    break;
                }
                _ => break,
            };
            match event {
                Event::Connected => {
                    self.connected = true;
                    self.activity = None;
                    if let Err(error) = self.remember_password() {
                        let message = if self.remember {
                            format!(
                                "Connected, but the password was not saved ({error}). Enter it \
                                 each time you connect."
                            )
                        } else {
                            format!(
                                "Connected, but the password saved earlier could not be removed \
                                 ({error}). It may still be stored."
                            )
                        };
                        self.set_notice(message, true);
                    } else if !self.error {
                        // An error since connecting began is the local folder's.
                        self.set_notice("Connected. Host key verified.", false);
                    }
                    self.password.clear();
                    // Every connection starts in the configured folder, or `/`.
                    self.remote_input = remote_start(
                        self.profile.as_ref().map_or("", |profile| profile.remote.as_str()),
                    );
                    self.list_remote(self.remote_input.clone());
                }
                Event::ConnectionFailed(error) => {
                    self.password.clear();
                    self.activity = None;
                    self.worker = None;
                    self.set_notice(error, true);
                }
                Event::UnverifiedKey(fingerprint) => {
                    self.activity = None;
                    self.worker = None;
                    self.trust_request = Some(fingerprint);
                }
                Event::KeyChanged { expected, presented } => {
                    self.password.clear();
                    self.activity = None;
                    self.worker = None;
                    self.set_notice("The server's host key changed. Connection refused.", true);
                    self.key_change = Some((expected, presented));
                }
                Event::Progress { done, total } => {
                    if let Some(activity) = &mut self.activity {
                        activity.progress = Some((done, total));
                    }
                }
                Event::Complete(result) => {
                    let activity = self.activity.take();
                    match result {
                        Ok(Output::Listing { path, entries }) => {
                            self.remote_input = path.clone();
                            self.remote_path = path;
                            let listed = entries.len();
                            self.remote_rows = entries
                                .into_iter()
                                .filter(|entry| valid_component(&entry.name))
                                .collect();
                            self.remote_hidden = listed - self.remote_rows.len();
                            self.remote_selection = Selection::default();
                            self.remote_ready = true;
                        }
                        Ok(Output::Change(message)) => self.set_notice(message, false),
                        Err(error) => {
                            self.set_notice(error, true);
                            if self.remote_ready {
                                self.remote_input = self.remote_path.clone();
                            }
                        }
                    }
                    match activity.map(|activity| activity.label) {
                        Some("Downloading") => {
                            let path = self.local.pending.as_ref().unwrap_or(&self.local.path);
                            self.local.open(ctx, path.clone());
                        }
                        Some("Uploading" | "Deleting" | "Creating folder") => {
                            self.list_remote(self.remote_path.clone());
                        }
                        _ => {}
                    }
                    // A folder asked for meanwhile, once nothing else runs
                    // (after the listing just started above, if any).
                    if self.activity.is_none()
                        && self.connected
                        && let Some(path) = self.pending_folder.take()
                    {
                        self.list_remote(path);
                    }
                }
            }
        }
    }

    /// Store the password this connection used, or, with "Remember
    /// password" cleared, remove the one stored for this login earlier.
    fn remember_password(&self) -> Result<(), keyring::Error> {
        let Some(profile) = &self.profile else {
            return Ok(());
        };
        let entry = profile.credential_entry()?;
        if self.remember {
            return noted(entry.set_password(&self.password));
        }
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn profile_controls(&mut self, ui: &mut Ui, env: &mut Env) {
        let locked = self.worker.is_some()
            || self.trust_request.is_some()
            || self.key_change.is_some();
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Server");
                    let host_changed = field(ui, &mut self.host, 154.0, "server.example.com").changed();
                    ui.label("Port");
                    let port_changed = field(ui, &mut self.port, 62.0, "22").changed();
                    ui.label("Username");
                    let username = field(ui, &mut self.username, 98.0, "");
                    if self.focus == Some(FocusField::Username) {
                        username.request_focus();
                        self.focus = None;
                    }
                    if host_changed || port_changed || username.changed() {
                        self.password.clear();
                        self.reset_remember();
                    }
                    ui.label("Password");
                    let password = ui.add_sized(
                        [108.0, 26.0],
                        egui::TextEdit::singleline(&mut self.password).password(true),
                    );
                    if self.focus == Some(FocusField::Password) {
                        password.request_focus();
                        self.focus = None;
                    }
                    if submitted(ui, &password) && !locked {
                        self.connect(ui.ctx(), env.prefs);
                    }
                });
            });
            if locked {
                let label = if self.connected {
                    "Disconnect"
                } else {
                    "Cancel connection"
                };
                if ui.button(label).clicked() {
                    self.disconnect();
                }
            } else if primary(ui, "Connect", true) {
                self.connect(ui.ctx(), env.prefs);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.checkbox(&mut self.remember, "Remember password").changed() {
                        self.remember_chosen = true;
                    }
                    self.account_combo(ui, &ctx, env);
                });
            });
            if ui
                .button("Save")
                .on_hover_text("Save this server and account to the shared host list")
                .clicked()
            {
                self.save_account(env);
            }
            let selected = self
                .selected_host
                .and_then(|id| env.hosts.get_id(id))
                .map(HostProfile::shown);
            if let Some(shown) = selected {
                let (host_id, nickname) = (shown.id, shown.nickname.clone());
                let has_account = self
                    .selected_record(env.hosts, env.rules)
                    .is_some_and(|host| host.account(self.username.trim()).is_some());
                if ui
                    .add_enabled(has_account, egui::Button::new("Remove account"))
                    .on_hover_text("Remove this username from the saved host")
                    .clicked()
                {
                    env.hosts.remove_account(host_id, self.username.trim());
                    self.set_notice(
                        format!("Removed {} from {nickname}.", self.username.trim()),
                        false,
                    );
                }
                if ui
                    .button("Delete host")
                    .on_hover_text("Delete this host from the VNC and SFTP lists")
                    .clicked()
                {
                    self.pending_delete = Some(shown);
                }
            }
            if self.connected
                && ui
                    .button("Open VNC to this host")
                    .on_hover_text("Show this host in the VNC workspace")
                    .clicked()
            {
                self.vnc_request = true;
                ui.ctx().request_repaint();
            }
            let state = if self.connected {
                "●  Verified SSH"
            } else {
                "○  Disconnected"
            };
            ui.label(RichText::new(state).color(if self.connected {
                accent(ui)
            } else {
                ui.visuals().weak_text_color()
            }));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Remote folder").on_hover_text(
                "Opened after connecting with this account; saved with it",
            );
            field(ui, &mut self.start_remote, 180.0, "/");
            ui.label("Local folder")
                .on_hover_text("Shown in the local pane for this account; saved with it");
            field(ui, &mut self.start_local, 220.0, "current folder");
            if ui.button("Browse").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_directory(&self.local.path)
                    .pick_folder()
            {
                self.start_local = path.to_string_lossy().into_owned();
                self.open_start_local(&ctx);
            }
            if ui
                .button("Use current folders")
                .on_hover_text("Take both folders from the panes below")
                .clicked()
            {
                if self.connected && self.remote_ready {
                    self.start_remote = self.remote_path.clone();
                }
                self.start_local = self.local.path.to_string_lossy().into_owned();
            }
        });
    }

    /// Fill in the form from a saved host's main address, with `account`,
    /// else its first account (saved, or from the rules).
    fn use_saved_host(
        &mut self,
        ctx: &Context,
        host: &HostProfile,
        rules: &Rules,
        account: Option<SftpAccount>,
    ) {
        self.host = host.host.clone();
        self.port = host.effective_sftp_port(rules).to_string();
        self.selected_host = Some(host.id);
        self.password.clear();
        self.reset_remember();
        match account.or_else(|| host.accounts_or_defaults(rules).into_iter().next()) {
            Some(account) => self.apply_account(ctx, &account),
            None => {
                self.username.clear();
                self.start_remote.clear();
                self.start_local.clear();
                self.focus = Some(FocusField::Username);
            }
        }
    }

    /// Before connecting, the remote pane shows the saved hosts as cards:
    /// click one to fill in the form, double-click to connect, right-click
    /// to connect with another of its accounts or delete it.
    fn host_cards(&mut self, ui: &mut Ui, env: &mut Env) {
        enum Action {
            Fill(usize),
            Connect(usize, Option<SftpAccount>),
            Delete(usize),
        }
        let mut action = None;
        let port: Option<u16> = self.port.trim().parse().ok();
        ui.label(RichText::new("Saved hosts").weak());
        let max_height = ui.available_height().max(super::host_cards::rows_height(1.0));
        super::host_cards::host_grid(
            ui,
            env.hosts,
            &mut self.host_filter,
            usize::MAX,
            max_height,
            "Saved hosts appear here. Fill in the form above and select Save.",
            |ui, i| {
                let host = &env.hosts.hosts()[i];
                let accounts = host.accounts_or_defaults(env.rules);
                let sftp_port = host.effective_sftp_port(env.rules);
                let address = match accounts.first() {
                    Some(account) => format!("{}@{}:{sftp_port}", account.username, host.host),
                    None => format!("{}:{sftp_port}", host.host),
                };
                // The host whose SFTP endpoint (of any address) is in the form.
                let selected = port.is_some_and(|port| {
                    host.sftp_address(self.host.trim(), port, env.rules).is_some()
                });
                let response = super::host_cards::host_card(ui, &host.nickname, &address, selected)
                    .on_hover_text(format!(
                        "{address}\nClick to fill in, double-click to connect, right-click for more"
                    ));
                if response.double_clicked() {
                    action = Some(Action::Connect(i, None));
                } else if response.clicked() {
                    action = Some(Action::Fill(i));
                }
                response.context_menu(|ui| {
                    if ui.button("Connect").clicked() {
                        action = Some(Action::Connect(i, None));
                        ui.close();
                    }
                    if accounts.len() > 1 {
                        ui.separator();
                        ui.label(RichText::new("Connect as").small().weak());
                        for account in &accounts {
                            if ui.button(&account.username).clicked() {
                                action = Some(Action::Connect(i, Some(account.clone())));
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
        let ctx = ui.ctx().clone();
        match action {
            Some(Action::Fill(i)) => {
                let host = env.hosts.hosts()[i].clone();
                self.use_saved_host(&ctx, &host, env.rules, None);
            }
            Some(Action::Connect(i, account)) => {
                let host = env.hosts.hosts()[i].clone();
                self.use_saved_host(&ctx, &host, env.rules, account);
                self.connect_or_ask(&ctx, env.prefs);
            }
            Some(Action::Delete(i)) => self.pending_delete = Some(env.hosts.hosts()[i].shown()),
            None => {}
        }
    }

    /// The saved host's accounts, then rule defaults it lacks, then a way to
    /// start a new one.
    fn account_combo(&mut self, ui: &mut Ui, ctx: &Context, env: &mut Env) {
        // Only while the form is on the saved host's SFTP endpoint, port
        // included: another port is another machine's accounts.
        let host = self.selected_record(env.hosts, env.rules);
        let saved: Vec<SftpAccount> = host.map(|host| host.accounts.clone()).unwrap_or_default();
        let suggested: Vec<SftpAccount> = self
            .rule_suggestions(host, env.rules)
            .into_iter()
        .filter(|account| !saved.iter().any(|s| s.username == account.username))
        .collect();
        let mut picked = None;
        let mut new_account = false;
        let selected = if self.username.trim().is_empty() {
            "Account".to_string()
        } else {
            self.username.trim().to_string()
        };
        egui::ComboBox::from_id_salt("sftp_accounts")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for account in &saved {
                    let current = account.username == self.username.trim();
                    if ui.selectable_label(current, &account.username).clicked() {
                        picked = Some(account.clone());
                    }
                }
                for account in &suggested {
                    if ui
                        .selectable_label(false, format!("{} (from rules)", account.username))
                        .clicked()
                    {
                        picked = Some(account.clone());
                    }
                }
                if !saved.is_empty() || !suggested.is_empty() {
                    ui.separator();
                }
                new_account = ui.selectable_label(false, "New account…").clicked();
            });
        if let Some(account) = picked {
            self.apply_account(ctx, &account);
        } else if new_account {
            self.username.clear();
            self.password.clear();
            self.reset_remember();
            self.start_remote.clear();
            self.start_local.clear();
            self.focus = Some(FocusField::Username);
            self.set_notice("Enter the new username, then select Save.", false);
        }
    }

    /// Rule accounts to offer: those the VNC switch found, while the form
    /// is still on the endpoint it filled in; else the saved host's, looked
    /// up by the VNC endpoint of the address the form is on (which need not
    /// be its main one); else the first rule matching the form's SFTP
    /// endpoint.
    fn rule_suggestions(&self, host: Option<&HostProfile>, rules: &Rules) -> Vec<SftpAccount> {
        let Ok(port) = self.port.trim().parse::<u16>() else {
            return Vec::new();
        };
        if let Some((host, suggested_port, source)) = &self.suggestions
            && *suggested_port == port
            && same_host(host, &self.host)
        {
            return rule_accounts(rules, host, *source);
        }
        match host.and_then(|host| host.sftp_address(&self.host, port, rules)) {
            Some(address) => rule_accounts(rules, &address.host, Port::Vnc(address.vnc_port)),
            None => rule_accounts(rules, self.host.trim(), Port::Sftp(port)),
        }
    }

    /// Delete exactly the host the prompt showed, or nothing if it was
    /// replaced, renamed or removed in the meantime.
    fn confirm_delete(&mut self, hosts: &mut HostList) {
        let Some(shown) = self.pending_delete.take() else {
            return;
        };
        let (host_id, nickname) = (shown.id, shown.nickname.clone());
        if hosts.remove_exact(&shown).is_some() {
            self.set_notice(format!("Deleted \"{nickname}\"."), false);
            if self.selected_host == Some(host_id) {
                self.selected_host = None;
            }
        } else {
            self.set_notice(
                format!("\"{nickname}\" changed or was removed in the meantime; nothing was deleted."),
                true,
            );
        }
    }

    fn save_account(&mut self, env: &mut Env) {
        match self.draft() {
            Ok(profile) => {
                let account = SftpAccount {
                    username: profile.username.clone(),
                    remote_dir: folder(&self.start_remote).into(),
                    local_dir: folder(&self.start_local).into(),
                };
                let host_id = env.hosts.save_sftp(
                    self.selected_host,
                    &profile.host,
                    profile.port,
                    account,
                    env.rules,
                );
                let nickname = env
                    .hosts
                    .get_id(host_id)
                    .map_or_else(String::new, |host| host.nickname.clone());
                self.set_notice(
                    format!("Saved {} on host \"{nickname}\".", profile.username),
                    false,
                );
                self.selected_host = Some(host_id);
            }
            Err(error) => self.set_notice(error, true),
        }
    }

    fn list_remote(&mut self, path: String) {
        // Not trimmed: a listed folder name may really end in a space.
        if !path.starts_with('/') {
            self.set_notice("Enter an absolute remote path starting with /.", true);
            return;
        }
        let path = path.trim_end_matches('/');
        self.submit(Job::List(if path.is_empty() {
            "/".into()
        } else {
            path.into()
        }));
    }

    fn local_ui(&mut self, ui: &mut Ui, height: f32) {
        pane(ui, "Local", "This computer", height, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Up").clicked() {
                    if let Some(path) = self.local.path.parent() {
                        self.local.open(ui.ctx(), path.to_path_buf());
                    }
                }
                if ui.button("Browse").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_directory(&self.local.path)
                        .pick_folder()
                    {
                        self.local.open(ui.ctx(), path);
                    }
                }
                let response = field(
                    ui,
                    &mut self.local.input,
                    (ui.available_width() - 48.0).max(65.0),
                    "",
                );
                if ui.button("Go").clicked() || submitted(ui, &response) {
                    self.local.open(ui.ctx(), PathBuf::from(&self.local.input));
                }
            });
            if self.local.waiting.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Reading local folder");
                });
            }
            let clicked = file_rows(
                ui,
                "local_files",
                &mut self.local.selection,
                self.local.rows.len(),
                |index| {
                    let entry = &self.local.rows[index];
                    (&entry.name, entry.directory, entry.size)
                },
                "This folder is empty.",
            );
            if let Some(entry) = clicked.and_then(|index| self.local.rows.get(index)) {
                if entry.directory {
                    self.local.open(ui.ctx(), entry.path.clone());
                }
            }
        });
    }

    fn remote_ui(&mut self, ui: &mut Ui, height: f32, env: &mut Env) {
        let subtitle = self
            .profile
            .as_ref()
            .filter(|_| self.connected)
            .map_or_else(|| "SFTP server".into(), Profile::label);
        pane(ui, "Remote", &subtitle, height, |ui| {
            // Nothing to browse yet: offer the saved hosts instead.
            if !self.connected && self.worker.is_none() && self.trust_request.is_none() {
                self.host_cards(ui, env);
                return;
            }
            ui.add_enabled_ui(self.connected && self.activity.is_none(), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        let parent = self
                            .remote_path
                            .trim_end_matches('/')
                            .rsplit_once('/')
                            .map_or("/", |(path, _)| if path.is_empty() { "/" } else { path });
                        self.list_remote(parent.to_string());
                    }
                    if ui.button("Refresh").clicked() {
                        self.list_remote(self.remote_path.clone());
                    }
                    let response = field(
                        ui,
                        &mut self.remote_input,
                        (ui.available_width() - 48.0).max(65.0),
                        "/",
                    );
                    if ui.button("Go").clicked() || submitted(ui, &response) {
                        self.list_remote(self.remote_input.trim_start().to_string());
                    }
                });
            });
            let empty = if !self.connected {
                "Connect to browse the server."
            } else if !self.remote_ready {
                "Enter a remote path and select Go."
            } else if self.remote_hidden > 0 {
                "No other items."
            } else {
                "This folder is empty."
            };
            if self.remote_hidden > 0 {
                ui.weak(format!(
                    "{} item(s) with ':' or '\\' in the name not shown.",
                    self.remote_hidden
                ));
            }
            let clicked = file_rows(
                ui,
                "remote_files",
                &mut self.remote_selection,
                self.remote_rows.len(),
                |index| {
                    let entry = &self.remote_rows[index];
                    (&entry.name, entry.is_dir, entry.size)
                },
                empty,
            );
            if self.activity.is_none() {
                if let Some(entry) = clicked.and_then(|index| self.remote_rows.get(index)) {
                    if entry.is_dir {
                        self.list_remote(remote_child(&self.remote_path, &entry.name));
                    }
                }
            }
        });
    }

    fn actions(&mut self, ui: &mut Ui) {
        let actionable = self.connected && self.remote_ready && self.activity.is_none();
        let can_download =
            actionable && self.local.waiting.is_none() && !self.remote_selection.indices.is_empty();
        let can_upload = actionable
            && self.local.selection.indices.iter().any(|index| {
                self.local
                    .rows
                    .get(*index)
                    .is_some_and(|entry| !entry.directory)
            });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Transfer").strong());
            if primary(ui, "Upload →", can_upload) {
                self.upload();
            }
            if primary(ui, "← Download", can_download) {
                self.download();
            }
            ui.separator();
            if ui.add_enabled(actionable, egui::Button::new("New remote folder")).clicked() {
                self.directory_name = Some(String::new());
            }
            if ui.add_enabled(actionable && !self.remote_selection.indices.is_empty(), egui::Button::new("Delete remote")).clicked() {
                let targets = self.remote_targets();
                self.confirmation = Some(Confirmation {
                    heading: "Delete remote items?",
                    message: format!("Permanently delete {} selected item(s) in {}? Only empty folders can be deleted.", targets.len(), self.remote_path),
                    button: "Delete",
                    job: Job::Remove(targets),
                });
            }
            ui.weak(format!(
                "{} local selected · {} remote selected",
                self.local.selection.indices.len(), self.remote_selection.indices.len()
            ));
        });
    }

    fn remote_targets(&self) -> Vec<(String, bool)> {
        self.remote_selection
            .indices
            .iter()
            .filter_map(|index| self.remote_rows.get(*index))
            .map(|entry| (remote_child(&self.remote_path, &entry.name), entry.is_dir))
            .collect()
    }

    fn upload(&mut self) {
        let selected = &self.local.selection.indices;
        if selected.iter().any(|i| self.local.rows.get(*i).is_some_and(|entry| entry.directory)) {
            self.set_notice("Folders cannot be uploaded. Select files only.", true);
            return;
        }
        let files = self
            .local
            .selection
            .indices
            .iter()
            .filter_map(|index| self.local.rows.get(*index))
            .filter(|entry| !entry.directory)
            .map(|entry| {
                let name = entry
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| valid_component(name))
                    .ok_or_else(|| format!("Cannot upload the file name {}.", entry.name))?;
                Ok((entry.path.clone(), remote_child(&self.remote_path, name)))
            })
            .collect::<Result<Vec<_>, String>>();
        let files = match files {
            Ok(files) => files,
            Err(error) => {
                self.set_notice(error, true);
                return;
            }
        };
        // Only the names the listing shows as taken may be replaced, and only
        // after confirmation; the server refuses to overwrite any other.
        let files: Vec<_> = files
            .into_iter()
            .map(|(local, remote)| {
                let exists = self
                    .remote_rows
                    .iter()
                    .any(|entry| remote_child(&self.remote_path, &entry.name) == remote);
                (local, remote, exists)
            })
            .collect();
        let conflicts = files.iter().any(|(_, _, exists)| *exists);
        let job = Job::Upload { files };
        if conflicts {
            self.confirmation = Some(Confirmation {
                heading: "Replace remote files?",
                message: format!(
                    "One or more selected names already exist in {}.",
                    self.remote_path
                ),
                button: "Upload and replace",
                job,
            });
        } else {
            self.submit(job);
        }
    }

    fn download(&mut self) {
        let targets = self.remote_targets();
        let conflicts = self
            .remote_selection
            .indices
            .iter()
            .filter_map(|index| self.remote_rows.get(*index))
            .any(|entry| self.local.path.join(&entry.name).exists());
        let job = Job::Download {
            targets,
            directory: self.local.path.clone(),
        };
        if conflicts {
            self.confirmation = Some(Confirmation {
                heading: "Replace local files?",
                message: format!(
                    "One or more selected names already exist in {}. Matching files will be overwritten.",
                    self.local.path.display()
                ),
                button: "Download and replace",
                job,
            });
        } else {
            self.submit(job);
        }
    }

    fn dialogs(&mut self, ctx: &Context, id: SessionId, env: &mut Env) {
        let prefs = &mut *env.prefs;
        if let (Some(key), Some(profile)) = (self.trust_request.clone(), self.profile.clone()) {
            let mut accept = false;
            let response = egui::Modal::new(Id::unique(("sftp_host_key", id))).show(ctx, |ui| {
                ui.heading("Verify SSH host key");
                ui.label(format!("First connection to {}", profile.endpoint()));
                ui.label(RichText::new(&key).monospace().strong());
                ui.label("Compare this fingerprint with the one from your server administrator.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    accept = primary(ui, "Trust and connect", true);
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                });
            });
            if accept {
                self.trust_request = None;
                if prefs
                    .host_keys
                    .get(&profile.endpoint())
                    .is_some_and(|old| old != &key)
                {
                    self.password.clear();
                    self.set_notice(
                        "A different host key was already saved for this server.",
                        true,
                    );
                } else {
                    prefs
                        .host_keys
                        .entry(profile.endpoint())
                        .or_insert_with(|| key.clone());
                    self.start(ctx, profile, Some(key));
                }
            } else if response.should_close() {
                self.disconnect();
            }
        }
        if let Some((expected, presented)) = &self.key_change {
            let mut forget = false;
            let endpoint = self.profile.as_ref().map(Profile::endpoint);
            let response = egui::Modal::new(Id::unique(("sftp_key_change", id))).show(ctx, |ui| {
                ui.heading("SSH host key changed");
                ui.label("Verify the change with the server administrator before forgetting the saved key.");
                ui.label("Saved");
                ui.label(RichText::new(expected).monospace());
                ui.label("Received");
                ui.label(RichText::new(presented).monospace());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    forget = ui.button("Forget saved key").clicked();
                    if ui.button("Close").clicked() {
                        ui.close();
                    }
                });
            });
            if forget {
                // Another tab may have replaced it since: that one stays.
                let replaced = endpoint.is_some_and(|endpoint| match prefs.host_keys.get(&endpoint) {
                    Some(saved) if saved == expected => {
                        prefs.host_keys.remove(&endpoint);
                        false
                    }
                    other => other.is_some(),
                });
                self.key_change = None;
                let notice = if replaced {
                    "Another key was trusted since, and is kept. Connect again to use it."
                } else {
                    "Saved key forgotten. Connect again to verify the new one."
                };
                self.set_notice(notice, false);
            } else if response.should_close() {
                self.key_change = None;
            }
        }
        if let Some(confirm) = &self.confirmation {
            let mut accept = false;
            let response = egui::Modal::new(Id::unique(("sftp_confirm", id))).show(ctx, |ui| {
                ui.heading(confirm.heading);
                ui.label(&confirm.message);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    accept = primary(ui, confirm.button, self.activity.is_none());
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                });
            });
            if accept {
                if let Some(confirm) = self.confirmation.take() {
                    self.submit(confirm.job);
                }
            } else if response.should_close() {
                self.confirmation = None;
            }
        }
        if let Some(nickname) = self.pending_delete.as_ref().map(|shown| shown.nickname.clone()) {
            let mut delete = false;
            let response = egui::Modal::new(Id::unique(("sftp_delete_host", id))).show(ctx, |ui| {
                ui.heading("Delete host?");
                ui.label(format!(
                    "Delete \"{nickname}\" from the saved hosts? It is removed from both the VNC and the SFTP lists, including its SFTP accounts."
                ));
                ui.weak("Saved passwords stay in the system keyring and trusted host keys are kept.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    delete = primary(ui, "Delete", true);
                    if ui.button("Cancel").clicked() {
                        ui.close();
                    }
                });
            });
            if delete {
                self.confirm_delete(env.hosts);
            } else if response.should_close() {
                self.pending_delete = None;
            }
        }
        if let Some(name) = &mut self.directory_name {
            let mut create = false;
            let response = egui::Modal::new(Id::unique(("sftp_new_folder", id))).show(ctx, |ui| {
                ui.heading("New remote folder");
                ui.weak(&self.remote_path);
                let edit = ui.text_edit_singleline(name);
                let ready = self.activity.is_none() && valid_component(name.trim());
                create = primary(ui, "Create folder", ready) || (ready && submitted(ui, &edit));
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
            });
            if create {
                let path = remote_child(&self.remote_path, name.trim());
                self.directory_name = None;
                self.submit(Job::CreateDirectory(path));
            } else if response.should_close() {
                self.directory_name = None;
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, id: SessionId, env: &mut Env) {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        Frame::new()
            .fill(surface(ui))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                self.profile_controls(ui, env);
            });
        self.actions(ui);
        egui::Panel::bottom(("sftp_status", id)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(activity) = &self.activity {
                    ui.spinner();
                    ui.label(activity.label);
                    if let Some((done, total)) = activity.progress {
                        ui.add(
                            egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                                .desired_width(125.0)
                                .text(format!("{done} / {total}")),
                        );
                    }
                }
                if !self.notice.is_empty() {
                    let text = RichText::new(&self.notice);
                    if self.error {
                        ui.label(text.color(ui.visuals().error_fg_color));
                    } else {
                        ui.label(text);
                    }
                }
            });
        });
        let height = ui.available_height().max(108.0);
        ui.columns(2, |panes| {
            self.local_ui(&mut panes[0], height);
            self.remote_ui(&mut panes[1], height, env);
        });
        self.dialogs(ui.ctx(), id, env);
    }
}

fn surface(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(28, 38, 51)
    } else {
        Color32::from_rgb(234, 241, 248)
    }
}

fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(128, 211, 228)
    } else {
        Color32::from_rgb(0, 98, 119)
    }
}

fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let color = accent(ui);
    let text_color = if ui.visuals().dark_mode {
        Color32::from_rgb(11, 33, 48)
    } else {
        Color32::WHITE
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).strong().color(text_color))
            .fill(color)
            .min_size(egui::vec2(0.0, 28.0)),
    )
    .clicked()
}

fn field(ui: &mut Ui, value: &mut String, width: f32, hint: &str) -> egui::Response {
    ui.add_sized(
        [width, 26.0],
        egui::TextEdit::singleline(value)
            .font(egui::TextStyle::Monospace)
            .hint_text(hint),
    )
}

fn submitted(ui: &Ui, response: &egui::Response) -> bool {
    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
}

fn pane(ui: &mut Ui, title: &str, subtitle: &str, height: f32, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(surface(ui))
        .corner_radius(8)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), (height - 20.0).max(88.0)));
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(title).size(17.0).strong().color(accent(ui)));
                ui.label(RichText::new(subtitle).monospace().weak());
            });
            content(ui);
        });
}

fn file_rows<'a>(
    ui: &mut Ui,
    id: &str,
    selection: &mut Selection,
    len: usize,
    row: impl Fn(usize) -> (&'a str, bool, u64),
    empty: &str,
) -> Option<usize> {
    ui.horizontal(|ui| {
        ui.weak("Name");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak("Size");
        });
    });
    ui.separator();
    if len == 0 {
        ui.weak(empty);
        return None;
    }
    let mut opened = None;
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, 24.0, len, |ui, rows| {
            for index in rows {
                let (name, dir, size) = row(index);
                ui.push_id(index, |ui| {
                    let caption = if dir { format!("{name}/") } else { name.into() };
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 68.0).max(45.0);
                        let response = ui
                            .add_sized(
                                [width, 24.0],
                                egui::Button::selectable(
                                    selection.indices.contains(&index),
                                    caption,
                                )
                                .truncate(),
                            )
                            .on_hover_text(name);
                        if response.clicked() {
                            selection.click(index, ui.input(|input| input.modifiers));
                        }
                        if response.double_clicked() {
                            opened = Some(index);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(if dir { "—".into() } else { size_label(size) })
                                    .monospace()
                                    .weak(),
                            );
                        });
                    });
                });
            }
        });
    opened
}

/// A folder setting as typed, or empty when it is blank. Folder names may
/// really start or end with spaces, so nothing else is trimmed.
fn folder(value: &str) -> &str {
    if value.trim().is_empty() { "" } else { value }
}

/// The remote folder a connection starts in: the configured one, or `/`.
fn remote_start(configured: &str) -> String {
    match folder(configured) {
        "" => "/".into(),
        path => path.into(),
    }
}

fn valid_component(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

fn remote_child(parent: &str, name: &str) -> String {
    format!("{}/{}", parent.trim_end_matches('/'), name)
}

fn size_label(size: u64) -> String {
    if size < 1024 {
        format!("{size} B")
    } else if size < 1024 * 1024 {
        format!("{:.1} KiB", size as f64 / 1024.0)
    } else if size < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", size as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GiB", size as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod disconnect_tests;
    mod screen_tests;

    // Targets without an account: the tab asks for a username instead of
    // reading the keyring, so these tests never touch it.
    fn target(host: &str, port: u16) -> Target {
        Target {
            host: host.into(),
            port,
            account: None,
            host_id: None,
            source: None,
            folder: None,
        }
    }

    #[test]
    fn a_link_folder_is_opened_in_a_reused_tab() {
        let ctx = Context::default();
        let mut workspace = Workspace::new(None);
        workspace.open(&ctx, target("box.example.com", 22));
        let id = workspace.sessions.focused().unwrap();
        workspace.sessions.get_mut(id).unwrap().state.remote_input = "/alpha".into();
        let mut again = target("box.example.com", 22);
        again.folder = Some("/beta".into());
        workspace.open(&ctx, again);
        assert_eq!(workspace.sessions.focused(), Some(id));
        let tab = &workspace.sessions.get(id).unwrap().state;
        assert_eq!((tab.remote_input.as_str(), tab.start_remote.as_str()), ("/beta", "/beta"));
        // Without one, the tab stays where it is.
        workspace.open(&ctx, target("box.example.com", 22));
        assert_eq!(workspace.sessions.get(id).unwrap().state.remote_input, "/beta");
    }

    #[test]
    fn open_fills_the_blank_tab_then_reuses_it() {
        let ctx = Context::default();
        let mut workspace = Workspace::new(None);
        assert_eq!(workspace.sessions.len(), 1);
        workspace.open(&ctx, target("box.example.com", 2222));
        assert_eq!(workspace.sessions.len(), 1, "the blank tab is filled in");
        let id = workspace.sessions.focused().unwrap();
        let tab = &workspace.sessions.get(id).unwrap().state;
        assert_eq!((tab.host.as_str(), tab.port.as_str()), ("box.example.com", "2222"));
        assert!(tab.focus == Some(FocusField::Username));
        assert!(tab.worker.is_none(), "nothing connects without a login");

        workspace.open(&ctx, target("BOX.example.com", 2222));
        assert_eq!(workspace.sessions.len(), 1, "same endpoint: same tab");
        workspace.open(&ctx, target("box.example.com", 22));
        assert_eq!(workspace.sessions.len(), 2, "another port: a new tab");
        assert_ne!(workspace.sessions.focused(), Some(id));
    }

    #[test]
    fn targets_compares_endpoint_and_account() {
        let mut tab = Tab::new();
        tab.host = "Box.example.com ".into();
        tab.port = "22".into();
        tab.username = "alice".into();
        assert!(tab.targets("box.example.com", 22, None));
        assert!(tab.targets("box.example.com", 22, Some("alice")));
        assert!(!tab.targets("box.example.com", 22, Some("bob")));
        assert!(!tab.targets("box.example.com", 2222, None));
        assert!(!tab.is_blank());
        assert_eq!(tab.connected_endpoint(), None);
    }

    #[test]
    fn apply_account_sets_login_and_folders() {
        let ctx = Context::default();
        let mut tab = Tab::new();
        tab.host = "box.example.com".into();
        tab.password = "old".into();
        tab.apply_account(
            &ctx,
            &SftpAccount {
                username: "alice".into(),
                remote_dir: "/srv/data".into(),
                local_dir: String::new(),
            },
        );
        assert_eq!(tab.username, "alice");
        assert_eq!(tab.remote_input, "/srv/data");
        assert!(tab.password.is_empty(), "a different login drops the typed password");
        assert_eq!(tab.draft().unwrap().remote, "/srv/data");
    }

    #[test]
    fn folders_are_kept_exactly_and_blank_means_root() {
        let ctx = Context::default();
        let mut tab = Tab::new();
        tab.host = "box.example.com".into();
        tab.apply_account(
            &ctx,
            &SftpAccount {
                username: "alice".into(),
                remote_dir: "/srv/data ".into(),
                local_dir: String::new(),
            },
        );
        assert_eq!(tab.remote_input, "/srv/data ");
        assert_eq!(tab.draft().unwrap().remote, "/srv/data ");
        tab.start_remote = "  ".into();
        assert_eq!(tab.draft().unwrap().remote, "");
        assert_eq!(remote_start("  "), "/");
        assert_eq!(remote_start("/a b "), "/a b ");
        assert_eq!(folder(" /x "), " /x ");
    }

    #[test]
    fn every_connection_starts_in_the_configured_folder() {
        let ctx = Context::default();
        let mut tab = Tab::new();
        tab.local_initial = false;
        for (configured, expected) in [("", "/"), ("/srv/data ", "/srv/data ")] {
            // Left over from browsing in an earlier connection.
            tab.remote_input = "/somewhere/else".into();
            let (worker, events, mut jobs) = Worker::fake();
            tab.worker = Some(worker);
            tab.profile = Some(Profile {
                host: "box.example.com".into(),
                username: "alice".into(),
                port: 22,
                remote: configured.into(),
            });
            events.send(Event::Connected).unwrap();
            tab.poll(&ctx);
            assert_eq!(tab.remote_input, expected);
            assert!(matches!(jobs.try_recv(), Ok(Job::List(path)) if path == expected));
            tab.disconnect();
        }
    }

    #[test]
    fn a_saved_password_replaces_the_typed_one_for_the_automatic_connection() {
        let ctx = Context::default();
        let prefs = Preferences::default();
        let mut tab = Tab::new();
        tab.password = "typed".into();
        // No server, so `connect` stops at the form check and starts nothing.
        tab.connect_with_saved(&ctx, &prefs, Some("saved".into()));
        assert_eq!(tab.password, "saved");
        assert!(tab.remember && tab.worker.is_none());
        let mut tab = Tab::new();
        tab.password = "typed".into();
        tab.connect_with_saved(&ctx, &prefs, None);
        assert_eq!(tab.password, "typed");
        assert!(tab.focus == Some(FocusField::Password));
    }

    #[test]
    fn a_loaded_password_does_not_undo_a_cleared_remember_choice() {
        // Nobody chose: a password that was saved stays saved.
        let mut tab = Tab::new();
        tab.use_saved_password("saved".into());
        assert!(tab.remember && tab.password == "saved");
        // Cleared by the user, then connected with the saved password: it
        // is used, and `remember_password` goes on to remove it.
        tab.remember = false;
        tab.remember_chosen = true;
        tab.use_saved_password("saved".into());
        assert!(!tab.remember && tab.password == "saved");
        // On another login the choice starts over.
        tab.reset_remember();
        tab.use_saved_password("other".into());
        assert!(tab.remember);
        // The automatic connection keeps a cleared choice too.
        let mut tab = Tab::new();
        tab.remember_chosen = true;
        tab.connect_with_saved(&Context::default(), &Preferences::default(), Some("saved".into()));
        assert!(!tab.remember && tab.password == "saved");
    }

    #[test]
    fn rule_accounts_are_those_of_the_address_the_form_is_on() {
        // One rule per network: the relay's accounts are not the LAN's.
        let rules = Rules::parse(
            "[[rule]]\nname = \"Relay\"\nhosts = [\"relay.example.com\"]\n\
             vnc_port = \"5####\"\nsftp_port = \"4####\"\n\
             [[rule.account]]\nusername = \"relayuser\"\n\
             [[rule]]\nname = \"LAN\"\nhosts = [\"10.*\"]\n\
             [[rule.account]]\nusername = \"lanuser\"\n",
        )
        .unwrap();
        let mut hosts = HostList::from_hosts(vec![HostProfile::new("Tower", "relay.example.com", 51234)]);
        let id = hosts.get("Tower").unwrap().id;
        hosts.add_address(id, "10.1.2.3", 5900, None).unwrap();
        let names = |tab: &Tab| -> Vec<String> {
            tab.rule_suggestions(tab.selected_record(&hosts, &rules), &rules)
                .into_iter()
                .map(|account| account.username)
                .collect()
        };
        let mut tab = Tab::new();
        tab.selected_host = Some(id);
        // On the host's other address: that address's rule, not the main one's.
        tab.host = "10.1.2.3".into();
        tab.port = "22".into();
        assert_eq!(names(&tab), ["lanuser"]);
        tab.host = "relay.example.com".into();
        tab.port = "41234".into();
        assert_eq!(names(&tab), ["relayuser"]);
        // The VNC switch's own endpoint is asked while the form stays on it.
        tab.suggestions = Some(("10.1.2.3".into(), 22, Port::Vnc(5900)));
        assert_eq!(names(&tab), ["relayuser"], "the form is elsewhere");
        tab.host = "10.1.2.3".into();
        tab.port = "22".into();
        assert_eq!(names(&tab), ["lanuser"]);
        // Off every address of the host, no record is selected.
        tab.port = "2222".into();
        tab.suggestions = None;
        assert!(tab.selected_record(&hosts, &rules).is_none());
    }

    #[test]
    fn a_folder_asked_for_during_an_operation_is_opened_after_it() {
        let ctx = Context::default();
        let mut tab = Tab::new();
        tab.local_initial = false;
        let (worker, events, mut jobs) = Worker::fake();
        tab.worker = Some(worker);
        tab.connected = true;
        let listing = |path: &str| {
            Event::Complete(Ok(Output::Listing {
                path: path.into(),
                entries: Vec::new(),
            }))
        };
        // Idle: opened at once.
        tab.open_folder("/alpha");
        assert!(matches!(jobs.try_recv(), Ok(Job::List(path)) if path == "/alpha"));
        // Asked for while that listing still runs: kept, not dropped.
        tab.open_folder("/beta");
        assert!(jobs.try_recv().is_err());
        events.send(listing("/alpha")).unwrap();
        tab.poll(&ctx);
        assert!(matches!(jobs.try_recv(), Ok(Job::List(path)) if path == "/beta"));
        events.send(listing("/beta")).unwrap();
        tab.poll(&ctx);
        assert_eq!((tab.remote_path.as_str(), tab.remote_input.as_str()), ("/beta", "/beta"));
        assert!(jobs.try_recv().is_err() && tab.pending_folder.is_none());

        // Not connected yet: only the folder to start in changes.
        let mut tab = Tab::new();
        tab.open_folder("/gamma");
        assert_eq!(tab.start_remote, "/gamma");
        assert!(tab.pending_folder.is_none());
    }

    #[test]
    fn reused_tab_takes_the_host_association_and_suggestions() {
        let ctx = Context::default();
        let mut workspace = Workspace::new(None);
        workspace.open(&ctx, target("box.example.com", 22));
        let id = workspace.sessions.focused().unwrap();
        let mut again = target("box.example.com", 22);
        again.host_id = Some(7);
        // Switched from VNC on relay port 51234, which the rules map here.
        again.source = Some(Port::Vnc(51234));
        let rules = |username: &str| {
            Rules::parse(&format!(
                "[[rule]]\nname = \"Relay\"\nhosts = [\"box.example.com\"]\n\
                 vnc_port = \"5####\"\nsftp_port = 22\n\
                 [[rule.account]]\nusername = \"{username}\"\n"
            ))
            .unwrap()
        };
        workspace.open(&ctx, again);
        assert_eq!(workspace.sessions.focused(), Some(id));
        let tab = &mut workspace.sessions.get_mut(id).unwrap().state;
        assert_eq!(tab.selected_host, Some(7));
        // The switch's suggestions are offered while the form stays there.
        let names = |tab: &Tab, rules: &Rules| -> Vec<String> {
            tab.rule_suggestions(None, rules)
                .into_iter()
                .map(|a| a.username)
                .collect()
        };
        assert_eq!(names(tab, &rules("tech")), ["tech"]);
        // Rules imported meanwhile are the ones asked.
        assert_eq!(names(tab, &rules("admin")), ["admin"]);
        tab.port = "2222".into();
        assert!(names(tab, &rules("tech")).is_empty());
        tab.port = "22".into();
        // The association travels with the connected endpoint.
        tab.connected = true;
        tab.profile = Some(Profile {
            host: "box.example.com".into(),
            username: "u".into(),
            port: 22,
            remote: String::new(),
        });
        assert_eq!(
            tab.connected_endpoint().unwrap().host_id,
            Some(7)
        );
    }

    #[test]
    fn remove_account_needs_the_selected_host_on_the_form_endpoint() {
        let mut office = HostProfile::new("Office", "box.example.com", 5900);
        office.sftp_port = Some(2222);
        let hosts = HostList::from_hosts(vec![office]);
        let rules = Rules::default();
        let mut tab = Tab::new();
        tab.selected_host = Some(hosts.get("Office").unwrap().id);
        tab.host = "box.example.com".into();
        tab.port = "2222".into();
        assert!(tab.selected_record(&hosts, &rules).is_some());
        tab.port = "22".into();
        assert!(tab.selected_record(&hosts, &rules).is_none());
        tab.port = "2222".into();
        tab.host = "other.example.com".into();
        assert!(tab.selected_record(&hosts, &rules).is_none());
    }

    #[test]
    fn delete_prompt_removes_only_the_record_it_showed() {
        let mut hosts = HostList::from_hosts(vec![HostProfile::new("A", "a.example.com", 5900)]);
        let shown = hosts.get("A").unwrap().shown();
        let mut tab = Tab::new();
        tab.selected_host = Some(shown.id);
        tab.pending_delete = Some(shown);
        // Replaced meanwhile by another record under the same nickname.
        hosts.remove("A");
        hosts.save_vnc("A", "other.example.com", 5900);
        tab.confirm_delete(&mut hosts);
        assert_eq!(hosts.hosts().len(), 1);
        assert!(tab.error && tab.pending_delete.is_none());
        // The record shown is deleted.
        let current = hosts.get("A").unwrap().shown();
        tab.selected_host = Some(current.id);
        tab.pending_delete = Some(current);
        tab.confirm_delete(&mut hosts);
        assert!(hosts.is_empty());
        assert_eq!(tab.selected_host, None);
    }

    #[test]
    fn account_folder_supersedes_a_pending_local_listing() {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(format!("optivnc-sftp-local-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut tab = Tab::new();
        let shown = tab.local.path.clone();
        // Showing `shown` with nothing pending: no new listing.
        tab.start_local = shown.to_string_lossy().into_owned();
        tab.open_start_local(&ctx);
        assert!(tab.local.pending.is_none());
        // Browsing elsewhere is pending: the account's folder replaces it.
        tab.local.open(&ctx, dir.clone());
        tab.open_start_local(&ctx);
        assert_eq!(tab.local.pending.as_ref(), Some(&shown));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
