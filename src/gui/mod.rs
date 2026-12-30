pub mod app;
mod clipboard_keys;
mod desktop;
mod host_cards;
#[cfg(feature = "macros")]
pub mod flow_graph;
pub mod overlay;
pub mod session_windows;
mod sftp_ui;

pub use app::OptiVncApp;
pub use desktop::{hosts_path, modules_path, rules_path};

/// Optional connection settings supplied at launch (e.g. from a `.vnc` file).
#[derive(Debug, Clone)]
pub struct InitialSettings {
    pub host: String,
    pub port: u16,
    pub password: Option<String>,
    /// If `true` the app will connect immediately without waiting for the user
    /// to click the Connect button.
    pub auto_connect: bool,
    /// The `.vnc` file the settings came from, if any. Its name can tell
    /// which saved host it belongs to (see `vnc_file_marker` in the rules).
    pub vnc_file: Option<std::path::PathBuf>,
}

/// What the standalone program is started on.
#[derive(Debug, Clone)]
pub enum Launch {
    /// A `.vnc` file or `vnc://` link: the VNC workspace, connecting.
    Vnc(InitialSettings),
    /// An `sftp://` link: the SFTP workspace on that host.
    Sftp(crate::launch::SftpLaunch),
}

impl Launch {
    /// What a copy already running is given to open this: the link written
    /// back from what was parsed (so never with a password), or the `.vnc`
    /// file's path, which is `target`.
    pub fn handover_target(&self, target: &str) -> String {
        match self {
            Launch::Sftp(link) => link.url(),
            Launch::Vnc(initial) if initial.vnc_file.is_none() => crate::launch::VncLaunch {
                host: initial.host.clone(),
                port: Some(initial.port),
            }
            .url(),
            Launch::Vnc(_) => target.to_string(),
        }
    }
}

/// eframe app id: names the settings folder (and with it `rules.toml`).
pub(crate) const APP_ID: &str = "OptiVNC";

/// What the GUI starts on for the command-line `target`. `Err` when it
/// names a link or file that cannot be used.
pub fn launch_for(target: &str) -> Result<Launch, String> {
    let scheme = target.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase());
    match scheme.as_deref() {
        Some("sftp") => crate::launch::parse_sftp_url(target)
            .map(Launch::Sftp)
            .ok_or_else(|| {
                let shown = without_secrets(target);
                format!("Not a usable sftp:// link: {shown}")
            }),
        Some("vnc") => crate::launch::parse_vnc_url(target)
            .map(|link| {
                Launch::Vnc(InitialSettings {
                    host: link.host,
                    port: link.port.unwrap_or(crate::hosts::DEFAULT_VNC_PORT),
                    password: None,
                    auto_connect: true,
                    vnc_file: None,
                })
            })
            .ok_or_else(|| {
                let shown = without_secrets(target);
                format!("Not a usable vnc:// link: {shown}")
            }),
        _ => {
            let cfg = crate::vnc_file::read_vnc_file(std::path::Path::new(target)).map_err(
                |error| match without_secrets(target) {
                    shown if shown == target => error,
                    shown => format!("Not a usable link: {shown}"),
                },
            )?;
            Ok(Launch::Vnc(InitialSettings {
                host: cfg.host,
                port: cfg.port,
                password: cfg.password,
                auto_connect: true, // opened on purpose → connect immediately
                vnc_file: Some(std::path::PathBuf::from(target)),
            }))
        }
    }
}

/// What a copy already running is given when this one was started on
/// `target`, which [`launch_for`] made `launch` of.
pub fn handover_for(target: &str, launch: &Result<Launch, String>) -> String {
    match launch {
        Ok(launch) => launch.handover_target(target),
        Err(_) => {
            let shown = without_secrets(target);
            // Without the password it may lead somewhere else: only its kind
            // is told then.
            match shown.split_once("://") {
                Some((scheme, _)) if launch_for(&shown).is_ok() => format!("{scheme}://"),
                _ => shown,
            }
        }
    }
}

