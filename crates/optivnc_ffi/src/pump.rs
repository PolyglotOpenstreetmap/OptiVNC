//! Background task that turns core framebuffer updates into a bounded stream
//! of full frames.
//!
//! The core does not expose dirty rectangles (decoders blit straight into the
//! shared framebuffer), so every event carries the whole frame plus its size;
//! a desktop resize simply shows up as a frame with different dimensions.
//!
//! Flood control, so a busy server cannot swamp Dart:
//! * at most one frame per [`MIN_FRAME_INTERVAL`];
//! * after a frame is sent the pump waits for the Dart side to call
//!   `ack_frame`, so at most one frame is ever in flight; a listener that never
//!   acks for [`ACK_DEAD_TIMEOUT`] is treated as gone and the stream is closed;
//! * updates that land while waiting coalesce into the next frame.
//!
//! While idle the pump also emits a [`SessionEvent::Heartbeat`] every
//! [`HEARTBEAT`], which is how it notices that the Dart listener has gone away.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;
use optivnc_core::Session;
use optivnc_core::error::VncError;

use crate::api::{SessionEvent, VncFfiError};

pub const MIN_FRAME_INTERVAL: Duration = Duration::from_millis(50);
/// A listener that does not acknowledge the frame in flight for this long is
/// considered dead.
pub const ACK_DEAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Re-request period while the screen is idle; also bounds the latency of a
/// server clipboard push, which arrives without a framebuffer update.
const IDLE_POLL: Duration = Duration::from_secs(1);
/// Idle liveness probe towards the Dart listener.
pub const HEARTBEAT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
pub struct Timings {
    pub ack_dead: Duration,
    pub idle_poll: Duration,
    pub heartbeat: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            ack_dead: ACK_DEAD_TIMEOUT,
            idle_poll: IDLE_POLL,
            heartbeat: HEARTBEAT,
        }
    }
}

/// Run until the connection closes or `emit` returns `false` (the Dart
/// listener went away). `emit` returns whether the event was accepted.
pub async fn run(session: Arc<Session>, ack: Arc<Notify>, emit: impl FnMut(SessionEvent) -> bool) {
    run_with(session, ack, emit, Timings::default()).await
}

pub async fn run_with(
    session: Arc<Session>,
    ack: Arc<Notify>,
    mut emit: impl FnMut(SessionEvent) -> bool,
    t: Timings,
) {
    let mut last_probe = Instant::now();
    let mut last_emit: Option<Instant> = None;
    let mut emitted_count: Option<u64> = None;
    loop {
        let client = &session.client;
        // Wait for a framebuffer newer than the last one sent (the first
        // frame is sent immediately).
        if let Some(sent) = emitted_count {
            while client.update_count() <= sent {
                if let Some(text) = session.take_clipboard()
                    && !emit(SessionEvent::Clipboard { text })
                {
                    return;
                }
                if last_probe.elapsed() >= t.heartbeat {
                    last_probe = Instant::now();
                    if !emit(SessionEvent::Heartbeat) {
                        return;
                    }
                }
                let before = client.update_count();
                // A failed request (including a stalled write, after which the
                // core refuses further writes) ends the stream with that error.
                if let Err(e) = client.request_update(true).await {
                    emit(SessionEvent::Closed {
                        error: Some(VncFfiError::from(e)),
                    });
                    return;
                }
                match client
                    .wait_for_update_after(before, t.idle_poll.as_millis() as u64)
                    .await
                {
                    Ok(()) | Err(VncError::Timeout(_)) => {}
                    Err(e) => {
                        emit(SessionEvent::Closed {
                            error: Some(VncFfiError::from(e)),
                        });
                        return;
                    }
                }
            }
        }
        if let Some(t) = last_emit {
            tokio::time::sleep_until(t + MIN_FRAME_INTERVAL).await;
        }
        // Count first, then copy: an update landing in between is simply sent
        // again, never lost.
        let count = client.update_count();
        // Drop a stale permit so an early or repeated ack cannot release the
        // next frame while this one is still unacknowledged.
        let _ = tokio::time::timeout(Duration::ZERO, ack.notified()).await;
        // Also before the copy, so the frame has at least that.
        let refreshed = client.refreshed();
        let fb = session.screenshot().await;
        let ok = emit(SessionEvent::Frame {
            width: u32::from(fb.width),
            height: u32::from(fb.height),
            rgba: fb.data,
            refreshed,
        });
        if !ok {
            return;
        }
        emitted_count = Some(count);
        last_emit = Some(Instant::now());
        if let Some(text) = session.take_clipboard()
            && !emit(SessionEvent::Clipboard { text })
        {
            return;
        }
        if !client.is_connected() {
            emit(SessionEvent::Closed {
                error: Some(VncFfiError::ConnectionClosed),
            });
            return;
        }
        last_probe = Instant::now();
        // Never send a second frame before the first is acknowledged; updates
        // meanwhile coalesce in the shared framebuffer.
        let deadline = Instant::now() + t.ack_dead;
        loop {
            let slice = t
                .idle_poll
                .min(deadline.saturating_duration_since(Instant::now()));
            if tokio::time::timeout(slice, ack.notified()).await.is_ok() {
                break;
            }
            if !client.is_connected() {
                emit(SessionEvent::Closed {
                    error: Some(VncFfiError::ConnectionClosed),
                });
                return;
            }
            if Instant::now() >= deadline {
                emit(SessionEvent::Closed {
                    error: Some(VncFfiError::Timeout {
                        what: "frame acknowledgement from the listener".into(),
                    }),
                });
                return;
            }
        }
    }
}
