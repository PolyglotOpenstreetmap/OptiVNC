pub mod app;
mod desktop;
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

/// eframe app id: names the settings folder (and with it `rules.toml`).
pub(crate) const APP_ID: &str = "OptiVNC";

/// What the GUI starts on for the command-line `target`. `Err` when it
/// names a link or file that cannot be used.
pub fn launch_for(target: &str) -> Result<Launch, String> {
    let scheme = target.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase());
    match scheme.as_deref() {
        Some("sftp") => crate::launch::parse_sftp_url(target)
            .map(Launch::Sftp)
            .ok_or_else(|| format!("Not a usable sftp:// link: {target}")),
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
            .ok_or_else(|| format!("Not a usable vnc:// link: {target}")),
        _ => {
            let content = std::fs::read_to_string(target)
                .map_err(|e| format!("Cannot read {target}: {e}"))?;
            let cfg = crate::vnc_file::parse_vnc_file(&content)
                .ok_or_else(|| format!("{target} is not a .vnc file"))?;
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

/// The window icon (title bar, taskbar, dock).
fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icons/PNG/OptiVNC-256.png"))
        .unwrap_or_default()
}

/// The folder eframe keeps OptiVNC's settings in.
pub fn settings_folder() -> Option<std::path::PathBuf> {
    eframe::storage_dir(APP_ID)
}

/// Show the GUI, started on `launch`. With an `inbox` this is the one
/// process for all windows and opens what later copies hand over.
pub fn run(
    launch: Option<Launch>,
    inbox: Option<crate::single_instance::Inbox>,
) -> anyhow::Result<()> {
    crate::keyring_pins::install();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OptiVNC")
            .with_icon(app_icon())
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| Ok(Box::new(desktop::DesktopApp::new(cc, launch, inbox)))),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))
}
