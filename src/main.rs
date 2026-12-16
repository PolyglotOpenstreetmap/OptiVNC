use clap::{Parser, Subcommand};
use std::time::Duration;
use tracing_subscriber::EnvFilter;
use optivnc::automation::VncSession;
#[cfg(feature = "macros")]
use optivnc::macro_engine::Macro;
use optivnc::vnc::TlsPolicy;
use optivnc::gui;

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

    /// Start a separate copy instead of handing the target to the OptiVNC
    /// that is already running
    #[arg(long)]
    new_instance: bool,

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
    /// Serve the Model Context Protocol on standard input and output, for
    /// an AI assistant. Off unless modules.toml has `[mcp] enabled = true`
    Mcp,
}

// ── Entry point ───────────────────────────────────────────────────────────────

fn main() -> anyhow::Result<()> {
    // Logs go to standard error: standard output carries results, and for
    // `mcp` nothing but protocol messages.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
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
            let target = cli
                .target
                .map(|target| optivnc::single_instance::portable_target(&target));
            let launch = target.as_deref().and_then(|target| {
                gui::launch_for(target).map_err(|error| eprintln!("{error}")).ok()
            });
            // One process for all windows: a copy already running takes the
            // target and this one ends (see `single_instance`).
            let inbox = match gui::settings_folder().filter(|_| !cli.new_instance) {
                Some(folder) => {
                    // A link is written back from what was parsed: a
                    // password in it is never passed on.
                    let handed = match (&launch, target.as_deref()) {
                        (Some(launch), Some(target)) => launch.handover_target(target),
                        _ => String::new(),
                    };
                    match optivnc::single_instance::claim(&folder, &handed) {
                        optivnc::single_instance::Claim::Primary(inbox) => Some(inbox),
                        optivnc::single_instance::Claim::HandedOver => return Ok(()),
                        optivnc::single_instance::Claim::Alone => None,
                    }
                }
                None => None,
            };
            gui::run(launch, inbox)
        }

        // ── MCP server for an AI assistant ────────────────────────────────────
        Some(CliCommand::Mcp) => {
            let folder = gui::settings_folder()
                .ok_or_else(|| anyhow::anyhow!("This system has no settings folder."))?;
            let file = folder.join(optivnc::modules::MODULES_FILE);
            let modules =
                optivnc::modules::Modules::load(&file).map_err(|error| anyhow::anyhow!(error))?;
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
            let server = {
                let keep = allowed
                    .keep_connected
                    .map_or(optivnc::mcp::KEEP_CONNECTED, std::time::Duration::from_secs);
                optivnc::mcp::Server::new(optivnc::mcp::Saved::new(folder)?.keeping(keep), allowed)
            };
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
        CliCommand::Mcp => unreachable!("handled before connecting"),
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
