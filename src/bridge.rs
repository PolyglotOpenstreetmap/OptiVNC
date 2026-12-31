use std::collections::VecDeque;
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

impl VncCommand {
    /// Mouse or keyboard input for the remote: what a read-only session
    /// holds back.
    pub fn is_remote_input(&self) -> bool {
        matches!(
            self,
            VncCommand::Pointer { .. } | VncCommand::Key { .. } | VncCommand::TypeText { .. }
        )
    }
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
    /// The server's TLS certificate differs from the pinned one, or the pin
    /// cannot be read (`stored` is then `STORE_UNAVAILABLE`). The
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
    /// Shared with the bridge's [`EventTx`]; read events with
    /// [`Bridge::try_event`], which keeps it in step with `event_rx`.
    pub queue: Arc<EventQueue>,
}

impl Bridge {
    /// Spawn the background tokio thread and return the two-way handle.
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<VncCommand>(128);
        let (tx, event_rx) = mpsc::channel::<BridgeEvent>();
        let queue = Arc::new(EventQueue::default());
        let event_tx = EventTx::new(tx, Arc::clone(&queue));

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
            queue,
        }
    }

    /// Next pending event, if any: from the channel first, then, once it is
    /// empty, from the overflow (see [`EventQueue`]).
    pub fn try_event(&self) -> Option<BridgeEvent> {
        // Held across the channel read: the sender only uses the channel under
        // this lock, so "channel empty" here really means the overflow is next.
        let mut q = self.queue.lock();
        match self.event_rx.try_recv() {
            Ok(evt) => {
                if is_frame(&evt) {
                    // Saturating: a test-built `Bridge` can see frames nobody counted.
                    q.frames_in_channel = q.frames_in_channel.saturating_sub(1);
                }
                Some(evt)
            }
            Err(_) => q.overflow.pop_front(),
        }
    }
}

// ── Event queue: VNC thread → UI ─────────────────────────────────────────────

/// At most this many `Frame` events wait in the UI's channel at once.
///
/// Each frame is a full copy of the remote screen (~8 MB at 1920×1080). When
/// the window stops repainting — minimised or hidden on some platforms — the
/// UI stops reading its events, and without a cap every update from the
/// server would pile up in memory, then be decoded and uploaded one by one on
/// restore.
const MAX_QUEUED_FRAMES: usize = 2;

/// What the bridge's [`EventTx`] and the UI's [`Bridge::try_event`] share.
///
/// Events go straight onto the channel until it holds `MAX_QUEUED_FRAMES`
/// frames. From then on every event, frame or not, goes to `overflow` instead,
/// until the UI has read the channel empty and then the overflow empty. The UI
/// reads the overflow itself, so nothing waits on the sender to flush it (the
/// sender may be busy playing a macro). The overflow keeps at most one frame: a
/// newer frame drops the older one and goes to the back, behind every event
/// sent before it. So the UI sees events in the order they were sent, with
/// only some intermediate frames left out, and always gets the newest frame;
/// at most `MAX_QUEUED_FRAMES + 1` frames are held at any time.
#[derive(Default)]
pub struct EventQueue {
    state: Mutex<QueueState>,
}

#[derive(Default)]
struct QueueState {
    /// `Frame` events on the channel that the UI has not read yet.
    frames_in_channel: usize,
    /// Events waiting behind a full channel, oldest first.
    overflow: VecDeque<BridgeEvent>,
}