/// `target`, which cannot be used, for messages and for another copy.
fn without_secrets(target: &str) -> String {
    if target.contains("://") {
        // A link can have a password among its parameters, too.
        let shown = crate::launch::without_password(target);
        return shown.split('?').next().unwrap_or_default().to_string();
    }
    // "vnc:user:password@host" is no link, so it was taken for a file.
    let begins = |scheme: &str| {
        target
            .split(['/', '\\'])
            .any(|part| part.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
    };
    match ["vnc:", "sftp:"].into_iter().find(|scheme| begins(scheme)) {
        Some(scheme) => format!("{scheme}//"),
        None => target.to_string(),
    }
}

/// The window icon (title bar, taskbar, dock).
fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icons/PNG/OptiVNC-256.png"))
        .unwrap_or_default()
}

/// The folder eframe keeps OptiVNC's settings in.
pub fn settings_folder() -> Option<std::path::PathBuf> {
    eframe::storage_dir(APP_ID)
}

/// Show the GUI, started on `launch`, or saying why that cannot be used. With an `inbox` this is the one
/// process for all windows and opens what later copies hand over.
pub fn run(
    launch: Option<Result<Launch, String>>,
    inbox: Option<crate::single_instance::Inbox>,
) -> anyhow::Result<()> {
    crate::keyring_pins::install();
    let settings_note = settings_folder().and_then(|folder| crate::settings_file::repair(&folder));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OptiVNC")
            .with_icon(app_icon())
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([640.0, 480.0]),
        clipboard_shortcuts: false, // see `clipboard_keys`
        ..Default::default()
    };
    eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.add_plugin(clipboard_keys::ClipboardKeys::default());
            Ok(Box::new(desktop::DesktopApp::new(cc, launch, inbox, settings_note)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_handed_over_and_reported_without_its_password() {
        let link = "sftp://user:secret@box.example.com:2222/srv";
        let handed = launch_for(link).unwrap().handover_target(link);
        assert_eq!(handed, "sftp://user@box.example.com:2222/srv");
        let link = "vnc://user:secret@box.example.com";
        let handed = launch_for(link).unwrap().handover_target(link);
        assert_eq!(handed, "vnc://box.example.com:5900");
        for broken in ["sftp://user:secret@:22", "vnc://user:secret@"] {
            let error = launch_for(broken).err().unwrap();
            assert!(!error.contains("secret"), "{error}");
        }
    }

    #[test]
    fn a_vnc_file_with_a_windows_code_page_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.vnc");
        std::fs::write(&path, b"[connection]\r\nhost=a.example\r\ntitle=caf\xe9\r\n").unwrap();
        match launch_for(path.to_str().unwrap()) {
            Ok(Launch::Vnc(initial)) => assert_eq!(initial.host, "a.example"),
            other => panic!("{other:?}"),
        }
    }

    /// The copy that is running shows the error: it gets what it cannot use
    /// either, and no password.
    #[test]
    fn what_cannot_be_opened_is_handed_over_and_reported_without_its_password() {
        let gone = std::env::temp_dir().join("optivnc_gone.vnc");
        let gone = gone.to_str().unwrap();
        for (target, handed) in [
            ("vnc://user:secret@", "vnc://user@"),
            ("vnc://box.example.com:99999?VncPassword=secret", "vnc://box.example.com:99999"),
            // What is left without the password would open something else.
            ("sftp://user:secret@box.example.com:99999/a@b", "sftp://"),
            ("http://user:secret@box.example.com", "http://user@box.example.com"),
            // No link, so taken for a file in the current folder.
            ("/home/user/vnc:user:secret@box.example.com", "vnc://"),
            ("/home/user/SFTP:/user:secret@box.example.com", "sftp://"),
            (gone, gone),
        ] {
            let launch = launch_for(target);
            assert_eq!(handover_for(target, &launch), handed);
            let shown = launch_for(handed).unwrap_err();
            for error in [launch.unwrap_err(), shown] {
                assert!(!error.contains("secret"), "{error}");
            }
        }
        assert!(launch_for(gone).unwrap_err().contains(gone));
    }
}
