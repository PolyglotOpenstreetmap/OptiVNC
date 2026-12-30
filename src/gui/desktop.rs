use std::path::{Path, PathBuf};

use egui::RichText;

use super::{APP_ID, Launch, OptiVncApp, sftp_ui};
use crate::hosts::{
    DEFAULT_SFTP_PORT, DEFAULT_VNC_PORT, HostList, SftpAccount, rule_accounts,
};
use crate::launch::SftpLaunch;
use crate::modules::{MODULES_FILE, Modules};
use crate::rules::{Port, RULES_FILE, Rules};
use crate::single_instance::Inbox;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Workspace {
    Vnc,
    Sftp,
}

pub(super) struct DesktopApp {
    vnc: OptiVncApp,
    sftp: sftp_ui::Workspace,
    workspace: Workspace,
    rules: Rules,
    /// Where `rules.toml` is read from; `None` where eframe has no storage
    /// folder.
    rules_path: Option<PathBuf>,
    /// Latest rules load or import outcome, and whether it is an error.
    rules_status: Option<(String, bool)>,
    /// What is wrong with the modules file or with what it asks for. Kept
    /// apart from `rules_status`, so that neither replaces the other.
    modules_status: Option<String>,
    /// Settings or saved servers that could not be read at startup.
    settings_status: Option<String>,
    /// A validated file waiting for confirmation to replace the current one.
    rules_replace: Option<PathBuf>,
    /// The `sftp://` link the program was started on, opened on the first
    /// frame (opening needs the egui context).
    pending_sftp: Option<sftp_ui::Target>,
    /// Targets later copies of the program hand over (see
    /// `crate::single_instance`); `None` when this is not the primary.
    inbox: Option<Inbox>,
    /// When the hosts file that was last merged was written.
    hosts_file_seen: Option<std::time::SystemTime>,
    /// Ask for the foreground on the first frame: a window opened from a
    /// link or a file association can otherwise open behind the one that
    /// was clicked.
    focus_on_first_frame: bool,
    /// The main window's title as last set.
    title: String,
    /// The user pinned the bars down: they stay put during a live session
    /// instead of rolling up (see [`DesktopApp::rolled_up_bars`]). Saved.
    bars_pinned: bool,
    /// Until when the rolled-down bars stay open after the pointer left them.
    bars_open_until: f64,
    /// The rolled-down bars as last drawn, to tell when the pointer is on them.
    bars_rect: egui::Rect,
    /// Outcome of the last "Register links" click, and whether it failed.
    #[cfg(target_os = "windows")]
    register_status: Option<(String, bool)>,
    /// Where `modules.toml` is read from and written to.
    modules_path: Option<PathBuf>,
    /// The open "Modules" dialog.
    modules_dialog: Option<ModulesDialog>,
}

/// The "Modules" dialog: the switches of `modules.toml` being edited.
struct ModulesDialog {
    /// The file as read when the dialog opened, with the user's changes;
    /// an error when the file cannot be used, which is then all it shows.
    edit: Result<Modules, String>,
    /// Why the last "Save" did not work.
    save_error: Option<String>,
}

/// The checkboxes of the "Modules" dialog.
fn module_switches(ui: &mut egui::Ui, modules: &mut Modules) {
    // A copy built without macros says nothing about them; what the file
    // asks for stays in it.
    let built_in = cfg!(feature = "macros");
    if built_in {
        ui.checkbox(&mut modules.macros, "Macros")
            .on_hover_text("Macro recording, playback and editing in a VNC session.");
        ui.add_space(8.0);
    }

    let macros = modules.macros_active();
    let mcp = &mut modules.mcp;
    ui.checkbox(&mut mcp.enabled, "MCP server (optivnc mcp)")
        .on_hover_text(
            "Lets an AI assistant use OptiVNC. Alone, the assistant can only read \
             the list of saved hosts.",
        );
    ui.indent("mcp_permissions", |ui| {
        ui.add_enabled_ui(mcp.enabled, |ui| {
            ui.checkbox(&mut mcp.view_screens, "Look at the screen of a saved host");
            ui.checkbox(&mut mcp.send_input, "Click and type on a saved host");
            ui.checkbox(&mut mcp.read_files, "List, read and download files over SFTP");
            ui.checkbox(&mut mcp.write_files, "Upload new files over SFTP");
            if built_in {
                ui.add_enabled_ui(macros, |ui| {
                    let needs = "Needs the macro module.";
                    ui.checkbox(&mut mcp.run_macros, "Run the macros in the macros folder")
                        .on_disabled_hover_text(needs);
                    ui.checkbox(&mut mcp.edit_macros, "Read, add and change those macros")
                        .on_disabled_hover_text(needs);
                });
            }
        });
        if !mcp.hosts.is_empty() {
            ui.weak(format!(
                "{} host table(s) in the file change these for single hosts; they are kept.",
                mcp.hosts.len()
            ));
        }
        ui.weak("The server reads these when the assistant starts it.");
    });
}

