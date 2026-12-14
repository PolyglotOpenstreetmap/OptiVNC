use clap::{Parser, Subcommand};
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use optivnc::automation::VncSession;
#[cfg(feature = "macros")]
use optivnc::macro_engine::Macro;
use optivnc::vnc::TlsPolicy;
use optivnc::{gui, vnc_file};

// ── CLI definition ────────────────────────────────────────────────────────────

#[derive(Parser)]
#[command(
    name = "optivnc",
    about = "VNC automation tool  —  run without a subcommand to open the GUI"
)]
struct Cli {
    /// VNC server hostname or IP
    #[arg(short = 'H', long, default_value = "localhost")]
    host: String,

    /// VNC port
    #[arg(short, long, default_value_t = 5900)]
    port: u16,

    /// VNC password (leave empty for no-auth servers)
    #[arg(short = 'P', long)]
    password: Option<String>,

    /// Encryption: `require` (default) connects over TLS only; `prefer` falls
    /// back to unencrypted; `off` connects without TLS unless the server only
    /// offers it
    #[arg(long, value_enum, default_value_t = TlsArg::Require)]
    tls: TlsArg,

    /// Reconnection attempts on failure (exponential backoff)
    #[arg(short, long, default_value_t = 3)]
    retries: u32,

    /// Open the GUI on a `.vnc` configuration file, a `vnc://host[:port]`
    /// link or an `sftp://[user@]host[:port][/folder]` link (used by the
    /// file and link associations). Links carry no password.
    #[arg(value_name = "TARGET")]
    target: Option<String>,

    /// Make this program open `.vnc` files and `vnc://` and `sftp://` links
    /// for the current user, then exit
    #[cfg(target_os = "windows")]
    #[arg(long)]
    register: bool,

    /// Subcommand — omit to launch the GUI
    #[command(subcommand)]
    command: Option<CliCommand>,
}

/// Command-line spelling of [`TlsPolicy`].
#[derive(Clone, Copy, clap::ValueEnum)]
enum TlsArg {
    Off,
    Prefer,
    Require,
}

impl From<TlsArg> for TlsPolicy {
    fn from(arg: TlsArg) -> Self {
        match arg {
            TlsArg::Off => TlsPolicy::Off,
            TlsArg::Prefer => TlsPolicy::Prefer,
            TlsArg::Require => TlsPolicy::Require,
        }
    }
}

/// What the GUI starts on for the command-line `target`. `Err` when it
/// names a link or file that cannot be used.
fn launch_for(target: &str) -> Result<gui::Launch, String> {
    let scheme = target.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase());
    match scheme.as_deref() {
        Some("sftp") => optivnc::launch::parse_sftp_url(target)
            .map(gui::Launch::Sftp)
            .ok_or_else(|| format!("Not a usable sftp:// link: {target}")),
        Some("vnc") => optivnc::launch::parse_vnc_url(target)
            .map(|link| {
                gui::Launch::Vnc(gui::InitialSettings {
                    host: link.host,
                    port: link.port.unwrap_or(optivnc::hosts::DEFAULT_VNC_PORT),
                    password: None,
                    auto_connect: true,
                })
            })
            .ok_or_else(|| format!("Not a usable vnc:// link: {target}")),
        _ => {
            let content = std::fs::read_to_string(target)
                .map_err(|e| format!("Cannot read {target}: {e}"))?;
            let cfg = vnc_file::parse_vnc_file(&content)
                .ok_or_else(|| format!("{target} is not a .vnc file"))?;
            Ok(gui::Launch::Vnc(gui::InitialSettings {
                host: cfg.host,
                port: cfg.port,
                password: cfg.password,
                auto_connect: true, // opened on purpose → connect immediately
            }))
        }
    }
}

#[derive(Subcommand)]
enum CliCommand {
    /// Print server info
    Info,
    /// Capture a screenshot
    Screenshot {
        #[arg(default_value = "screenshot.png")]
        output: String,
    },
    /// Play a macro JSON file
    #[cfg(feature = "macros")]
    Play { file: String },
    /// Send a mouse click
    Click { x: u16, y: u16 },
    /// Type text
    Type { text: String },
}

