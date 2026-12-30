// A GUI program on Windows: starting it opens no console window. Command-line
// output still reaches a terminal it was run from (see `attach_parent_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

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
    version,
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

    /// Trust the server certificate with this fingerprint, as printed when a
    /// connection is refused because the certificate changed or because the
    /// saved one cannot be read
    #[arg(long, value_name = "FINGERPRINT")]
    trust_certificate: Option<String>,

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

/// Print to the terminal this was run from, if any.
///
/// A Windows GUI program gets no console of its own, so without this
/// `--help`, `info`, errors and logs would go nowhere when run from a
/// terminal. Skipped when standard output or error already lead somewhere
/// (a pipe or a file, as an AI client gives `mcp`), so those are left alone.
/// Double-clicked or started from a link, there is no parent console and
/// nothing happens. Output from a terminal may land after its next prompt:
/// the terminal does not wait for a GUI program to finish.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    let leads_somewhere = |which| {
        // SAFETY: plain query of this process's standard handle.
        let handle = unsafe { GetStdHandle(which) };
        !handle.is_null() && handle != INVALID_HANDLE_VALUE
    };
    if leads_somewhere(STD_OUTPUT_HANDLE) || leads_somewhere(STD_ERROR_HANDLE) {
        return;
    }
    // SAFETY: fails harmlessly when the parent has no console.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    attach_parent_console();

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
            optivnc::mcp::run(Vec::new())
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
            if let Some(fingerprint) = &cli.trust_certificate {
                optivnc::keyring_pins::install();
                optivnc::vnc::vencrypt::pin_certificate(&cli.host, cli.port, fingerprint);
            }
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
            // Trying again does not help; the user has to decide.
            Err(ref e @ optivnc::error::VncError::CertificateChanged { ref presented, .. }) => {
                anyhow::bail!(
                    "{e}\nIf this is the right server, add: --trust-certificate \"{presented}\""
                );
            }
            // It stays refused, and servers lock out who keeps trying.
            Err(e @ optivnc::error::VncError::AuthFailed(_)) => return Err(e.into()),
            Err(e) => {
                eprintln!("Connection failed: {e}");
                last_err = e.into();
            }
        }
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn a_refused_password_is_sent_once() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let logins = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let seen = logins.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                s.write_all(b"RFB 003.008\n").await.unwrap();
                s.read_exact(&mut [0; 12]).await.unwrap();
                s.write_all(&[1, 2]).await.unwrap();
                assert_eq!(s.read_u8().await.unwrap(), 2);
                s.write_all(&[0; 16]).await.unwrap();
                s.read_exact(&mut [0; 16]).await.unwrap();
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                s.write_all(&[0, 0, 0, 1, 0, 0, 0, 2, b'n', b'o']).await.unwrap();
            }
        });
        let result = connect_with_retry("127.0.0.1", port, Some("wrong"), TlsPolicy::Off, 1).await;
        assert!(result.is_err());
        assert_eq!(logins.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// Says why instead of offering a login, before any password is sent.
    #[tokio::test]
    async fn a_busy_server_is_tried_again() {
        for version in [b"RFB 003.008\n", b"RFB 003.003\n"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                for _ in 0..2 {
                    let (mut s, _) = listener.accept().await.unwrap();
                    s.write_all(version).await.unwrap();
                    s.read_exact(&mut [0; 12]).await.unwrap();
                    let none: &[u8] = if version[10] == b'8' { &[0] } else { &[0; 4] };
                    s.write_all(none).await.unwrap();
                    s.write_all(&[0, 0, 0, 4, b'b', b'u', b's', b'y']).await.unwrap();
                }
            });
            let result = connect_with_retry("127.0.0.1", port, Some("pw"), TlsPolicy::Off, 1).await;
            assert!(result.err().unwrap().to_string().contains("busy"));
            let twice = tokio::time::timeout(Duration::from_secs(5), server).await;
            twice.expect("was not tried again").unwrap();
        }
    }
}