/// Where an `sftp://` link goes. The port is the link's, else the SFTP port
/// of the saved host with that name, else 22. The account is the link's
/// user with the folders the saved host or the rules know for it, else the
/// first known account; a path in the link replaces its remote folder.
fn launch_target(hosts: &HostList, rules: &Rules, launch: &SftpLaunch) -> sftp_ui::Target {
    let port = launch
        .port
        .or_else(|| hosts.sftp_port_on(&launch.host, rules))
        .unwrap_or(DEFAULT_SFTP_PORT);
    let profile = hosts.find_sftp(&launch.host, port, rules);
    let suggested = rule_accounts(rules, &launch.host, Port::Sftp(port));
    let known = match profile {
        Some(profile) if !profile.accounts.is_empty() => profile.accounts.clone(),
        _ => suggested.clone(),
    };
    let mut account = match &launch.username {
        Some(username) => Some(
            known
                .iter()
                .chain(&suggested)
                .find(|account| account.username == *username)
                .cloned()
                .unwrap_or_else(|| SftpAccount {
                    username: username.clone(),
                    ..SftpAccount::default()
                }),
        ),
        None => known.first().cloned(),
    };
    if let Some(path) = &launch.path {
        account.get_or_insert_with(SftpAccount::default).remote_dir = path.clone();
    }
    sftp_ui::Target {
        host: launch.host.clone(),
        port,
        account,
        host_id: profile.map(|profile| profile.id),
        source: None,
        folder: launch.path.clone(),
    }
}

/// `rules.toml` in the folder eframe keeps OptiVNC's settings in. Public so
/// a program that knows a site's conventions can install a rules file.
pub fn rules_path() -> Option<PathBuf> {
    eframe::storage_dir(APP_ID).map(|folder| folder.join(RULES_FILE))
}

/// `modules.toml`, beside the rules file.
pub fn modules_path() -> Option<PathBuf> {
    eframe::storage_dir(APP_ID).map(|folder| folder.join(MODULES_FILE))
}

/// Load the optional modules; any problem leaves all of them off and a
/// message to show.
fn load_modules(path: Option<&Path>) -> (Modules, Option<String>) {
    match path.map(Modules::load) {
        Some(Ok(modules)) => {
            let note = modules.unavailable();
            (modules, note)
        }
        Some(Err(error)) => (Modules::default(), Some(format!("Modules not loaded: {error}"))),
        None => (Modules::default(), None),
    }
}

/// `hosts.toml` in the folder eframe keeps OptiVNC's settings in. Public so
/// a program that manages a site's machines can supply them.
pub fn hosts_path() -> Option<PathBuf> {
    eframe::storage_dir(APP_ID).map(|folder| folder.join(crate::provided_hosts::HOSTS_FILE))
}

/// What the top bar says, and whether it is an error: the rules status
/// and, with it or alone, the problem with the modules.
fn shown_status(
    rules: Option<&(String, bool)>,
    modules: Option<&str>,
) -> Option<(String, bool)> {
    match (rules, modules) {
        (Some((text, _)), Some(note)) => Some((format!("{text}\n{note}"), true)),
        (None, Some(note)) => Some((note.to_string(), true)),
        (rules, None) => rules.cloned(),
    }
}

/// Both notes, each on a line of its own.
fn join_notes(one: Option<String>, other: Option<String>) -> Option<String> {
    match (one, other) {
        (Some(one), Some(other)) => Some(format!("{one}\n{other}")),
        (one, other) => one.or(other),
    }
}

/// Load the rules; any problem leaves no rules and a message to show.
fn load_rules(path: Option<&Path>) -> (Rules, Option<(String, bool)>) {
    let Some(path) = path else {
        return (
            Rules::default(),
            Some((
                "This system has no settings folder for a rules file.".into(),
                true,
            )),
        );
    };
    match Rules::load(path) {
        Ok(rules) => (rules, None),
        Err(error) => (
            Rules::default(),
            Some((format!("Rules not loaded: {error}"), true)),
        ),
    }
}

/// Where VNC → SFTP goes for the VNC endpoint `host:port`: the saved host's
/// SFTP port and first account, else what the rules derive, else port 22
/// and no account.
fn sftp_target(hosts: &HostList, rules: &Rules, host: &str, port: u16) -> sftp_ui::Target {
    let profile = hosts.find_vnc_or_guessed(host, port);
    let sftp_port = match profile {
        // Of the address the VNC session is on, not always the main one.
        Some(profile) => profile.sftp_port_at(host, port, rules),
        None => rules
            .sftp_port_for_vnc(host, port)
            .map_or(DEFAULT_SFTP_PORT, |(port, _)| port),
    };
    // Looked up for the VNC endpoint, like the account filled in; the SFTP
    // form keeps offering them while it stays on this endpoint.
    let suggested = rule_accounts(rules, host, Port::Vnc(port));
    let account = profile
        .and_then(|profile| profile.accounts.first().cloned())
        .or_else(|| suggested.first().cloned());
    sftp_ui::Target {
        host: host.to_string(),
        port: sftp_port,
        account,
        host_id: profile.map(|profile| profile.id),
        source: Some(Port::Vnc(port)),
        folder: None,
    }
}

/// Where SFTP → VNC goes: the saved VNC endpoint of the host the tab is
/// associated with (by id, so a rename or split cannot redirect it), while
/// that host still reaches this SFTP endpoint; else of the first saved host
/// that does. A host created from SFTP has no saved VNC endpoint, so then,
/// as without any host, the rules' reverse mapping applies, else port 5900.
fn vnc_endpoint(hosts: &HostList, rules: &Rules, sftp: &sftp_ui::Endpoint) -> (String, u16) {
    let associated = sftp
        .host_id
        .and_then(|id| hosts.get_id(id))
        .filter(|profile| profile.sftp_address(&sftp.host, sftp.port, rules).is_some());
    let profile = associated.or_else(|| hosts.find_sftp(&sftp.host, sftp.port, rules));
    // The VNC endpoint of the same address the SFTP tab is on.
    if let Some(address) = profile
        .and_then(|profile| profile.sftp_address(&sftp.host, sftp.port, rules))
        .filter(|address| !address.vnc_guessed)
    {
        return (address.host, address.vnc_port);
    }
    let port = rules
        .vnc_port_for_sftp(&sftp.host, sftp.port)
        .map_or(DEFAULT_VNC_PORT, |(port, _)| port);
    (sftp.host.clone(), port)
}

