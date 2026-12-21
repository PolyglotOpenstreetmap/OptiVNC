use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
    /// `Frame` events sent but not yet received; shared with the sender's
    /// [`EventTx`]. Decrement it for every `Frame` taken from `event_rx`
    /// (see [`Bridge::try_event`]).
    pub frames_queued: Arc<AtomicUsize>,
}

impl Bridge {
    /// Spawn the background tokio thread and return the two-way handle.
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<VncCommand>(128);
        let (tx, event_rx) = mpsc::channel::<BridgeEvent>();
        let frames_queued = Arc::new(AtomicUsize::new(0));
        let event_tx = EventTx::new(tx, Arc::clone(&frames_queued));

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

        Bridge {
            cmd_tx,
            event_rx,
            frames_queued,
        }
    }

    /// Next pending event, if any, keeping the queued-frame count in step.
    pub fn try_event(&self) -> Option<BridgeEvent> {
        let evt = self.event_rx.try_recv().ok()?;
        if matches!(evt, BridgeEvent::Frame { .. }) {
            // Saturating: a test-built `Bridge` can see frames nobody counted.
            let _ = self
                .frames_queued
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    Some(n.saturating_sub(1))
                });
        }
        Some(evt)
    }
}

// ── Event sender: VNC thread → UI ────────────────────────────────────────────

/// At most this many `Frame` events wait in the UI's queue at once.
///
/// Each frame is a full copy of the remote screen (~8 MB at 1920×1080). When
/// the window stops repainting — minimised or hidden on some platforms — the
/// UI stops draining its queue, and without a cap every update from the
/// server would pile up in memory, then be decoded and uploaded one by one on
/// restore. Over the cap, only the newest frame is held back (see
/// [`EventTx::flush`]); older ones are dropped, since only the last is shown.
const MAX_QUEUED_FRAMES: usize = 2;

/// Sends [`BridgeEvent`]s to the UI, capping how many frames can queue up.
///
/// Event order is preserved: a held-back frame is sent before any later
/// non-frame event, so the UI never sees, say, a `Disconnected` overtaken by
/// a frame from before it.
pub(crate) struct EventTx {
    tx: mpsc::Sender<BridgeEvent>,
    frames_queued: Arc<AtomicUsize>,
    held_frame: Mutex<Option<BridgeEvent>>,
}

impl EventTx {
    pub(crate) fn new(tx: mpsc::Sender<BridgeEvent>, frames_queued: Arc<AtomicUsize>) -> Self {
        Self {
            tx,
            frames_queued,
            held_frame: Mutex::new(None),
        }
    }

    pub(crate) fn send(&self, evt: BridgeEvent) -> Result<(), SendError<BridgeEvent>> {
        let mut held = self.held_frame.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(evt, BridgeEvent::Frame { .. }) {
            if self.frames_queued.load(Ordering::Acquire) >= MAX_QUEUED_FRAMES {
                // Replaces (drops) any older held frame.
                *held = Some(evt);
                return Ok(());
            }
            // This frame is newer than anything held back.
            *held = None;
            return self.send_frame(evt);
        }
        if let Some(frame) = held.take() {
            self.send_frame(frame)?;
        }
        self.tx.send(evt)
    }

    /// Send the held-back frame, if any, once the UI has room for it. The
    /// bridge loop calls this every iteration, so a held frame waits at most
    /// one loop past the UI catching up.
    pub(crate) fn flush(&self) {
        if self.frames_queued.load(Ordering::Acquire) >= MAX_QUEUED_FRAMES {
            return;
        }
        let mut held = self.held_frame.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(frame) = held.take() {
            let _ = self.send_frame(frame);
        }
    }

    fn send_frame(&self, frame: BridgeEvent) -> Result<(), SendError<BridgeEvent>> {
        self.frames_queued.fetch_add(1, Ordering::AcqRel);
        self.tx.send(frame)
    }
}

// ── Bridge loop (runs inside tokio runtime) ──────────────────────────────────

