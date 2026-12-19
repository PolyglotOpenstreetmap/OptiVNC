use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Duration;
use tracing::{info, warn};

use crate::input::keysym;
#[cfg(feature = "macros")]
use crate::macro_engine::{MacroStep, Sub};
pub use crate::vnc::client::TlsPolicy;
use crate::vnc::client::VncClient;

#[cfg(feature = "macros")]
pub(crate) mod playback;

// ── Commands: UI → VNC thread ────────────────────────────────────────────────

#[derive(Debug)]
pub enum VncCommand {
    Connect {
        /// Id echoed back in `BridgeEvent::Connected` so the UI can tell
        /// which attempt a confirmation belongs to.
        attempt: u64,
        host: String,
        port: u16,
        password: Option<String>,
        tls: TlsPolicy,
    },
    Disconnect,
    Pointer {
        x: u16,
        y: u16,
        buttons: u8,
    },
    Key {
        keysym: u32,
        down: bool,
    },
    TypeText {
        text: String,
    },
    FullRefresh,
    /// Execute a macro; results come back as PlaybackStep / PlaybackDone / PlaybackStopped / PlaybackPaused
    #[cfg(feature = "macros")]
    PlayMacro {
        steps: Vec<MacroStep>,
        subs: Vec<Sub>,
        scale_x: f32,
        scale_y: f32,
        /// Set by the UI to drop what is left of the macro, also when
        /// the macro has not started yet.
        stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
    },
    /// Abort a running or paused macro immediately
    #[cfg(feature = "macros")]
    PlayStop,
    /// Pause after the current step finishes
    #[cfg(feature = "macros")]
    PlayPause,
    /// Resume from a paused state
    #[cfg(feature = "macros")]
    PlayResume,
    /// Skip the step that caused a pause and move to the next one
    #[cfg(feature = "macros")]
    PlaySkip,
}

// ── Events: VNC thread → UI ──────────────────────────────────────────────────

#[derive(Debug)]
pub enum BridgeEvent {
    Connected {
        width: u16,
        height: u16,
        name: String,
        /// The session runs inside a TLS (VeNCrypt) tunnel.
        encrypted: bool,
        /// Id of the Connect command this answers (see `VncCommand::Connect`).
        attempt: u64,
    },
    /// The server's TLS certificate differs from the pinned one. The
    /// connection was refused; the UI may ask the user to trust the new one.
    CertificateChanged {
        host: String,
        port: u16,
        stored: String,
        presented: String,
    },
    Disconnected,
    /// New RGBA framebuffer snapshot
    Frame {
        data: Vec<u8>,
        width: u16,
        height: u16,
    },
    /// The remote pushed new clipboard text (ServerCutText).
    Clipboard(String),
    #[cfg(feature = "macros")]
    PlaybackStep {
        index: usize,
        total: usize,
        label: String,
    },
    #[cfg(feature = "macros")]
    PlaybackDone,
    /// The macro was cancelled (the user stopped it, or macros were switched
    /// off) and the rest of it was dropped. Not a completion, not a failure.
    #[cfg(feature = "macros")]
    PlaybackStopped,
    /// A step failed *or* the user manually paused.  Execution is now waiting
    /// for PlayResume / PlaySkip / PlayStop.
    #[cfg(feature = "macros")]
    PlaybackPaused {
        step: usize,
        reason: String,
    },
    #[cfg(feature = "macros")]
    PlaybackFailed {
        step: usize,
        reason: String,
    },
    Error(String),
}

// ── Public handle ────────────────────────────────────────────────────────────

pub struct Bridge {
    pub cmd_tx: SyncSender<VncCommand>,
    pub event_rx: Receiver<BridgeEvent>,
}

impl Bridge {
    /// Spawn the background tokio thread and return the two-way handle.
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<VncCommand>(128);
        let (event_tx, event_rx) = mpsc::channel::<BridgeEvent>();