impl DesktopApp {
    pub(super) fn new(
        cc: &eframe::CreationContext<'_>,
        launch: Option<Result<Launch, String>>,
        inbox: Option<Inbox>,
        settings_note: Option<String>,
    ) -> Self {
        if let Some(inbox) = &inbox {
            // A target arrives on another thread: wake the window for it.
            let ctx = cc.egui_ctx.clone();
            inbox.set_waker(move || ctx.request_repaint());
        }
        let rules_path = rules_path();
        let (rules, rules_status) = load_rules(rules_path.as_deref());
        let modules_path = modules_path();
        // Its note is shown in the top bar with (or instead of) a rules
        // problem: see `shown_status`.
        let (modules, modules_status) = load_modules(modules_path.as_deref());
        let mut launch_error = None;
        let (initial, sftp_launch) = match launch {
            Some(Ok(Launch::Vnc(initial))) => (Some(initial), None),
            Some(Ok(Launch::Sftp(launch))) => (None, Some(launch)),
            Some(Err(error)) => {
                launch_error = Some(error);
                (None, None)
            }
            None => (None, None),
        };
        let mut vnc = OptiVncApp::with_rules(cc, initial, &rules);
        vnc.enable_sftp_switch();
        #[cfg(feature = "macros")]
        vnc.set_macros_enabled(modules.macros_active());
        #[cfg(not(feature = "macros"))]
        let _ = modules;
        let pending_sftp = sftp_launch.map(|launch| launch_target(vnc.hosts(), &rules, &launch));
        if pending_sftp.is_some() || launch_error.is_some() {
            // Started for something else: leave the host of the last run alone.
            vnc.skip_startup_connect();
        }
        let vnc_note = vnc.hosts().problem().map(str::to_string);
        let mut app = Self {
            sftp: sftp_ui::Workspace::new(cc.storage),
            vnc,
            workspace: if pending_sftp.is_some() {
                Workspace::Sftp
            } else {
                Workspace::Vnc
            },
            rules,
            rules_path,
            rules_status,
            modules_status,
            settings_status: join_notes(settings_note, vnc_note),
            rules_replace: None,
            pending_sftp,
            inbox,
            hosts_file_seen: None,
            focus_on_first_frame: true,
            title: "OptiVNC".into(),
            bars_pinned: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, BARS_PINNED_KEY))
                .unwrap_or(false),
            bars_open_until: 0.0,
            bars_rect: egui::Rect::NOTHING,
            #[cfg(target_os = "windows")]
            register_status: None,
            modules_path,
            modules_dialog: None,
        };
        app.merge_hosts_file();
        if launch_error.is_some() {
            // Beside a problem with the rules or hosts, but not a mere note.
            let problem = app.rules_status.take().filter(|(_, error)| *error).map(|(text, _)| text);
            app.rules_status = join_notes(launch_error, problem).map(|text| (text, true));
        }
        app
    }

    /// "Modules": open the dialog on the modules file as it is now.
    fn modules_controls(&mut self, ui: &mut egui::Ui) {
        let location = self
            .modules_path
            .as_ref()
            .map_or_else(|| "unavailable".into(), |path| path.display().to_string());
        if ui
            .button("⚙ Modules")
            .on_hover_text(format!(
                "Turn macros and the MCP server on or off ({location}). See docs/MODULES.md."
            ))
            .clicked()
        {
            let edit = match &self.modules_path {
                Some(path) => Modules::load(path),
                None => Err("This system has no settings folder for a modules file.".into()),
            };
            self.modules_dialog = Some(ModulesDialog {
                edit,
                save_error: None,
            });
        }
    }

    fn modules_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.modules_dialog else {
            return;
        };
        let mut save = false;
        let response = egui::Modal::new(egui::Id::unique("modules")).show(ctx, |ui| {
            ui.heading("Modules");
            if let Some(path) = &self.modules_path {
                ui.weak(path.display().to_string());
            }
            ui.add_space(8.0);
            match &mut dialog.edit {
                Ok(modules) => module_switches(ui, modules),
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error.as_str());
                    ui.label("Correct or remove the file, then open this dialog again.");
                }
            }
            if let Some(error) = &dialog.save_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                save = ui
                    .add_enabled(dialog.edit.is_ok(), egui::Button::new("Save"))
                    .clicked();
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
            });
        });
        if save {
            if let (Ok(modules), Some(path)) = (&dialog.edit, &self.modules_path) {
                match modules.save(path) {
                    Ok(()) => {
                        // Macros switch at once. The file is valid now, so
                        // only what it asks for can still be wrong; what
                        // the top bar says about rules and hosts stays.
                        #[cfg(feature = "macros")]
                        self.vnc.set_macros_enabled(modules.macros_active());
                        self.modules_status = modules.unavailable();
                        self.modules_dialog = None;
                    }
                    Err(error) => dialog.save_error = Some(error),
                }
            }
        } else if response.should_close() {
            self.modules_dialog = None;
        }
    }

    /// "Register links": make this program open `.vnc` files and `vnc://`
    /// and `sftp://` links.
    #[cfg(target_os = "windows")]
    fn register_controls(&mut self, ui: &mut egui::Ui) {
        if ui
            .button("🔗 Register links")
            .on_hover_text(
                "Open .vnc files and vnc:// and sftp:// links with this copy of OptiVNC \
                 (for your Windows account only)",
            )
            .clicked()
        {
            self.register_status = Some(match crate::launch::register_associations() {
                Ok(()) => (
                    ".vnc files and vnc:// and sftp:// links now open with OptiVNC".into(),
                    false,
                ),
                Err(error) => (format!("Registration failed: {error}"), true),
            });
        }
        if let Some((message, failed)) = &self.register_status {
            let text = RichText::new(message);
            ui.add(
                egui::Label::new(if *failed {
                    text.color(ui.visuals().error_fg_color)
                } else {
                    text.weak()
                })
                .truncate(),
            )
            .on_hover_text(message);
        }
    }

    fn open_sftp(&mut self, ctx: &egui::Context, host: &str, port: u16) {
        let target = sftp_target(self.vnc.hosts(), &self.rules, host, port);
        self.sftp.open(ctx, target);
        self.workspace = Workspace::Sftp;
    }

    /// Open what a later copy of the program was started on. A target that
    /// is already open is brought forward. Otherwise it reuses an idle form
    /// in the main window, or gets a window of its own when that is busy,
    /// so a session being worked in is never replaced.
    /// Merge the hosts file into the saved hosts, if it changed since it
    /// was last read. A file that cannot be used is reported and skipped.
    fn merge_hosts_file(&mut self) {
        let Some(path) = hosts_path() else {
            return;
        };
        let modified = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        if modified.is_none() || modified == self.hosts_file_seen {
            return;
        }
        self.hosts_file_seen = modified;
        match crate::provided_hosts::load(&path) {
            Ok(provided) => {
                let (hosts, addresses) = self.vnc.hosts_mut().merge_provided(&provided);
                if hosts + addresses > 0 && self.rules_status.is_none() {
                    self.rules_status = Some((
                        format!(
                            "Added from {}: {hosts} host(s), {addresses} address(es).",
                            crate::provided_hosts::HOSTS_FILE
                        ),
                        false,
                    ));
                }
            }
            Err(error) => self.rules_status = Some((format!("Hosts not loaded: {error}"), true)),
        }
    }

    fn handed_over(&mut self, ctx: &egui::Context, target: &str) {
        // The program that handed this over may just have supplied hosts.
        self.merge_hosts_file();
        let in_main_window = if target.is_empty() {
            true
        } else {
            match super::launch_for(target) {
                Ok(Launch::Vnc(initial)) => {
                    let own_window = self.vnc.show_launched(
                        &initial.host,
                        initial.port,
                        initial.password,
                        initial.auto_connect,
                        initial.vnc_file.as_deref(),
                    );
                    if !own_window {
                        self.workspace = Workspace::Vnc;
                    }
                    !own_window
                }
                Ok(Launch::Sftp(launch)) => {
                    let target = launch_target(self.vnc.hosts(), &self.rules, &launch);
                    let own_window = self.sftp.open_launched(ctx, target);
                    if !own_window {
                        self.workspace = Workspace::Sftp;
                    }
                    !own_window
                }
                Err(error) => {
                    self.rules_status = Some((error, true));
                    // During a session the bar that shows it is rolled up.
                    self.bars_open_until = ctx.input(|input| input.time) + BARS_MESSAGE;
                    true
                }
            }
        };
        if in_main_window {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        ctx.request_repaint();
    }

    fn open_vnc(&mut self, endpoint: &sftp_ui::Endpoint) {
        let (host, port) = vnc_endpoint(self.vnc.hosts(), &self.rules, endpoint);
        // Leaves a session already connected to that endpoint untouched.
        self.vnc.show_endpoint(&host, port);
        self.workspace = Workspace::Vnc;
    }

    /// The user flipped the workspace toggle: follow the connected host.
    fn switched(&mut self, ctx: &egui::Context, to: Workspace) {
        match to {
            Workspace::Sftp => {
                if let Some((host, port)) = self
                    .vnc
                    .connected_endpoint()
                    .map(|(host, port)| (host.to_string(), port))
                {
                    self.open_sftp(ctx, &host, port);
                }
            }
            Workspace::Vnc => {
                if let Some(endpoint) = self.sftp.connected_endpoint() {
                    self.open_vnc(&endpoint);
                }
            }
        }
    }

    fn rules_controls(&mut self, ui: &mut egui::Ui) {
        let location = self
            .rules_path
            .as_ref()
            .map_or_else(|| "unavailable".into(), |path| path.display().to_string());
        if ui
            .button("Import rules…")
            .on_hover_text(format!(
                "Validate a rules file and copy it to {location}. See docs/RULES.md."
            ))
            .clicked()
        {
            self.pick_rules();
        }
        let problems = join_notes(self.settings_status.clone(), self.modules_status.clone());
        match &shown_status(self.rules_status.as_ref(), problems.as_deref()) {
            Some((message, true)) => {
                ui.add(
                    egui::Label::new(RichText::new(message).color(ui.visuals().error_fg_color))
                        .truncate(),
                )
                .on_hover_text(message);
            }
            Some((message, false)) => {
                ui.add(egui::Label::new(RichText::new(message).weak()).truncate())
                    .on_hover_text(&location);
            }
            None if !self.rules.is_empty() => {
                ui.weak(format!("{} rule(s)", self.rules.len()))
                    .on_hover_text(&location);
            }
            None => {}
        }
    }

    fn pick_rules(&mut self) {
        let Some(destination) = self.rules_path.clone() else {
            self.rules_status = Some((
                "This system has no settings folder for a rules file.".into(),
                true,
            ));
            return;
        };
        let Some(source) = rfd::FileDialog::new()
            .add_filter("Rules", &["toml"])
            .pick_file()
        else {
            return;
        };
        // Validate before asking anything, so a broken file is reported and
        // never replaces a working one.
        let checked = std::fs::read_to_string(&source)
            .map_err(|error| format!("Cannot read {}: {error}", source.display()))
            .and_then(|text| Rules::parse(&text));
        if let Err(error) = checked {
            self.rules_status = Some((format!("Not imported: {error}"), true));
            return;
        }
        if destination.exists() {
            self.rules_replace = Some(source);
        } else {
            self.import_rules(&source, &destination);
        }
    }

    fn import_rules(&mut self, source: &Path, destination: &Path) {
        match Rules::import(source, destination).and_then(|_| Rules::load(destination)) {
            Ok(rules) => {
                self.rules_status = Some((format!("Imported {} rule(s).", rules.len()), false));
                self.vnc.set_rules(&rules);
                self.rules = rules;
            }
            Err(error) => self.rules_status = Some((format!("Not imported: {error}"), true)),
        }
    }

    fn rules_dialog(&mut self, ctx: &egui::Context) {
        let (Some(source), Some(destination)) =
            (self.rules_replace.clone(), self.rules_path.clone())
        else {
            return;
        };
        let mut replace = false;
        let response = egui::Modal::new(egui::Id::unique("replace_rules")).show(ctx, |ui| {
            ui.heading("Replace rules file?");
            ui.label(format!(
                "{} already exists. Replace it with {}?",
                destination.display(),
                source.display()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                replace = ui.button("Replace").clicked();
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
            });
        });
        if replace {
            self.rules_replace = None;
            self.import_rules(&source, &destination);
        } else if response.should_close() {
            self.rules_replace = None;
        }
    }
}