async fn bridge_loop(mut cmd_rx: mpsc::Receiver<VncCommand>, event_tx: EventTx) {
    use std::sync::mpsc::TryRecvError;

    let mut client: Option<VncClient> = None;
    // RFB flow control: is an incremental FramebufferUpdateRequest still waiting
    // for its response? We keep at most one in flight (see `maybe_request`).
    let mut awaiting = false;
    // When we last wrote anything to the server (see `KEEPALIVE_INTERVAL`).
    let mut last_sent = Instant::now();

    loop {
        // A frame held back while the UI was behind goes out once it catches up.
        event_tx.flush();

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
            last_sent = Instant::now();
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
            } else if let Err(e) = maybe_request(c, &mut awaiting, &mut last_sent).await {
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

/// How long the bridge may go without writing to the server before it sends a
/// keep-alive. While the remote screen is static the server never answers our
/// one outstanding update request, so without this the connection is silent in
/// both directions, and a router, VPN or firewall may drop it as idle. The next
/// keypress then goes into a dead connection and the session appears frozen.
/// Matches `optivnc_core::Session`, which pings every 30 s; this is shorter to
/// stay under the more aggressive NAT idle timeouts.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// Send one incremental FramebufferUpdateRequest, but only if none is already
/// outstanding — or, as a keep-alive, if nothing has been written for
/// `KEEPALIVE_INTERVAL` (one extra request that often is harmless to even a
/// slow server). The RFB model is request→response: the next request goes out
/// after the server's FramebufferUpdate arrives. Firing a fresh request on every
/// loop iteration (~60/s) before the previous one is answered floods slow
/// embedded VNC servers, which queue the requests; draining that backlog takes
/// seconds and shows up as variable multi-second input lag. `awaiting` is cleared
/// by the caller once a response is received.
async fn maybe_request(
    c: &VncClient,
    awaiting: &mut bool,
    last_sent: &mut Instant,
) -> crate::error::Result<()> {
    if *awaiting && last_sent.elapsed() < KEEPALIVE_INTERVAL {
        return Ok(());
    }
    c.request_update(true).await?;
    *awaiting = true;
    *last_sent = Instant::now();
    Ok(())
}

async fn handle_command(
    cmd: VncCommand,
    client: &mut Option<VncClient>,
    event_tx: &EventTx,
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

#[cfg(test)]
mod event_tx_tests {
    use super::*;

    fn frame(tag: u8) -> BridgeEvent {
        BridgeEvent::Frame {
            data: vec![tag],
            width: 1,
            height: 1,
        }
    }

    fn setup() -> (EventTx, Bridge) {
        let (tx, event_rx) = mpsc::channel();
        let (cmd_tx, _cmd_rx) = mpsc::sync_channel(1);
        let frames_queued = Arc::new(AtomicUsize::new(0));
        let event_tx = EventTx::new(tx, Arc::clone(&frames_queued));
        let bridge = Bridge {
            cmd_tx,
            event_rx,
            frames_queued,
        };
        (event_tx, bridge)
    }

    fn drain(bridge: &Bridge) -> Vec<String> {
        std::iter::from_fn(|| bridge.try_event())
            .map(|e| match e {
                BridgeEvent::Frame { data, .. } => format!("Frame {}", data[0]),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn frames_over_the_cap_keep_only_the_newest() {
        let (tx, bridge) = setup();
        for tag in 1..=5 {
            tx.send(frame(tag)).unwrap();
        }
        // Two queued; 3 and 4 were replaced by 5, which waits.
        assert_eq!(bridge.frames_queued.load(Ordering::Acquire), 2);
        assert_eq!(drain(&bridge), ["Frame 1", "Frame 2"]);
        assert_eq!(bridge.frames_queued.load(Ordering::Acquire), 0);
        tx.flush();
        assert_eq!(drain(&bridge), ["Frame 5"]);
        tx.flush();
        assert!(drain(&bridge).is_empty());
    }

    #[test]
    fn a_held_frame_goes_out_before_a_later_event() {
        let (tx, bridge) = setup();
        for tag in 1..=3 {
            tx.send(frame(tag)).unwrap();
        }
        tx.send(BridgeEvent::Disconnected).unwrap();
        assert_eq!(
            drain(&bridge),
            ["Frame 1", "Frame 2", "Frame 3", "Disconnected"]
        );
    }

    #[test]
    fn flush_waits_while_the_ui_is_behind() {
        let (tx, bridge) = setup();
        for tag in 1..=3 {
            tx.send(frame(tag)).unwrap();
        }
        tx.flush();
        assert_eq!(bridge.frames_queued.load(Ordering::Acquire), 2);
        assert_eq!(bridge.try_event().map(|_| ()), Some(()));
        tx.flush();
        assert_eq!(drain(&bridge), ["Frame 2", "Frame 3"]);
    }
}
