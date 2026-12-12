mod worker;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc;

use egui::{Color32, Context, Frame, Id, RichText, Ui};
use serde::{Deserialize, Serialize};

use crate::gui::session_windows;
use crate::session_manager::{SessionId, SessionManager};
use crate::ssh::SftpEntry;
use worker::{Event, Job, Output, Worker};

const CLIENT_ID: &str = concat!("SSH-2.0-OptiVNC_", env!("CARGO_PKG_VERSION"));
const WORKSPACE_KEY: &str = "sftp_workspace";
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

    fn credential_entry(&self) -> Result<keyring::Entry, keyring::Error> {
        keyring::Entry::new("optivnc_sftp", &self.label())
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Preferences {
    profiles: Vec<Profile>,
    host_keys: BTreeMap<String, String>,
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

    pub(super) fn show_detached(&mut self, ctx: &Context) {
        let preferences = &mut self.preferences;
        let outcome = session_windows::show_detached(
            ctx,
            VIEWPORT_NS,
            &mut self.sessions,
            [1150.0, 720.0],
            |ui, id, tab| ui.push_id(id, |ui| tab.ui(ui, id, preferences)).inner,
        );
        for id in outcome.close_requested {
            self.sessions.dock(id);
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui) {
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
                ui.push_id(id, |ui| session.state.ui(ui, id, &mut self.preferences));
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
            selection: Selection::default(),
        }
    }

    fn open(&mut self, ctx: &Context, path: PathBuf) {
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
        let metadata = entry.metadata().ok();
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

struct Tab {
    host: String,
    username: String,
    port: String,
    password: String,
    remember: bool,
    profile: Option<Profile>,
    trust_request: Option<String>,
    /// Saved and presented fingerprints of a server whose key changed.
    key_change: Option<(String, String)>,
    worker: Option<Worker>,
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
            profile: None,
            trust_request: None,
            key_change: None,
            worker: None,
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
            remote: self.remote_input.clone(),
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
                .and_then(|entry| entry.get_password())
            {
                Ok(password) => {
                    self.password = password;
                    self.remember = true;
                }
                Err(keyring::Error::NoEntry) => {}
                Err(error) => {
                    self.set_notice(format!("Could not read saved password: {error}"), true);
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
                self.set_notice("", false);
            }
            Err(error) => {
                self.password.clear();
                self.set_notice(error, true);
            }
        }
    }

    fn connect(&mut self, ctx: &Context, prefs: &Preferences) {
        match self.draft() {
            Ok(profile) => {
                let key = prefs.host_keys.get(&profile.endpoint()).cloned();
                self.start(ctx, profile, key);
            }
            Err(error) => self.set_notice(error, true),
        }
    }

    fn disconnect(&mut self) {
        self.worker = None;
        self.connected = false;
        self.activity = None;
        self.trust_request = None;
        self.key_change = None;
        self.remote_ready = false;
        self.remote_rows.clear();
        self.remote_selection = Selection::default();
        self.password.clear();
        self.set_notice("Disconnected.", false);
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
            self.disconnect();
            self.set_notice("Connection closed. Reconnect to continue.", true);
        }
    }

    fn poll(&mut self, ctx: &Context) {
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
                match result {
                    Ok((path, rows)) => {
                        self.local.input = path.to_string_lossy().into_owned();
                        self.local.path = path;
                        self.local.rows = rows;
                        self.local.selection = Selection::default();
                    }
                    Err(error) => self.set_notice(error, true),
                }
            }
        }
        loop {
            let event = match self.worker.as_ref().map(|worker| worker.events.try_recv()) {
                Some(Ok(event)) => event,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.disconnect();
                    self.set_notice("Connection closed. Reconnect to continue.", true);
                    break;
                }
                _ => break,
            };
            match event {
                Event::Connected => {
                    self.connected = true;
                    self.activity = None;
                    if let Err(error) = self.remember_password() {
                        self.set_notice(
                            format!("Connected. Could not store password: {error}"),
                            true,
                        );
                    } else {
                        self.set_notice("Connected. Host key verified.", false);
                    }
                    self.password.clear();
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
                            self.remote_rows = entries
                                .into_iter()
                                .filter(|entry| valid_component(&entry.name))
                                .collect();
                            self.remote_selection = Selection::default();
                            self.remote_ready = true;
                        }
                        Ok(Output::Change(message)) => self.set_notice(message, false),
                        Err(error) => self.set_notice(error, true),
                    }
                    match activity.map(|activity| activity.label) {
                        Some("Downloading") => self.local.open(ctx, self.local.path.clone()),
                        Some("Uploading" | "Deleting" | "Creating folder") => {
                            self.list_remote(self.remote_path.clone());
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn remember_password(&self) -> Result<(), keyring::Error> {
        if self.remember {
            if let Some(profile) = &self.profile {
                profile.credential_entry()?.set_password(&self.password)?;
            }
        }
        Ok(())
    }

    fn profile_controls(&mut self, ui: &mut Ui, prefs: &mut Preferences) {
        let locked = self.worker.is_some()
            || self.trust_request.is_some()
            || self.key_change.is_some();
        let mut selected = None;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Server");
                    let host_changed = field(ui, &mut self.host, 154.0, "server.example.com").changed();
                    ui.label("Port");
                    let port_changed = field(ui, &mut self.port, 46.0, "22").changed();
                    ui.label("Username");
                    let username_changed = field(ui, &mut self.username, 98.0, "").changed();
                    if host_changed || port_changed || username_changed {
                        self.password.clear();
                        self.remember = false;
                    }
                    ui.label("Password");
                    ui.add_sized(
                        [108.0, 26.0],
                        egui::TextEdit::singleline(&mut self.password).password(true),
                    );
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
                self.connect(ui.ctx(), prefs);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.checkbox(&mut self.remember, "Remember password");
                egui::ComboBox::from_id_salt("sftp_profiles")
                    .selected_text("Saved profiles")
                    .show_ui(ui, |ui| {
                        if prefs.profiles.is_empty() {
                            ui.weak("No profiles saved");
                        }
                        for profile in &prefs.profiles {
                            if ui.selectable_label(false, profile.label()).clicked() {
                                selected = Some(profile.clone());
                            }
                        }
                    });
            });
            if ui.button("Save profile").clicked() {
                match self.draft() {
                    Ok(profile) => {
                        let label = profile.label();
                        if let Some(saved) = prefs
                            .profiles
                            .iter_mut()
                            .find(|saved| saved.label() == label)
                        {
                            *saved = profile;
                        } else {
                            prefs.profiles.push(profile);
                        }
                        self.set_notice("Profile saved.", false);
                    }
                    Err(error) => self.set_notice(error, true),
                }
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
        if let Some(profile) = selected {
            self.host = profile.host;
            self.username = profile.username;
            self.port = profile.port.to_string();
            self.remote_input = profile.remote;
            self.password.clear();
            self.remember = false;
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

    fn remote_ui(&mut self, ui: &mut Ui, height: f32) {
        let subtitle = self
            .profile
            .as_ref()
            .filter(|_| self.connected)
            .map_or_else(|| "SFTP server".into(), Profile::label);
        pane(ui, "Remote", &subtitle, height, |ui| {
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
            } else {
                "This folder is empty."
            };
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

    fn dialogs(&mut self, ctx: &Context, id: SessionId, prefs: &mut Preferences) {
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
                if let Some(endpoint) = endpoint {
                    prefs.host_keys.remove(&endpoint);
                }
                self.key_change = None;
                self.set_notice("Saved key forgotten. Connect again to verify the new one.", false);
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
                    accept = primary(ui, confirm.button, true);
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
        if let Some(name) = &mut self.directory_name {
            let mut create = false;
            let response = egui::Modal::new(Id::unique(("sftp_new_folder", id))).show(ctx, |ui| {
                ui.heading("New remote folder");
                ui.weak(&self.remote_path);
                let edit = ui.text_edit_singleline(name);
                create = primary(ui, "Create folder", valid_component(name.trim()))
                    || (valid_component(name.trim()) && submitted(ui, &edit));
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

    fn ui(&mut self, ui: &mut Ui, id: SessionId, prefs: &mut Preferences) {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        Frame::new()
            .fill(surface(ui))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                self.profile_controls(ui, prefs);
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
            self.remote_ui(&mut panes[1], height);
        });
        self.dialogs(ui.ctx(), id, prefs);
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