/// Storage key for [`DesktopApp::bars_pinned`].
const BARS_PINNED_KEY: &str = "bars_pinned";
/// How close to the window's top edge the pointer must come to roll the
/// bars down.
const BARS_EDGE: f32 = 4.0;
/// How long rolled-down bars stay after the pointer leaves them, in seconds,
/// so that a pointer brushing past the edge does not make them flicker.
const BARS_LINGER: f64 = 0.6;
/// How long they come down by themselves to show an error, in seconds.
const BARS_MESSAGE: f64 = 6.0;
/// Size of the tab that marks where the rolled-up bars are.
const BARS_TAB: egui::Vec2 = egui::vec2(56.0, 12.0);

impl DesktopApp {
    /// The workspace toggle and the app-wide buttons: the top bar's contents.
    fn workspace_bar(&mut self, ui: &mut egui::Ui) {
        ui.selectable_value(&mut self.workspace, Workspace::Vnc, "VNC");
        ui.selectable_value(&mut self.workspace, Workspace::Sftp, "SFTP");
        ui.separator();
        self.modules_controls(ui);
        ui.separator();
        self.rules_controls(ui);
        #[cfg(target_os = "windows")]
        {
            ui.separator();
            self.register_controls(ui);
        }
    }

    /// Whether the bars roll up this frame: during a live session in the VNC
    /// tab, unless the user pinned them down.
    fn bars_roll_up(&self) -> bool {
        !self.bars_pinned
            && self.workspace == Workspace::Vnc
            && self.vnc.docked_session_connected()
    }