impl EventQueue {
    fn lock(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn is_frame(evt: &BridgeEvent) -> bool {
    matches!(evt, BridgeEvent::Frame { .. })
}

/// Sends [`BridgeEvent`]s to the UI through an [`EventQueue`].
pub(crate) struct EventTx {
    tx: mpsc::Sender<BridgeEvent>,
    queue: Arc<EventQueue>,
}

impl EventTx {
    pub(crate) fn new(tx: mpsc::Sender<BridgeEvent>, queue: Arc<EventQueue>) -> Self {
        Self { tx, queue }
    }

    pub(crate) fn send(&self, evt: BridgeEvent) -> Result<(), SendError<BridgeEvent>> {
        let mut q = self.queue.lock();
        let frame = is_frame(&evt);
        if q.overflow.is_empty() && (!frame || q.frames_in_channel < MAX_QUEUED_FRAMES) {
            if frame {
                q.frames_in_channel += 1;
            }
            return self.tx.send(evt);
        }
        if frame {
            q.overflow.retain(|e| !is_frame(e));
        }
        q.overflow.push_back(evt);
        Ok(())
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
    // The mouse buttons last sent: a pointer command that keeps them is a move.
    let mut held = 0;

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
            let only_moves = match cmd {
                VncCommand::Pointer { buttons, .. } => {
                    std::mem::replace(&mut held, buttons) == buttons
                }
                _ => false,
            };
            handle_command(cmd, &mut client, &event_tx, &mut cmd_rx).await;
            // Moves come many per second: the outstanding request answers what
            // they change, and one more for each would flood a slow server.
            handled_any |= !only_moves;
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
                let reason = c.lost_reason();
                warn!("Connection lost: {reason}");
                let _ = event_tx.send(BridgeEvent::Error(format!("Connection lost: {reason}")));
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
                    if let Err(e) = c.fetch_screen(10_000).await {
                        if !c.is_connected() {
                            let _ = event_tx.send(BridgeEvent::Error(format!("Connection lost: {e}")));
                            return;
                        }
                        // Slow, but alive: the picture may still come.
                        warn!("No picture yet from {host}:{port}: {e}");
                    }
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
                for (ch, sym) in keysym::typed(&text) {
                    if ch.is_uppercase() {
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
            if playback::stoppable(stopped, playback).await {
                *client = None;
                let _ = event_tx.send(BridgeEvent::Disconnected);
            }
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
        let queue = Arc::new(EventQueue::default());
        let event_tx = EventTx::new(tx, Arc::clone(&queue));
        let bridge = Bridge {
            cmd_tx,
            event_rx,
            queue,
        };
        (event_tx, bridge)
    }

    fn label(e: BridgeEvent) -> String {
        match e {
            BridgeEvent::Frame { data, .. } => format!("Frame {}", data[0]),
            other => format!("{other:?}"),
        }
    }

    fn drain(bridge: &Bridge) -> Vec<String> {
        std::iter::from_fn(|| bridge.try_event())
            .map(label)
            .collect()
    }

    /// Frames held anywhere: on the channel plus in the overflow.
    fn frames_held(bridge: &Bridge) -> usize {
        let q = bridge.queue.lock();
        q.frames_in_channel + q.overflow.iter().filter(|e| is_frame(e)).count()
    }

    #[test]
    fn frames_over_the_cap_keep_only_the_newest() {
        let (tx, bridge) = setup();
        for tag in 1..=5 {
            tx.send(frame(tag)).unwrap();
        }
        assert_eq!(frames_held(&bridge), MAX_QUEUED_FRAMES + 1);
        // 3 and 4 were replaced by 5.
        assert_eq!(drain(&bridge), ["Frame 1", "Frame 2", "Frame 5"]);
        assert_eq!(frames_held(&bridge), 0);
    }

    /// Frame/event pairs while the UI is not reading (as macro playback sends
    /// them, step after step) must not grow the frames held past the cap, and
    /// the UI must then get every event, in order, and the newest frame.
    #[test]
    fn frame_event_pairs_at_capacity_stay_bounded_and_ordered() {
        let (tx, bridge) = setup();
        for step in 0..50u8 {
            tx.send(frame(step)).unwrap();
            // Any non-frame event will do; playback sends `PlaybackStep`, which
            // only exists with the `macros` feature.
            tx.send(BridgeEvent::Clipboard(step.to_string())).unwrap();
            assert!(frames_held(&bridge) <= MAX_QUEUED_FRAMES + 1);
        }
        tx.send(frame(99)).unwrap();
        assert!(frames_held(&bridge) <= MAX_QUEUED_FRAMES + 1);

        let mut steps = Vec::new();
        let mut frames = Vec::new();
        while let Some(e) = bridge.try_event() {
            match e {
                BridgeEvent::Clipboard(step) => steps.push(step.parse::<usize>().unwrap()),
                // A frame sent at step N comes after every step event before N.
                BridgeEvent::Frame { data, .. } => {
                    let tag = data[0] as usize;
                    assert!(steps.len() >= tag.min(50), "frame {tag} after {steps:?}");
                    frames.push(tag);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(steps, (0..50).collect::<Vec<_>>());
        assert_eq!(frames.last(), Some(&99));
        assert!(frames.windows(2).all(|w| w[0] < w[1]), "{frames:?}");
    }

    /// A server with a 1x1 screen that answers only the first request for a
    /// picture. Returns its port, and counts the requests and the mouse moves.
    fn quiet_server() -> (u16, Arc<Mutex<(usize, usize)>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let counts = Arc::new(Mutex::new((0, 0)));
        let seen = Arc::clone(&counts);
        std::thread::spawn(move || -> std::io::Result<()> {
            let (mut s, _) = listener.accept()?;
            let mut buf = [0u8; 64];
            s.write_all(b"RFB 003.008\n")?;
            s.read_exact(&mut buf[..12])?;
            s.write_all(&[1, 1])?; // one security type: none
            s.read_exact(&mut buf[..1])?;
            s.write_all(&[0; 4])?;
            s.read_exact(&mut buf[..1])?;
            // 1x1, 32 bits, depth 24, true colour, a name of no letters
            s.write_all(&[
                0, 1, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
            ])?;
            loop {
                s.read_exact(&mut buf[..1])?;
                match buf[0] {
                    0 => s.read_exact(&mut buf[..19])?,
                    2 => {
                        s.read_exact(&mut buf[..3])?;
                        let count = u16::from_be_bytes([buf[1], buf[2]]) as usize;
                        s.read_exact(&mut vec![0; count * 4])?;
                    }
                    3 => {
                        s.read_exact(&mut buf[..9])?;
                        let mut seen = seen.lock().unwrap();
                        seen.0 += 1;
                        if seen.0 == 1 {
                            // one raw rectangle of one pixel
                            s.write_all(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 9, 9, 9, 0])?;
                        }
                    }
                    5 => {
                        s.read_exact(&mut buf[..5])?;
                        seen.lock().unwrap().1 += 1;
                    }
                    other => panic!("message {other}"),
                }
            }
        });
        (port, counts)
    }

    #[test]
    fn moving_the_mouse_does_not_ask_for_a_picture_each_time() {
        moves_ask_for_few_pictures(0, 3);
    }

    #[test]
    fn dragging_does_not_ask_for_a_picture_each_time() {
        // One more than for moves: pressing the button is input.
        moves_ask_for_few_pictures(crate::input::button::LEFT, 4);
    }

    fn moves_ask_for_few_pictures(buttons: u8, most: usize) {
        let (port, counts) = quiet_server();
        let bridge = Bridge::spawn();
        let connect = VncCommand::Connect {
            attempt: 1,
            host: "127.0.0.1".into(),
            port,
            password: None,
            tls: crate::vnc::TlsPolicy::Off,
        };
        bridge.cmd_tx.send(connect).unwrap();
        for x in 0..20 {
            bridge.cmd_tx.send(VncCommand::Pointer { x, y: 0, buttons }).unwrap();
            std::thread::sleep(Duration::from_millis(40));
        }
        let end = Instant::now() + Duration::from_secs(5);
        while counts.lock().unwrap().1 < 20 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let (requests, moves) = *counts.lock().unwrap();
        assert_eq!(moves, 20);
        // The whole picture, the changes to it, and one after connecting.
        assert!(requests <= most, "{requests} requests");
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

    /// The UI pulls a held frame itself once it catches up: the sending side
    /// (which may be busy playing a macro) never has to flush it.
    #[test]
    fn a_held_frame_needs_no_further_send() {
        let (tx, bridge) = setup();
        for tag in 1..=3 {
            tx.send(frame(tag)).unwrap();
        }
        assert_eq!(drain(&bridge), ["Frame 1", "Frame 2", "Frame 3"]);
    }

    /// Once the overflow is read empty, events go straight to the channel again.
    #[test]
    fn the_channel_is_used_again_after_the_overflow_drains() {
        let (tx, bridge) = setup();
        for tag in 1..=3 {
            tx.send(frame(tag)).unwrap();
        }
        drain(&bridge);
        tx.send(frame(4)).unwrap();
        tx.send(BridgeEvent::Disconnected).unwrap();
        assert!(bridge.queue.lock().overflow.is_empty());
        assert_eq!(drain(&bridge), ["Frame 4", "Disconnected"]);
    }
}