        std::thread::Builder::new()
            .name("vnc-bridge".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                rt.block_on(bridge_loop(cmd_rx, event_tx));
            })
            .expect("spawn bridge thread");

        Bridge { cmd_tx, event_rx }
    }
}

// ── Bridge loop (runs inside tokio runtime) ──────────────────────────────────

async fn bridge_loop(mut cmd_rx: mpsc::Receiver<VncCommand>, event_tx: mpsc::Sender<BridgeEvent>) {
    use std::sync::mpsc::TryRecvError;

    let mut client: Option<VncClient> = None;
    // RFB flow control: is an incremental FramebufferUpdateRequest still waiting
    // for its response? We keep at most one in flight (see `maybe_request`).
    let mut awaiting = false;

    loop {
        // Drain all pending commands before polling the framebuffer
        let mut handled_any = false;
        loop {
            let cmd = match cmd_rx.try_recv() {
                Ok(cmd) => cmd,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    info!("Bridge: UI disconnected, shutting down");
                    return;
                }
            };
            handle_command(cmd, &mut client, &event_tx, &mut cmd_rx).await;
            handled_any = true;
        }
        // A command may have (re)connected, forced a full refresh, or sent input
        // that changes the screen. Clear the in-flight flag so the next loop issues
        // a fresh request and fetches the result promptly instead of waiting out a
        // request that belonged to the previous connection / screen state.
        if handled_any {
            awaiting = false;
        }

        // Mirror any clipboard text the remote pushed into the UI.
        if let Some(c) = &client {
            if let Some(text) = c.take_server_clip() {
                let _ = event_tx.send(BridgeEvent::Clipboard(text));
            }
        }

        // Poll for a framebuffer update, keeping only ONE request outstanding.
        if let Some(c) = &client {
            if !c.is_connected() {
                // Reader task exited — the TCP connection is broken.
                warn!("VNC reader task exited; treating connection as lost");
                let _ = event_tx.send(BridgeEvent::Disconnected);
                client = None;
            } else if let Err(e) = maybe_request(c, &mut awaiting).await {
                // A write timeout here means the connection is stalled dead,
                // not just slow — surface it instead of retrying forever
                // (which would just repeat the same stall on every loop).
                warn!("VNC update request failed, treating connection as lost: {e}");
                let _ = event_tx.send(BridgeEvent::Error(format!("Connection lost: {e}")));
                let _ = event_tx.send(BridgeEvent::Disconnected);
                client = None;
            } else if c.wait_for_update(16).await.is_ok() {
                // Response arrived — the pipeline is clear for the next request.
                awaiting = false;
                let fb = c.framebuffer.read().await;
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb.data.clone(),
                    width: fb.width,
                    height: fb.height,
                });
            }
            // On a wait timeout we deliberately leave `awaiting == true`: the
            // request is still pending server-side and will be answered as soon
            // as the screen changes. Re-firing it every 16 ms would flood a slow
            // embedded VNC server, whose queued-request backlog is exactly what
            // surfaces as multi-second input lag.
        } else {
            awaiting = false;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// Send one incremental FramebufferUpdateRequest, but only if none is already
/// outstanding. The RFB model is request→response: the next request goes out
/// after the server's FramebufferUpdate arrives. Firing a fresh request on every
/// loop iteration (~60/s) before the previous one is answered floods slow
/// embedded VNC servers, which queue the requests; draining that backlog takes
/// seconds and shows up as variable multi-second input lag. `awaiting` is cleared
/// by the caller once a response is received.
async fn maybe_request(c: &VncClient, awaiting: &mut bool) -> crate::error::Result<()> {
    if *awaiting {
        return Ok(());
    }
    c.request_update(true).await?;
    *awaiting = true;
    Ok(())
}

async fn handle_command(
    cmd: VncCommand,
    client: &mut Option<VncClient>,
    event_tx: &mpsc::Sender<BridgeEvent>,
    // Only macro playback reads further commands from inside a command.
    #[cfg_attr(not(feature = "macros"), allow(unused_variables))]
    cmd_rx: &mut mpsc::Receiver<VncCommand>,
) {
    match cmd {
        VncCommand::Connect {
            attempt,
            host,
            port,
            password,
            tls,
        } => {
            *client = None; // drop old connection first
            crate::keyring_pins::install();
            info!("Connecting to {host}:{port} (TLS policy {tls:?})");
            match VncClient::connect_with_policy(&host, port, password.as_deref(), tls).await {
                Ok(c) => {
                    let w = c.server_info.width;
                    let h = c.server_info.height;
                    let name = c.server_info.name.clone();
                    let encrypted = c.encrypted;
                    c.request_update(false).await.ok();
                    // Wait for initial full frame
                    c.wait_for_update(10_000).await.ok();
                    {
                        let fb = c.framebuffer.read().await;
                        let _ = event_tx.send(BridgeEvent::Frame {
                            data: fb.data.clone(),
                            width: fb.width,
                            height: fb.height,
                        });
                    }
                    let _ = event_tx.send(BridgeEvent::Connected {
                        width: w,
                        height: h,
                        name,
                        encrypted,
                        attempt,
                    });
                    *client = Some(c);
                }
                Err(crate::error::VncError::CertificateChanged {
                    stored, presented, ..
                }) => {
                    let _ = event_tx.send(BridgeEvent::CertificateChanged {
                        host,
                        port,
                        stored,
                        presented,
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(BridgeEvent::Error(e.to_string()));
                }
            }
        }

        VncCommand::Disconnect => {
            *client = None;
            let _ = event_tx.send(BridgeEvent::Disconnected);
        }

        VncCommand::Pointer { x, y, buttons } => {
            if let Some(c) = client {
                if let Err(e) = c.send_pointer(x, y, buttons).await {
                    warn!("VNC pointer send failed, treating connection as lost: {e}");
                    *client = None;
                    let _ = event_tx.send(BridgeEvent::Error(format!("Connection lost: {e}")));
                    let _ = event_tx.send(BridgeEvent::Disconnected);
                }
            }
        }

        VncCommand::Key { keysym, down } => {
            if let Some(c) = client {
                if let Err(e) = c.send_key(keysym, down).await {
                    warn!("VNC key send failed, treating connection as lost: {e}");
                    *client = None;
                    let _ = event_tx.send(BridgeEvent::Error(format!("Connection lost: {e}")));
                    let _ = event_tx.send(BridgeEvent::Disconnected);
                }
            }
        }

        VncCommand::TypeText { text } => {
            if let Some(c) = client {
                for ch in text.chars() {
                    let sym = keysym::from_char(ch);
                    if ch.is_ascii_uppercase() {
                        // Hold Shift and send the uppercase keysym itself (XK_A,
                        // not XK_a). Embedded RFB servers map a keysym straight to
                        // a glyph, so the lowercase keysym + a separate Shift keysym
                        // just produces lowercase.
                        c.send_key(keysym::SHIFT_L, true).await.ok();
                        c.send_key(sym, true).await.ok();
                        c.send_key(sym, false).await.ok();
                        c.send_key(keysym::SHIFT_L, false).await.ok();
                    } else {
                        c.send_key(sym, true).await.ok();
                        c.send_key(sym, false).await.ok();
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            }
        }

        VncCommand::FullRefresh => {
            if let Some(c) = client {
                c.request_update(false).await.ok();
            }
        }

        #[cfg(feature = "macros")]
        VncCommand::PlayMacro {
            steps,
            subs,
            scale_x,
            scale_y,
            stopped,
        } => {
            let playback =
                playback::execute_macro(steps, subs, scale_x, scale_y, client, event_tx, cmd_rx);
            playback::stoppable(stopped, playback).await;
        }
        // These arrive only while not playing — safe to ignore here
        #[cfg(feature = "macros")]
        VncCommand::PlayStop
        | VncCommand::PlayPause
        | VncCommand::PlayResume
        | VncCommand::PlaySkip => {}
    }
}