    /// While rolled up: a small tab at the top edge, and the bars sliding
    /// down over the remote screen when the pointer reaches the edge (or the
    /// tab). They stay while the pointer is on them or one of their menus is
    /// open, then roll back up a moment after it leaves.
    fn rolled_up_bars(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        let now = ctx.input(|input| input.time);
        let pointer = ctx.input(|input| input.pointer.latest_pos());
        let tab = egui::Rect::from_min_size(
            egui::pos2(screen.center().x - BARS_TAB.x / 2.0, screen.top()),
            BARS_TAB,
        );
        let was_open = now < self.bars_open_until;
        let wanted = pointer.is_some_and(|pos| {
            pos.y <= screen.top() + BARS_EDGE
                || tab.contains(pos)
                || (was_open && self.bars_rect.expand(8.0).contains(pos))
        }) || (was_open && egui::Popup::is_any_open(ctx));
        if wanted {
            self.bars_open_until = now + BARS_LINGER;
        }
        let open = now < self.bars_open_until;
        if open && !wanted {
            // Wake up to roll them back up even if nothing else moves.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                (self.bars_open_until - now).max(0.0),
            ));
        }
        let shown = ctx.animate_bool_with_time(egui::Id::unique("rolled_bars_anim"), open, 0.15);

        if shown < 1.0 {
            egui::Area::new(egui::Id::unique("rolled_bars_tab"))
                .order(egui::Order::Foreground)
                .fixed_pos(tab.min)
                .interactable(false)
                .show(ctx, |ui| {
                    let visuals = ui.visuals();
                    let painter = ui.painter();
                    painter.rect_filled(
                        tab,
                        egui::CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 },
                        visuals.window_fill.gamma_multiply(0.85),
                    );
                    painter.text(
                        tab.center(),
                        egui::Align2::CENTER_CENTER,
                        "▾",
                        egui::FontId::proportional(11.0),
                        visuals.weak_text_color(),
                    );
                    ui.allocate_rect(tab, egui::Sense::hover());
                });
        }
        if shown <= 0.0 {
            return;
        }
        // Slides down from above the window as `shown` goes 0 → 1.
        let height = if self.bars_rect.is_positive() { self.bars_rect.height() } else { 100.0 };
        let top = screen.top() - (1.0 - shown) * height;
        let response = egui::Area::new(egui::Id::unique("rolled_bars"))
            .order(egui::Order::Foreground)
            // Not clamped into the window, or it could not slide up out of it.
            .constrain(false)
            .fixed_pos(egui::pos2(screen.left(), top))
            .show(ctx, |ui| {
                egui::Frame::side_top_panel(ui.style())
                    .shadow(ui.visuals().popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(screen.width() - 16.0);
                        ui.horizontal(|ui| {
                            self.workspace_bar(ui);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .button("📌")
                                    .on_hover_text("Pin the bars: keep them open during sessions")
                                    .clicked()
                                {
                                    self.bars_pinned = true;
                                }
                            });
                        });
                        ui.separator();
                        self.vnc.rolled_bars(ui);
                    });
            });
        self.bars_rect = response.response.rect;
    }
}

