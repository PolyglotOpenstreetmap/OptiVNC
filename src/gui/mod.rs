pub mod app;
mod desktop;
#[cfg(feature = "macros")]
pub mod flow_graph;
pub mod overlay;
pub mod session_windows;
mod sftp_ui;

pub use app::OptiVncApp;
pub use desktop::{modules_path, rules_path};

/// Optional connection settings supplied at launch (e.g. from a `.vnc` file).
#[derive(Debug, Clone)]
pub struct InitialSettings {
    pub host: String,
    pub port: u16,
    pub password: Option<String>,
    /// If `true` the app will connect immediately without waiting for the user
    /// to click the Connect button.
    pub auto_connect: bool,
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

pub fn run(launch: Option<Launch>) -> anyhow::Result<()> {
    crate::keyring_pins::install();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OptiVNC")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| Ok(Box::new(desktop::DesktopApp::new(cc, launch)))),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))
}