// ── Entry point ───────────────────────────────────────────────────────────────

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("optivnc=info,optivnc_core=info")),
        )
        .init();

    optivnc::keyring_pins::install();

    let cli = Cli::parse();

    match cli.command {
        // ── GUI mode (default) ────────────────────────────────────────────────
        None => {
            #[cfg(target_os = "windows")]
            if cli.register {
                optivnc::launch::register_associations().map_err(anyhow::Error::msg)?;
                println!("Registered .vnc files and vnc:// and sftp:// links.");
                return Ok(());
            }
            // A .vnc file or a link (e.g. from a double-click or another
            // program): start on it. One that cannot be used is reported and
            // the GUI opens as usual.
            let launch = cli.target.and_then(|target| {
                launch_for(&target).map_err(|error| eprintln!("{error}")).ok()
            });
            gui::run(launch)
        }

        // ── Headless / scripting mode ─────────────────────────────────────────
        Some(cmd) => {
            // `play` belongs to the macro module, which is off unless the
            // user's modules file turns it on.
            #[cfg(feature = "macros")]
            if matches!(cmd, CliCommand::Play { .. }) {
                let path = gui::modules_path();
                let modules = match &path {
                    Some(path) => optivnc::modules::Modules::load(path)
                        .map_err(|error| anyhow::anyhow!(error))?,
                    None => Default::default(),
                };
                if !modules.macros_active() {
                    let file = path.map_or_else(
                        || optivnc::modules::MODULES_FILE.to_string(),
                        |path| path.display().to_string(),
                    );
                    anyhow::bail!("Macros are off. Turn them on with `macros = true` in {file}.");
                }
            }
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(run_cli(
                cli.host,
                cli.port,
                cli.password,
                cli.tls.into(),
                cli.retries,
                cmd,
            ))
        }
    }
}

// ── CLI runner (async) ────────────────────────────────────────────────────────

async fn run_cli(
    host: String,
    port: u16,
    password: Option<String>,
    tls: TlsPolicy,
    retries: u32,
    cmd: CliCommand,
) -> anyhow::Result<()> {
    let mut session = connect_with_retry(&host, port, password.as_deref(), tls, retries).await?;

    match cmd {
        CliCommand::Info => {
            println!("Name      : {}", session.name());
            println!("Resolution: {}×{}", session.width(), session.height());
        }
        CliCommand::Screenshot { output } => {
            session.save_screenshot(&output).await?;
            println!("Saved {output}");
        }
        #[cfg(feature = "macros")]
        CliCommand::Play { file } => {
            let m = Macro::load(&file)?;
            println!("Playing macro: {}", m.name);
            session.play_macro(&m).await?;
            println!("Done");
        }
        CliCommand::Click { x, y } => {
            session.click(x, y).await?;
            println!("Clicked ({x},{y})");
        }
        CliCommand::Type { text } => {
            session.type_text(&text).await?;
            println!("Typed");
        }
    }
    Ok(())
}

/// Connect with exponential backoff.
async fn connect_with_retry(
    host: &str,
    port: u16,
    password: Option<&str>,
    tls: TlsPolicy,
    retries: u32,
) -> anyhow::Result<VncSession> {
    let mut last_err: anyhow::Error = anyhow::anyhow!("no attempts made");
    for attempt in 0..=retries {
        if attempt > 0 {
            let ms = 500u64 * (1u64 << (attempt - 1).min(4));
            eprintln!("Retry {attempt}/{retries} — waiting {ms} ms…");
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        match VncSession::connect_with_policy(host, port, password, tls).await {
            Ok(s) => return Ok(s),
            Err(e) => {
                eprintln!("Connection failed: {e}");
                last_err = e.into();
            }
        }
    }
    Err(last_err)
}