impl eframe::App for DesktopApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if std::mem::take(&mut self.focus_on_first_frame) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        let before = self.workspace;
        let ctx = ui.ctx().clone();
        let roll_up = self.bars_roll_up();
        self.vnc.set_bars_rolled_up(roll_up);
        if roll_up {
            self.rolled_up_bars(&ctx);
        } else {
            self.bars_open_until = 0.0;
            let live = self.workspace == Workspace::Vnc && self.vnc.docked_session_connected();
            egui::Panel::top("desktop_workspace").show(ui, |ui| {
                ui.horizontal(|ui| {
                    self.workspace_bar(ui);
                    if live {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button("⏶")
                                .on_hover_text(
                                    "Roll the bars up during sessions; bring them back \
                                     by moving the mouse to the top edge",
                                )
                                .clicked()
                            {
                                self.bars_pinned = false;
                            }
                        });
                    }
                });
            });
        }

        if let Some(target) = self.pending_sftp.take() {
            self.sftp.open(&ctx, target);
        }
        // The user flipped the toggle: follow the connected host. Checked
        // before hand-overs are taken, which pick the workspace themselves
        // and must not be answered with the host of the other one.
        if self.workspace != before {
            self.switched(&ctx, self.workspace);
        }
        while let Some(target) = self.inbox.as_ref().and_then(Inbox::try_next) {
            self.handed_over(&ctx, &target);
        }
        self.sftp.poll(&ctx);
        let rules = &self.rules;
        egui::CentralPanel::default().show(ui, |ui| match self.workspace {
            Workspace::Vnc => self.vnc.ui(ui),
            Workspace::Sftp => {
                self.vnc.poll_session_events(&ctx);
                self.vnc.show_detached_sessions(&ctx);
                self.sftp.ui(ui, self.vnc.hosts_mut(), rules);
            }
        });
        self.sftp
            .show_detached(&ctx, self.vnc.hosts_mut(), &self.rules);

        // Switch buttons clicked this frame; acting now (and repainting)
        // shows the other workspace without waiting for more input.
        if let Some((host, port)) = self.vnc.take_sftp_request() {
            self.open_sftp(&ctx, &host, port);
            ctx.request_repaint();
        }
        if let Some(endpoint) = self.sftp.take_vnc_request() {
            self.open_vnc(&endpoint);
            ctx.request_repaint();
        }
        self.rules_dialog(&ctx);
        self.modules_dialog(&ctx);

        // The VNC session in view names itself in the title bar.
        let title = match self.workspace {
            Workspace::Vnc => self.vnc.window_title(),
            Workspace::Sftp => "OptiVNC".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // Of the file as it is before this save.
        if let Some(folder) = super::settings_folder() {
            crate::settings_file::before_save(&folder, storage);
        }
        eframe::set_value(storage, BARS_PINNED_KEY, &self.bars_pinned);
        eframe::App::save(&mut self.vnc, storage);
        self.sftp.save(storage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{HostProfile, SftpAccount};

    fn rules() -> Rules {
        Rules::parse(
            r#"
[[rule]]
name = "Example relay"
hosts = ["relay.example.com"]
vnc_port = "5####"
sftp_port = "4####"
[[rule.account]]
username = "user"
remote_dir = "/"
"#,
        )
        .unwrap()
    }

    fn account(username: &str) -> SftpAccount {
        SftpAccount {
            username: username.into(),
            remote_dir: "/srv".into(),
            local_dir: String::new(),
        }
    }

    fn link(url: &str) -> SftpLaunch {
        crate::launch::parse_sftp_url(url).unwrap()
    }

    #[test]
    fn a_link_takes_port_and_folders_from_the_saved_host() {
        let mut office = HostProfile::new("Office", "box.example.com", 5900);
        office.sftp_port = Some(2222);
        office.accounts = vec![account("alice"), account("bob")];
        let hosts = HostList::from_hosts(vec![office]);
        let target = launch_target(&hosts, &rules(), &link("sftp://bob@BOX.example.com"));
        assert_eq!(target.port, 2222);
        assert_eq!(target.account, Some(account("bob")));
        assert_eq!(target.host_id, Some(hosts.get("Office").unwrap().id));
        // No user in the link: the host's first account.
        let target = launch_target(&hosts, &rules(), &link("sftp://box.example.com"));
        assert_eq!(target.account, Some(account("alice")));
    }

    #[test]
    fn a_link_to_an_unsaved_host_uses_the_rules() {
        let hosts = HostList::from_hosts(Vec::new());
        let target = launch_target(
            &hosts,
            &rules(),
            &link("sftp://user@relay.example.com:41234"),
        );
        assert_eq!(target.port, 41234);
        assert_eq!(target.host_id, None);
        let found = target.account.unwrap();
        assert_eq!(
            (found.username.as_str(), found.remote_dir.as_str()),
            ("user", "/")
        );
        // An SFTP link is no switch from VNC: the form asks the rules by
        // its own SFTP endpoint.
        assert_eq!(target.source, None);
    }

    #[test]
    fn a_path_in_the_link_replaces_the_remote_folder() {
        let hosts = HostList::from_hosts(Vec::new());
        let target = launch_target(
            &hosts,
            &rules(),
            &link("sftp://user@relay.example.com:41234/home/user/Music"),
        );
        assert_eq!(target.account.unwrap().remote_dir, "/home/user/Music");
        // An unknown user, and no user at all, still open the path.
        let target = launch_target(&hosts, &rules(), &link("sftp://x@other.example.com/srv"));
        let found = target.account.unwrap();
        assert_eq!(
            (found.username.as_str(), found.remote_dir.as_str()),
            ("x", "/srv")
        );
        assert_eq!(target.port, DEFAULT_SFTP_PORT);
        let target = launch_target(&hosts, &rules(), &link("sftp://other.example.com/srv"));
        assert_eq!(target.account.unwrap().remote_dir, "/srv");
    }

    #[test]
    fn vnc_to_sftp_prefers_the_saved_host() {
        let mut office = HostProfile::new("Office", "box.example.com", 5900);
        office.sftp_port = Some(2222);
        office.accounts = vec![account("alice"), account("bob")];
        let hosts = HostList::from_hosts(vec![office]);
        let target = sftp_target(&hosts, &rules(), "BOX.example.com", 5900);
        assert_eq!(target.port, 2222);
        assert_eq!(target.account.unwrap().username, "alice");
        assert_eq!(target.host_id, Some(hosts.get("Office").unwrap().id));
    }

    #[test]
    fn vnc_to_sftp_falls_back_to_rules_then_defaults() {
        let hosts = HostList::from_hosts(vec![HostProfile::new("Dev", "relay.example.com", 51234)]);
        let target = sftp_target(&hosts, &rules(), "relay.example.com", 51234);
        assert_eq!(target.port, 41234);
        assert_eq!(target.account.unwrap().username, "user");
        // Unsaved endpoint: still the rules.
        let target = sftp_target(&HostList::default(), &rules(), "relay.example.com", 55555);
        assert_eq!((target.port, target.host_id), (45555, None));
        // Nothing known at all.
        let target = sftp_target(&HostList::default(), &rules(), "box.example.com", 5900);
        assert_eq!(target.port, DEFAULT_SFTP_PORT);
        assert!(target.account.is_none());
    }

    #[test]
    fn sftp_to_vnc_resolution() {
        let mut nas = HostProfile::new("NAS", "nas.example.com", 5901);
        nas.sftp_port = Some(2200);
        let hosts = HostList::from_hosts(vec![
            nas,
            HostProfile::new("Dev", "relay.example.com", 51234),
        ]);
        let endpoint = |host: &str, port| sftp_ui::Endpoint {
            host: host.into(),
            port,
            username: "u".into(),
            host_id: None,
        };
        let rules = rules();
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint("nas.example.com", 2200)),
            ("nas.example.com".into(), 5901)
        );
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint("relay.example.com", 41234)),
            ("relay.example.com".into(), 51234)
        );
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint("relay.example.com", 47777)),
            ("relay.example.com".into(), 57777)
        );
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint("other.example.com", 22)),
            ("other.example.com".into(), DEFAULT_VNC_PORT)
        );
    }

    fn endpoint(host_id: Option<u64>, port: u16) -> sftp_ui::Endpoint {
        sftp_ui::Endpoint {
            host: "box.example.com".into(),
            port,
            username: "u".into(),
            host_id,
        }
    }

    #[test]
    fn sftp_to_vnc_prefers_the_associated_host() {
        // Two devices on one name, both reaching SFTP port 22.
        let hosts = HostList::from_hosts(vec![
            HostProfile::new("First", "box.example.com", 5900),
            HostProfile::new("Second", "box.example.com", 5901),
        ]);
        let second = hosts.get("Second").unwrap().id;
        let rules = Rules::default();
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint(Some(second), 22)).1,
            5901
        );
        // Without, or with a stale association: the endpoint lookup.
        assert_eq!(vnc_endpoint(&hosts, &rules, &endpoint(None, 22)).1, 5900);
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint(Some(999), 22)).1,
            5900
        );
        // An associated host that does not reach this port is not used.
        assert_eq!(
            vnc_endpoint(&hosts, &rules, &endpoint(Some(second), 2222)).1,
            DEFAULT_VNC_PORT
        );
    }

    #[test]
    fn sftp_to_vnc_follows_the_association_through_a_host_name_change() {
        let mut second = HostProfile::new("Second", "box.example.com", 5901);
        second.accounts.push(account("alice"));
        let mut hosts = HostList::from_hosts(vec![
            HostProfile::new("First", "box.example.com", 5900),
            second,
        ]);
        // A tab connected through "Second" holds its id.
        let tab = endpoint(Some(hosts.get("Second").unwrap().id), 22);
        // "Second" is overwritten with another box; its SFTP part is kept as
        // "Second (2)" under the same id.
        assert_eq!(
            hosts.save_vnc("Second", "new.example.com", 5902).as_deref(),
            Some("Second (2)")
        );
        assert_eq!(
            vnc_endpoint(&hosts, &Rules::default(), &tab),
            ("box.example.com".into(), 5901)
        );
    }

    #[test]
    fn sftp_only_hosts_use_the_rules_for_vnc() {
        let mut hosts = HostList::default();
        let id = hosts.save_sftp(None, "relay.example.com", 41234, account("u"), &rules());
        assert!(!hosts.get_id(id).unwrap().vnc_saved);
        let tab = sftp_ui::Endpoint {
            host: "relay.example.com".into(),
            port: 41234,
            username: "u".into(),
            host_id: Some(id),
        };
        assert_eq!(
            vnc_endpoint(&hosts, &rules(), &tab),
            ("relay.example.com".into(), 51234)
        );
        // Without rules: 5900, not the port guessed when it was created.
        let mut hosts = HostList::default();
        let id = hosts.save_sftp(None, "box.example.com", 22, account("u"), &Rules::default());
        assert_eq!(
            vnc_endpoint(&hosts, &Rules::default(), &endpoint(Some(id), 22)),
            ("box.example.com".into(), DEFAULT_VNC_PORT)
        );
    }

    #[test]
    fn vnc_to_sftp_carries_all_rule_accounts_of_the_vnc_endpoint() {
        // The first rule offers accounts for any VNC port but no SFTP port
        // mapping; the second maps the port. An SFTP-port lookup would
        // skip the first rule's accounts.
        let rules = Rules::parse(
            r#"
[[rule]]
name = "Accounts"
hosts = ["relay.example.com"]
sftp_port = "4####"
[[rule.account]]
username = "tech"
[[rule.account]]
username = "admin"

[[rule]]
name = "Ports"
hosts = ["relay.example.com"]
vnc_port = "5####"
sftp_port = 2222
[[rule.account]]
username = "other"
"#,
        )
        .unwrap();
        let target = sftp_target(&HostList::default(), &rules, "relay.example.com", 51234);
        assert_eq!(target.port, 2222);
        assert_eq!(target.account.unwrap().username, "tech");
        // The SFTP form asks the rules by the VNC port switched from.
        assert_eq!(target.source, Some(Port::Vnc(51234)));
        let offered = rule_accounts(&rules, "relay.example.com", Port::Vnc(51234));
        let names: Vec<_> = offered.iter().map(|a| a.username.as_str()).collect();
        assert_eq!(names, ["tech", "admin"]);
        assert_eq!(
            rule_accounts(&rules, "relay.example.com", Port::Sftp(2222))[0].username,
            "other"
        );
    }

    #[test]
    fn a_modules_problem_is_shown_beside_the_rules_status_not_instead_of_it() {
        let hosts = ("Hosts not loaded: no such host".to_string(), true);
        let imported = ("Imported 2 rule(s).".to_string(), false);
        let note = "Modules not loaded: modules.toml: bad";

        assert_eq!(shown_status(None, None), None);
        assert_eq!(shown_status(Some(&imported), None), Some(imported.clone()));
        assert_eq!(shown_status(None, Some(note)), Some((note.to_string(), true)));
        let (both, error) = shown_status(Some(&hosts), Some(note)).unwrap();
        assert!(error && both.contains(&hosts.0) && both.contains(note), "{both}");
        // With the modules problem gone, the hosts warning is still there.
        assert_eq!(shown_status(Some(&hosts), None), Some(hosts.clone()));
        // A modules problem makes an error of the line it is added to.
        assert!(shown_status(Some(&imported), Some(note)).unwrap().1);
    }

    #[test]
    fn broken_rules_file_means_no_rules_and_an_error() {
        let dir =
            std::env::temp_dir().join(format!("optivnc-desktop-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(RULES_FILE);
        std::fs::write(&path, "[[rule]]\nname = \"A\"\nhosts = []\n").unwrap();
        let (rules, status) = load_rules(Some(&path));
        assert!(rules.is_empty());
        assert!(status.is_some_and(|(message, error)| error && message.contains("hosts is empty")));
        let (rules, status) = load_rules(Some(&dir.join("missing.toml")));
        assert!(rules.is_empty() && status.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_that_cannot_be_used_is_reported_instead_of_connecting_to_the_last_host() {
        crate::test_passwords::install();
        // Accepts and says nothing, so that connecting to it takes a while.
        let last = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = last.local_addr().unwrap().port().to_string();
        let mut settings = crate::settings_file::tests::Memory::default();
        eframe::set_value(&mut settings, "host", &"127.0.0.1".to_string());
        eframe::set_value(&mut settings, "port", &port);
        eframe::set_value(&mut settings, "auto_connect", &true);
        keyring::Entry::new("optivnc", &format!("127.0.0.1:{port}"))
            .unwrap()
            .set_password("pw")
            .unwrap();
        for launch in [None, Some(super::super::launch_for("vnc://user:secret@"))] {
            let broken = launch.is_some();
            let ctx = egui::Context::default();
            let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
            cc.storage = Some(&settings);
            let mut app = DesktopApp::new(&cc, launch, None, None);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest());
            });
            output.textures_delta.clear();
            assert_eq!(app.vnc.window_title().starts_with("Connecting"), !broken);
            let shown = format!("{:?}", output.shapes);
            assert_eq!(shown.contains("Not a usable vnc:// link: vnc://user@"), broken);
            assert!(!shown.contains("secret"));
        }
    }

    /// During a session the bar with the message is rolled up.
    #[test]
    fn a_broken_link_handed_over_rolls_the_bars_down_for_a_while() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = DesktopApp::new(&cc, None, None, None);
        app.handed_over(&ctx, "");
        assert_eq!(app.bars_open_until, 0.0);
        app.handed_over(&ctx, "vnc://user@");
        assert!(app.rules_status.as_ref().unwrap().0.contains("Not a usable"));
        assert!(app.bars_open_until > ctx.input(|input| input.time) + BARS_LINGER);
    }
}
