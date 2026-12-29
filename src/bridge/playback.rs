//! Macro playback inside the bridge task (the `macros` feature).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use base64::Engine as _;

use super::{BridgeEvent, EventTx, VncCommand};
use crate::input::{button, keysym};
use crate::macro_engine::{MacroStep, Sub};
use crate::vnc::client::VncClient;

// ── Play-control helpers ──────────────────────────────────────────────────────

tokio::task_local! {
    /// Set by the UI to end the macro being played: see [`stop_asked`].
    static STOPPED: Arc<AtomicBool>;
    /// A pause or disconnect read from the queue while a step was running.
    static PENDING: Pending;
}

#[derive(Default)]
struct Pending {
    pause: AtomicBool,
    disconnect: AtomicBool,
}

fn set_pending(set: impl FnOnce(&Pending)) {
    let _ = PENDING.try_with(set);
}

/// End the macro at every level, as the UI's stop flag does.
fn stop_now() {
    let _ = STOPPED.try_with(|stopped| stopped.store(true, Ordering::Relaxed));
}

/// Read the queued commands and return whether the macro is to end. What
/// follows a stop stays queued for the bridge loop.
fn stop_requested(cmd_rx: &mpsc::Receiver<VncCommand>) -> bool {
    while !stop_asked() {
        match cmd_rx.try_recv() {
            Ok(VncCommand::PlayStop) | Err(mpsc::TryRecvError::Disconnected) => stop_now(),
            Ok(VncCommand::Disconnect) => {
                set_pending(|p| p.disconnect.store(true, Ordering::Relaxed));
                stop_now();
            }
            Ok(VncCommand::PlayPause) => set_pending(|p| p.pause.store(true, Ordering::Relaxed)),
            Ok(VncCommand::PlayResume) => set_pending(|p| p.pause.store(false, Ordering::Relaxed)),
            Ok(_) => {} // other commands dropped while playing
            Err(mpsc::TryRecvError::Empty) => break,
        }
    }
    stop_asked()
}

/// Whether the UI has stopped the macro being played. Unlike `PlayStop`,
/// which waits in the queue of commands, this is seen at once and by every
/// level of the macro: no step is started after it, and a text being typed
/// ends at the current character.
fn stop_asked() -> bool {
    STOPPED
        .try_with(|stopped| stopped.load(Ordering::Relaxed))
        .unwrap_or(false)
}

#[derive(Eq, PartialEq)]
enum PlayCtrl {
    Continue,
    Pause,
    Skip,
    Stop,
    /// The server hung up during a pause.
    Lost,
}

/// The pause or stop asked for since the last step, if any.
fn poll_play_ctrl(cmd_rx: &mpsc::Receiver<VncCommand>) -> PlayCtrl {
    if stop_requested(cmd_rx) {
        return PlayCtrl::Stop;
    }
    let pause = PENDING
        .try_with(|p| p.pause.swap(false, Ordering::Relaxed))
        .unwrap_or(false);
    if pause {
        PlayCtrl::Pause
    } else {
        PlayCtrl::Continue
    }
}

/// Async wait while paused: polls every 50 ms for Resume / Skip / Stop and
/// for a lost connection. Writes something to the server every `keep_alive`, as the bridge loop does.
async fn wait_for_resume(
    client: &Option<VncClient>,
    cmd_rx: &mut mpsc::Receiver<VncCommand>,
    keep_alive: Duration,
) -> PlayCtrl {
    // Already paused: a pause asked for during the step must not follow.
    set_pending(|p| p.pause.store(false, Ordering::Relaxed));
    let mut last_sent = std::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if stop_asked() {
            return PlayCtrl::Stop;
        }
        if client.as_ref().is_some_and(|c| !c.is_connected()) {
            return PlayCtrl::Lost;
        }
        if let Some(c) = client
            && last_sent.elapsed() >= keep_alive
        {
            c.request_update(true).await.ok();
            last_sent = std::time::Instant::now();
        }
        loop {
            match cmd_rx.try_recv() {
                Ok(VncCommand::PlayResume) => return PlayCtrl::Continue,
                Ok(VncCommand::PlaySkip) => return PlayCtrl::Skip,
                Ok(VncCommand::PlayStop) | Err(mpsc::TryRecvError::Disconnected) => {
                    return PlayCtrl::Stop;
                }
                Ok(VncCommand::Disconnect) => {
                    set_pending(|p| p.disconnect.store(true, Ordering::Relaxed));
                    return PlayCtrl::Stop;
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
    }
}

// ── Macro execution (sequential, inside the bridge task) ─────────────────────

/// Release all mouse buttons on the VNC server.  Called after every playback
/// termination (stop, fail, done) so the server never ends up with a stuck button.
async fn release_mouse(client: &Option<VncClient>) {
    if let Some(c) = client {
        c.send_pointer(0, 0, 0).await.ok();
    }
}

/// Run `playback`, a call of [`execute_macro`], so that the rest of the
/// macro is dropped once `stopped` is set. Returns whether the UI asked to
/// disconnect meanwhile.
pub(super) async fn stoppable(
    stopped: Arc<AtomicBool>,
    playback: impl Future<Output = ()>,
) -> bool {
    let run = async {
        playback.await;
        PENDING.with(|p| p.disconnect.load(Ordering::Relaxed))
    };
    STOPPED.scope(stopped, PENDING.scope(Pending::default(), run)).await
}

pub(super) async fn execute_macro(
    steps: Vec<MacroStep>,
    subs: Vec<Sub>,
    scale_x: f32,
    scale_y: f32,
    client: &mut Option<VncClient>,
    event_tx: &EventTx,
    cmd_rx: &mut mpsc::Receiver<VncCommand>,
) {
    let total = steps.len();
    let mut i = 0;

    while i < total {
        if stop_requested(cmd_rx) {
            break;
        }

        // Empty groups and Labels are UI/anchor-only; skip them silently.
        if matches!(&steps[i], MacroStep::Group { steps: s, .. } if s.is_empty())
            || matches!(&steps[i], MacroStep::Label { .. })
        {
            i += 1;
            continue;
        }

        let label = step_label(&steps[i]);
        let _ = event_tx.send(BridgeEvent::PlaybackStep {
            index: i,
            total,
            label,
        });

        // Groups with nested steps and If* steps use exec_nested; all others use run_step.
        // `step_result` is `Result<Option<String>, String>`:
        //   Ok(None)        → continue normally
        //   Ok(Some(label)) → jump to that label
        //   Err(reason)     → step failed
        let step_result: Result<Option<String>, String> = match &steps[i] {
            MacroStep::JumpTo { label } => Ok(Some(label.clone())),
            MacroStep::Group { steps: nested, .. } => {
                exec_nested(nested, scale_x, scale_y, &subs, client, event_tx, cmd_rx).await
            }
            MacroStep::Repeat {
                count,
                steps: nested,
            } => {
                let nested = nested.clone();
                let mut result: Result<Option<String>, String> = Ok(None);
                for _ in 0..*count {
                    result =
                        exec_nested(&nested, scale_x, scale_y, &subs, client, event_tx, cmd_rx)
                            .await;
                    match &result {
                        Ok(None) => {} // keep looping
                        _ => break,    // jump-out or error — propagate
                    }
                }
                result
            }
            MacroStep::IfPixelMatch {
                x,
                y,
                r,
                g,
                b,
                tolerance,
                on_pass,
                on_fail,
            } => {
                let matched = {
                    let c = match client.as_ref() {
                        Some(c) => c,
                        None => {
                            i += 1;
                            continue;
                        }
                    };
                    c.request_update(true).await.ok();
                    c.wait_for_update(200).await.ok();
                    let fb = c.framebuffer.read().await;
                    let (pr, pg, pb, _) =
                        fb.get_pixel(sc(*x, scale_x) as usize, sc(*y, scale_y) as usize);
                    let t = *tolerance as i32;
                    (pr as i32 - *r as i32).abs() <= t
                        && (pg as i32 - *g as i32).abs() <= t
                        && (pb as i32 - *b as i32).abs() <= t
                };
                let branch = if matched { on_pass } else { on_fail };
                exec_nested(branch, scale_x, scale_y, &subs, client, event_tx, cmd_rx).await
            }
            MacroStep::IfRegionMatch {
                x,
                y,
                w,
                h,
                expected_r,
                expected_g,
                expected_b,
                tolerance,
                on_pass,
                on_fail,
            } => {
                let (sx, sy) = (sc(*x, scale_x), sc(*y, scale_y));
                let (sw, sh) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
                let matched = {
                    let c = match client.as_ref() {
                        Some(c) => c,
                        None => {
                            i += 1;
                            continue;
                        }
                    };
                    c.request_update(true).await.ok();
                    c.wait_for_update(200).await.ok();
                    let fb = c.framebuffer.read().await;
                    let (r, g, b) = fb.region_avg_color(sx, sy, sw, sh);
                    let t = *tolerance as i32;
                    (r as i32 - *expected_r as i32).abs() <= t
                        && (g as i32 - *expected_g as i32).abs() <= t
                        && (b as i32 - *expected_b as i32).abs() <= t
                };
                let branch = if matched { on_pass } else { on_fail };
                exec_nested(branch, scale_x, scale_y, &subs, client, event_tx, cmd_rx).await
            }
            MacroStep::IfOcrContains {
                x,
                y,
                w,
                h,
                expected_text,
                on_pass,
                on_fail,
            } => {
                let (sx, sy) = (sc(*x, scale_x), sc(*y, scale_y));
                let (sw, sh) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
                let engine_res = tokio::task::spawn_blocking(crate::ocr::load_engine)
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| e.to_string()));
                let matched = match engine_res {
                    Err(e) => {
                        i += 1;
                        let _ = event_tx.send(BridgeEvent::Error(e));
                        continue;
                    }
                    Ok(engine) => {
                        let engine = std::sync::Arc::new(engine);
                        let c = match client.as_ref() {
                            Some(c) => c,
                            None => {
                                i += 1;
                                continue;
                            }
                        };
                        c.request_update(true).await.ok();
                        c.wait_for_update(200).await.ok();
                        let (fb_data, fw, fh) = {
                            let fb = c.framebuffer.read().await;
                            (fb.data.clone(), fb.width, fb.height)
                        };
                        let expected = expected_text.clone();
                        let recognized = tokio::task::spawn_blocking(move || {
                            crate::ocr::recognize_region(&engine, &fb_data, fw, fh, sx, sy, sw, sh)
                        })
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map_err(|e| e.to_string()));
                        match recognized {
                            Err(e) => {
                                i += 1;
                                let _ = event_tx.send(BridgeEvent::Error(e));
                                continue;
                            }
                            Ok(text) => text.contains(expected.as_str()),
                        }
                    }
                };
                let branch = if matched { on_pass } else { on_fail };
                exec_nested(branch, scale_x, scale_y, &subs, client, event_tx, cmd_rx).await
            }
            MacroStep::CallSub { name } => {
                if let Some(sub) = subs.iter().find(|s| &s.name == name) {
                    // Clone the steps to release the borrow on `subs` before the await.
                    let sub_steps: Vec<MacroStep> = sub.steps.clone();
                    exec_nested(
                        &sub_steps, scale_x, scale_y, &subs, client, event_tx, cmd_rx,
                    )
                    .await
                } else {
                    Err(format!("Subroutine \"{name}\" not found"))
                }
            }
            _ => run_step(
                &steps[i], i, total, scale_x, scale_y, client, event_tx, cmd_rx,
            )
            .await
            .map(|_| None),
        };

        // Stopped during the step: its outcome no longer matters.
        if stop_asked() {
            break;
        }
        // Most sends in a step ignore errors; do not call a lost session done.
        if client.as_ref().is_some_and(|c| !c.is_connected()) {
            return connection_lost(i, event_tx);
        }

        // A pending Pause or Stop, after a successful step. Also after one
        // that jumps, or a loop made of jumps could not be paused.
        if step_result.is_ok() {
            let mut ctrl = poll_play_ctrl(cmd_rx);
            if ctrl == PlayCtrl::Pause {
                let _ = event_tx.send(BridgeEvent::PlaybackPaused {
                    step: i,
                    reason: "Paused by user".into(),
                });
                ctrl = wait_for_resume(client, cmd_rx, super::KEEPALIVE_INTERVAL).await;
            }
            if ctrl == PlayCtrl::Stop {
                release_mouse(client).await;
                let _ = event_tx.send(BridgeEvent::PlaybackStopped);
                return;
            }
            if ctrl == PlayCtrl::Lost {
                return connection_lost(i, event_tx);
            }
        }

        match step_result {
            Ok(None) => {
                i += 1;
            }
            Ok(Some(target_label)) => {
                // JumpTo: scan the top-level step list for a matching Label.
                if let Some(j) = steps
                    .iter()
                    .position(|s| matches!(s, MacroStep::Label { name } if name == &target_label))
                {
                    i = j + 1; // resume execution after the label
                } else {
                    return missing_label(&target_label, i, client, event_tx).await;
                }
            }
            Err(reason) => {
                // Check for an on_timeout recovery path defined on the step.
                let timeout_branch = on_timeout_of(&steps[i]).map(<[MacroStep]>::to_vec);
                if let Some(branch) = timeout_branch {
                    match exec_nested(&branch, scale_x, scale_y, &subs, client, event_tx, cmd_rx)
                        .await
                    {
                        Ok(None) => {
                            i += 1;
                        }
                        Ok(Some(target_label)) => {
                            if let Some(j) = steps.iter().position(
                                |s| matches!(s, MacroStep::Label { name } if name == &target_label),
                            ) {
                                i = j + 1;
                            } else {
                                return missing_label(&target_label, i, client, event_tx).await;
                            }
                        }
                        Err(e) => {
                            release_mouse(client).await;
                            let _ =
                                event_tx.send(BridgeEvent::PlaybackFailed { step: i, reason: e });
                            return;
                        }
                    }
                } else {
                    // Step failed — pause and let the user retry / skip / abort
                    release_mouse(client).await;
                    let _ = event_tx.send(BridgeEvent::PlaybackPaused {
                        step: i,
                        reason: reason.clone(),
                    });
                    match wait_for_resume(client, cmd_rx, super::KEEPALIVE_INTERVAL).await {
                        PlayCtrl::Continue => { /* retry — do not advance i */ }
                        PlayCtrl::Skip => {
                            i += 1;
                        }
                        // Stopped by the user (Abort, or the stop flag): not a failure.
                        PlayCtrl::Stop => {
                            let _ = event_tx.send(BridgeEvent::PlaybackStopped);
                            return;
                        }
                        PlayCtrl::Lost => return connection_lost(i, event_tx),
                        // Not an answer to a pause.
                        PlayCtrl::Pause => {}
                    }
                }
            }
        }

        // Push a fresh frame so the UI stays live between steps
        if let Some(c) = client.as_ref() {
            c.request_update(true).await.ok();
            c.wait_for_update(300).await.ok();
            let fb = c.framebuffer.read().await;
            let _ = event_tx.send(BridgeEvent::Frame {
                data: fb.data.clone(),
                width: fb.width,
                height: fb.height,
            });
        }
    }
    release_mouse(client).await;
    let _ = event_tx.send(if stop_asked() {
        BridgeEvent::PlaybackStopped
    } else {
        BridgeEvent::PlaybackDone
    });
}

/// End the playback because the server hung up during step `step`.
fn connection_lost(step: usize, event_tx: &EventTx) {
    let _ = event_tx.send(BridgeEvent::PlaybackFailed {
        step,
        reason: "Connection lost".into(),
    });
}

/// End the playback because step `step` jumps to a label that is not there.
async fn missing_label(
    label: &str,
    step: usize,
    client: &Option<VncClient>,
    event_tx: &EventTx,
) {
    release_mouse(client).await;
    let _ = event_tx.send(BridgeEvent::PlaybackFailed {
        step,
        reason: format!("JumpTo: label '{label}' not found"),
    });
}

/// Scale a coordinate by a ratio, clamped to u16 range. Rounds down, so the
/// last pixel of the recorded screen stays on the current one.
#[inline]
fn sc(v: u16, scale: f32) -> u16 {
    // The ratio may be too small by half a bit; a whole result stays whole.
    (v as f64 * scale as f64 * (1.0 + f32::EPSILON as f64)) as u16
}

/// Scale the length of an area starting at `start`: its end is scaled, so an
/// area that reached the edge still ends there. At least one pixel, unless
/// it was empty.
#[inline]
fn sc_len(start: u16, len: u16, scale: f32) -> u16 {
    if len == 0 {
        return 0;
    }
    let end = ((start as f64 + len as f64) * scale as f64).round() as u16;
    end.saturating_sub(sc(start, scale)).max(1)
}

/// The recovery steps of a wait or verify step, if it has any.
fn on_timeout_of(step: &MacroStep) -> Option<&[MacroStep]> {
    match step {
        MacroStep::VerifyRegion { on_timeout, .. }
        | MacroStep::VerifyRegionOcr { on_timeout, .. }
        | MacroStep::WaitForPixel { on_timeout, .. }
        | MacroStep::VerifyRegionImage { on_timeout, .. }
            if !on_timeout.is_empty() =>
        {
            Some(on_timeout)
        }
        _ => None,
    }
}

// ── Recursive nested-step executor ───────────────────────────────────────────

/// Maximum call-stack depth for nested subroutine / group execution.
/// Prevents infinite loops from circular `CallSub` references.
const MAX_NEST_DEPTH: usize = 32;

/// Execute a slice of steps with no retry/pause logic (used for branches inside
/// `Group`, `IfPixelMatch`, `IfRegionMatch`, and `IfOcrContains`).
/// Returns `Ok(Some(label))` when a `JumpTo` step is encountered — the label
/// is propagated up to `execute_macro` which resolves it in the top-level list.
/// Box::pin is required because the function is async-recursive.
fn exec_nested<'a>(
    steps: &'a [MacroStep],
    scale_x: f32,
    scale_y: f32,
    subs: &'a [Sub],
    client: &'a mut Option<VncClient>,
    event_tx: &'a EventTx,
    cmd_rx: &'a mut mpsc::Receiver<VncCommand>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<String>, String>> + 'a>> {
    exec_nested_depth(steps, scale_x, scale_y, subs, client, event_tx, cmd_rx, 0)
}

fn exec_nested_depth<'a>(
    steps: &'a [MacroStep],
    scale_x: f32,
    scale_y: f32,
    subs: &'a [Sub],
    client: &'a mut Option<VncClient>,
    event_tx: &'a EventTx,
    cmd_rx: &'a mut mpsc::Receiver<VncCommand>,
    depth: usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<String>, String>> + 'a>> {
    Box::pin(async move {
        if depth > MAX_NEST_DEPTH {
            return Err(format!(
                "Maximum subroutine nesting depth ({MAX_NEST_DEPTH}) exceeded — possible circular CallSub"
            ));
        }
        for step in steps {
            if stop_requested(cmd_rx) {
                return Err("Stopped by user".into());
            }
            if client.as_ref().is_some_and(|c| !c.is_connected()) {
                return Err("Connection lost".into());
            }
            match step {
                MacroStep::Label { .. } => {} // anchor — no-op inside branches
                MacroStep::JumpTo { label } => return Ok(Some(label.clone())),
                MacroStep::Group { steps: nested, .. } => {
                    if let Some(lbl) = exec_nested_depth(
                        nested,
                        scale_x,
                        scale_y,
                        subs,
                        client,
                        event_tx,
                        cmd_rx,
                        depth + 1,
                    )
                    .await?
                    {
                        return Ok(Some(lbl));
                    }
                }
                MacroStep::Repeat {
                    count,
                    steps: nested,
                } => {
                    for _ in 0..*count {
                        if stop_requested(cmd_rx) {
                            return Err("Stopped by user".into());
                        }
                        if let Some(lbl) = exec_nested_depth(
                            nested,
                            scale_x,
                            scale_y,
                            subs,
                            client,
                            event_tx,
                            cmd_rx,
                            depth + 1,
                        )
                        .await?
                        {
                            return Ok(Some(lbl));
                        }
                    }
                }
                MacroStep::IfPixelMatch {
                    x,
                    y,
                    r,
                    g,
                    b,
                    tolerance,
                    on_pass,
                    on_fail,
                } => {
                    let matched = {
                        let c = client.as_ref().ok_or("Not connected")?;
                        c.request_update(true).await.ok();
                        c.wait_for_update(200).await.ok();
                        let fb = c.framebuffer.read().await;
                        let (pr, pg, pb, _) =
                            fb.get_pixel(sc(*x, scale_x) as usize, sc(*y, scale_y) as usize);
                        let t = *tolerance as i32;
                        (pr as i32 - *r as i32).abs() <= t
                            && (pg as i32 - *g as i32).abs() <= t
                            && (pb as i32 - *b as i32).abs() <= t
                    };
                    let branch = if matched { on_pass } else { on_fail };
                    if let Some(lbl) = exec_nested_depth(
                        branch,
                        scale_x,
                        scale_y,
                        subs,
                        client,
                        event_tx,
                        cmd_rx,
                        depth + 1,
                    )
                    .await?
                    {
                        return Ok(Some(lbl));
                    }
                }
                MacroStep::IfRegionMatch {
                    x,
                    y,
                    w,
                    h,
                    expected_r,
                    expected_g,
                    expected_b,
                    tolerance,
                    on_pass,
                    on_fail,
                } => {
                    let (sx, sy) = (sc(*x, scale_x), sc(*y, scale_y));
                    let (sw, sh) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
                    let matched = {
                        let c = client.as_ref().ok_or("Not connected")?;
                        c.request_update(true).await.ok();
                        c.wait_for_update(200).await.ok();
                        let fb = c.framebuffer.read().await;
                        let (r, g, b) = fb.region_avg_color(sx, sy, sw, sh);
                        let t = *tolerance as i32;
                        (r as i32 - *expected_r as i32).abs() <= t
                            && (g as i32 - *expected_g as i32).abs() <= t
                            && (b as i32 - *expected_b as i32).abs() <= t
                    };
                    let branch = if matched { on_pass } else { on_fail };
                    if let Some(lbl) = exec_nested_depth(
                        branch,
                        scale_x,
                        scale_y,
                        subs,
                        client,
                        event_tx,
                        cmd_rx,
                        depth + 1,
                    )
                    .await?
                    {
                        return Ok(Some(lbl));
                    }
                }
                MacroStep::IfOcrContains {
                    x,
                    y,
                    w,
                    h,
                    expected_text,
                    on_pass,
                    on_fail,
                } => {
                    let (sx, sy) = (sc(*x, scale_x), sc(*y, scale_y));
                    let (sw, sh) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
                    let engine = std::sync::Arc::new(
                        tokio::task::spawn_blocking(crate::ocr::load_engine)
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| e.to_string())?,
                    );
                    let (fb_data, fw, fh) = {
                        let c = client.as_ref().ok_or("Not connected")?;
                        c.request_update(true).await.ok();
                        c.wait_for_update(200).await.ok();
                        let fb = c.framebuffer.read().await;
                        (fb.data.clone(), fb.width, fb.height)
                    };
                    let expected = expected_text.clone();
                    let recognized = tokio::task::spawn_blocking(move || {
                        crate::ocr::recognize_region(&engine, &fb_data, fw, fh, sx, sy, sw, sh)
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                    let branch = if recognized.contains(expected.as_str()) {
                        on_pass
                    } else {
                        on_fail
                    };
                    if let Some(lbl) = exec_nested_depth(
                        branch,
                        scale_x,
                        scale_y,
                        subs,
                        client,
                        event_tx,
                        cmd_rx,
                        depth + 1,
                    )
                    .await?
                    {
                        return Ok(Some(lbl));
                    }
                }
                MacroStep::CallSub { name } => {
                    if let Some(sub) = subs.iter().find(|s| &s.name == name) {
                        let sub_steps = sub.steps.clone();
                        if let Some(lbl) = exec_nested_depth(
                            &sub_steps,
                            scale_x,
                            scale_y,
                            subs,
                            client,
                            event_tx,
                            cmd_rx,
                            depth + 1,
                        )
                        .await?
                        {
                            return Ok(Some(lbl));
                        }
                    } else {
                        return Err(format!("Subroutine \"{name}\" not found"));
                    }
                }
                // All other step types are leaf steps.
                step => {
                    let done =
                        run_step(step, 0, 0, scale_x, scale_y, client, event_tx, cmd_rx).await;
                    if let Err(reason) = done {
                        let Some(branch) = on_timeout_of(step).filter(|_| !stop_asked()) else {
                            return Err(reason);
                        };
                        if let Some(lbl) = exec_nested_depth(
                            branch,
                            scale_x,
                            scale_y,
                            subs,
                            client,
                            event_tx,
                            cmd_rx,
                            depth + 1,
                        )
                        .await?
                        {
                            return Ok(Some(lbl));
                        }
                    }
                }
            }
        }
        Ok(None)
    })
}

async fn run_step(
    step: &MacroStep,
    index: usize,
    total: usize,
    scale_x: f32,
    scale_y: f32,
    client: &mut Option<VncClient>,
    event_tx: &EventTx,
    cmd_rx: &mut mpsc::Receiver<VncCommand>,
) -> Result<(), String> {
    let c = client.as_ref().ok_or("Not connected")?;

    match step {
        MacroStep::Click { x, y } => {
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));
            c.send_pointer(x, y, button::LEFT)
                .await
                .map_err(|e| e.to_string())?;
            tokio::time::sleep(Duration::from_millis(50)).await;
            c.send_pointer(x, y, 0).await.map_err(|e| e.to_string())?;
        }
        MacroStep::DoubleClick { x, y } => {
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));
            for _ in 0..2 {
                c.send_pointer(x, y, button::LEFT).await.ok();
                tokio::time::sleep(Duration::from_millis(30)).await;
                c.send_pointer(x, y, 0).await.ok();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        MacroStep::RightClick { x, y } => {
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));
            c.send_pointer(x, y, button::RIGHT).await.ok();
            tokio::time::sleep(Duration::from_millis(50)).await;
            c.send_pointer(x, y, 0).await.ok();
        }
        MacroStep::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => {
            let (fx, fy) = (sc(*from_x, scale_x), sc(*from_y, scale_y));
            let (tx, ty) = (sc(*to_x, scale_x), sc(*to_y, scale_y));
            c.send_pointer(fx, fy, button::LEFT).await.ok();
            tokio::time::sleep(Duration::from_millis(80)).await;
            for step in 1..=10usize {
                let r = step as f32 / 10.0;
                let ix = (fx as f32 + (tx as f32 - fx as f32) * r) as u16;
                let iy = (fy as f32 + (ty as f32 - fy as f32) * r) as u16;
                c.send_pointer(ix, iy, button::LEFT).await.ok();
                tokio::time::sleep(Duration::from_millis(20)).await;
                // Forward live frame so the drag is visible in the UI
                c.request_update(true).await.ok();
                c.wait_for_update(16).await.ok();
                let fb = c.framebuffer.read().await;
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb.data.clone(),
                    width: fb.width,
                    height: fb.height,
                });
            }
            c.send_pointer(tx, ty, 0).await.ok();
        }
        MacroStep::TypeText { text } => {
            for ch in text.chars() {
                if stop_requested(cmd_rx) {
                    return Err("Stopped by user".into());
                }
                let sym = keysym::from_char(ch);
                if ch.is_uppercase() {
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
        MacroStep::KeyPress { keysym } => {
            c.send_key(*keysym, true).await.ok();
            tokio::time::sleep(Duration::from_millis(30)).await;
            c.send_key(*keysym, false).await.ok();
        }
        MacroStep::KeyCombo { modifiers, key } => {
            for &m in modifiers {
                c.send_key(m, true).await.ok();
            }
            c.send_key(*key, true).await.ok();
            c.send_key(*key, false).await.ok();
            for &m in modifiers.iter().rev() {
                c.send_key(m, false).await.ok();
            }
        }
        MacroStep::WaitMs { ms } => {
            // Allow stop during long waits by sleeping in small chunks.
            // Also forward frames so the user sees the screen updating.
            let end = tokio::time::Instant::now() + Duration::from_millis(*ms);
            while tokio::time::Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(50)).await;
                if stop_requested(cmd_rx) {
                    return Err("Stopped by user".into());
                }
                if !c.is_connected() {
                    return Err("Connection lost".into());
                }
                c.request_update(true).await.ok();
                c.wait_for_update(16).await.ok();
                let fb = c.framebuffer.read().await;
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb.data.clone(),
                    width: fb.width,
                    height: fb.height,
                });
            }
        }
        MacroStep::VerifyRegion {
            x,
            y,
            w,
            h,
            expected_r,
            expected_g,
            expected_b,
            tolerance,
            timeout_ms,
            label,
            ..
        } => {
            let (w, h) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));
            let t = *tolerance as i32;
            let deadline = tokio::time::Instant::now() + Duration::from_millis(*timeout_ms);
            loop {
                c.request_update(true).await.ok();
                c.wait_for_update(200).await.ok();
                let (matched, fb_data, fw, fh) = {
                    let fb = c.framebuffer.read().await;
                    let (r, g, b) = fb.region_avg_color(x, y, w, h);
                    let matched = (r as i32 - *expected_r as i32).abs() <= t
                        && (g as i32 - *expected_g as i32).abs() <= t
                        && (b as i32 - *expected_b as i32).abs() <= t;
                    (matched, fb.data.clone(), fb.width, fb.height)
                };
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb_data,
                    width: fw,
                    height: fh,
                });
                if matched {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!(
                        "Verify region '{label}' timed out after {timeout_ms}ms"
                    ));
                }
                if stop_requested(cmd_rx) {
                    return Err("Stopped by user".into());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        MacroStep::VerifyRegionImage {
            x,
            y,
            w,
            h,
            reference_png,
            tolerance,
            match_pct,
            timeout_ms,
            label,
            ..
        } => {
            if reference_png.is_empty() {
                return Err(format!(
                    "Image verify '{label}': no reference image captured"
                ));
            }
            let ref_bytes = base64::engine::general_purpose::STANDARD
                .decode(reference_png)
                .map_err(|e| format!("Image verify '{label}': bad base64 — {e}"))?;
            let ref_img = image::load_from_memory(&ref_bytes)
                .map_err(|e| format!("Image verify '{label}': bad PNG — {e}"))?
                .to_rgba8();

            let (w, h) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));
            let deadline = tokio::time::Instant::now() + Duration::from_millis(*timeout_ms);
            loop {
                c.request_update(true).await.ok();
                c.wait_for_update(200).await.ok();
                let (fb_data, fw, fh) = {
                    let fb = c.framebuffer.read().await;
                    (fb.data.clone(), fb.width, fb.height)
                };
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb_data.clone(),
                    width: fw,
                    height: fh,
                });
                if region_image_matches(
                    &fb_data, fw, fh, x, y, w, h, &ref_img, *tolerance, *match_pct,
                ) {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!(
                        "Image verify '{label}' timed out after {timeout_ms}ms"
                    ));
                }
                if stop_requested(cmd_rx) {
                    return Err("Stopped by user".into());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        MacroStep::WaitForPixel {
            x,
            y,
            r,
            g,
            b,
            tolerance,
            timeout_ms,
            ..
        } => {
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));
            let t = *tolerance as i32;
            let deadline = tokio::time::Instant::now() + Duration::from_millis(*timeout_ms);
            loop {
                c.request_update(true).await.ok();
                c.wait_for_update(200).await.ok();
                let (matched, fb_data, fw, fh) = {
                    let fb = c.framebuffer.read().await;
                    let (pr, pg, pb, _) = fb.get_pixel(x as usize, y as usize);
                    let matched = (pr as i32 - *r as i32).abs() <= t
                        && (pg as i32 - *g as i32).abs() <= t
                        && (pb as i32 - *b as i32).abs() <= t;
                    (matched, fb.data.clone(), fb.width, fb.height)
                };
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb_data,
                    width: fw,
                    height: fh,
                });
                if matched {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!("WaitForPixel at ({x},{y}) timed out"));
                }
                if stop_requested(cmd_rx) {
                    return Err("Stopped by user".into());
                }
                // Pace the polling: when the server answers update requests
                // immediately this loop would otherwise spin flat out.
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        MacroStep::Screenshot { path } => {
            // Nested steps fetch nothing in between, so ask for what changed.
            let seen = c.update_count();
            c.request_update(true).await.ok();
            c.wait_for_update_after(seen, 200).await.ok();
            c.framebuffer
                .read()
                .await
                .save_png(path)
                .map_err(|e| e.to_string())?;
        }
        MacroStep::VerifyRegionOcr {
            x,
            y,
            w,
            h,
            expected_text,
            timeout_ms,
            label,
            ..
        } => {
            let (w, h) = (sc_len(*x, *w, scale_x), sc_len(*y, *h, scale_y));
            let (x, y) = (sc(*x, scale_x), sc(*y, scale_y));

            let engine = std::sync::Arc::new(
                tokio::task::spawn_blocking(crate::ocr::load_engine)
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?,
            );

            let deadline = tokio::time::Instant::now() + Duration::from_millis(*timeout_ms);
            loop {
                c.request_update(true).await.ok();
                c.wait_for_update(200).await.ok();

                let (fb_data, fw, fh) = {
                    let fb = c.framebuffer.read().await;
                    (fb.data.clone(), fb.width, fb.height)
                };
                let _ = event_tx.send(BridgeEvent::Frame {
                    data: fb_data.clone(),
                    width: fw,
                    height: fh,
                });
                let engine_ref = engine.clone();
                let recognized = tokio::task::spawn_blocking(move || {
                    crate::ocr::recognize_region(&engine_ref, &fb_data, fw, fh, x, y, w, h)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;

                let _ = event_tx.send(BridgeEvent::PlaybackStep {
                    index,
                    total,
                    label: format!("OCR '{label}': read \"{}\"", recognized),
                });

                if recognized.contains(expected_text.as_str()) {
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!(
                        "OCR verify '{label}' timed out: expected \"{expected_text}\", last read \"{recognized}\""
                    ));
                }
                if stop_requested(cmd_rx) {
                    return Err("Stopped by user".into());
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        MacroStep::Comment { .. }
        | MacroStep::Group { .. }
        | MacroStep::IfPixelMatch { .. }
        | MacroStep::IfRegionMatch { .. }
        | MacroStep::IfOcrContains { .. }
        | MacroStep::CallSub { .. }
        | MacroStep::Label { .. }
        | MacroStep::JumpTo { .. }
        | MacroStep::Repeat { .. } => {
            // These are handled at the execute_macro / exec_nested level, not here.
        }
    }
    Ok(())
}

fn step_label(step: &MacroStep) -> String {
    match step {
        MacroStep::Click { x, y } => format!("Click ({x},{y})"),
        MacroStep::DoubleClick { x, y } => format!("Double-click ({x},{y})"),
        MacroStep::RightClick { x, y } => format!("Right-click ({x},{y})"),
        MacroStep::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => format!("Drag ({from_x},{from_y})→({to_x},{to_y})"),
        MacroStep::TypeText { text } => {
            format!("Type {:?}", text.chars().take(20).collect::<String>())
        }
        MacroStep::KeyPress { keysym } => format!("Key 0x{keysym:04X}"),
        MacroStep::KeyCombo { key, .. } => format!("Combo 0x{key:04X}"),
        MacroStep::WaitMs { ms } => format!("Wait {ms} ms"),
        MacroStep::VerifyRegion { label, .. } => format!("Verify \"{label}\""),
        MacroStep::VerifyRegionOcr {
            label,
            expected_text,
            ..
        } => {
            format!(
                "OCR verify \"{label}\" ← \"{}\"",
                expected_text.chars().take(20).collect::<String>()
            )
        }
        MacroStep::WaitForPixel { x, y, .. } => format!("Wait pixel ({x},{y})"),
        MacroStep::Screenshot { path } => format!("Screenshot → {path}"),
        MacroStep::Comment { text } => format!("# {text}"),
        MacroStep::Group { name, steps } => {
            if steps.is_empty() {
                format!("◆ {name}")
            } else {
                format!("◆ {name} ({} steps)", steps.len())
            }
        }
        MacroStep::IfPixelMatch {
            x,
            y,
            on_pass,
            on_fail,
            ..
        } => format!("If pixel ({x},{y}) → ✓{} ✗{}", on_pass.len(), on_fail.len()),
        MacroStep::IfRegionMatch {
            x,
            y,
            w,
            h,
            on_pass,
            on_fail,
            ..
        } => format!(
            "If region ({x},{y} {w}×{h}) → ✓{} ✗{}",
            on_pass.len(),
            on_fail.len()
        ),
        MacroStep::IfOcrContains {
            expected_text,
            on_pass,
            on_fail,
            ..
        } => {
            let preview: String = expected_text.chars().take(15).collect();
            format!(
                "If OCR \"{preview}\" → ✓{} ✗{}",
                on_pass.len(),
                on_fail.len()
            )
        }
        MacroStep::CallSub { name } => format!("Call «{name}»"),
        MacroStep::Label { name } => format!(":{name}"),
        MacroStep::JumpTo { label } => format!("→ :{label}"),
        MacroStep::VerifyRegionImage { label, .. } => format!("[img] \"{label}\""),
        MacroStep::Repeat { count, steps } => format!("↺ ×{count} ({} steps)", steps.len()),
    }
}

// ── Image comparison helper ───────────────────────────────────────────────────

/// Extract a rectangular region from a raw RGBA framebuffer into an RgbaImage.
fn extract_fb_region(
    fb: &[u8],
    fw: u16,
    fh: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
) -> image::RgbaImage {
    let (fw, fh) = (fw as usize, fh as usize);
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    let mut out = image::RgbaImage::new(w as u32, h as u32);
    for row in 0..h {
        let fy = y + row;
        if fy >= fh {
            break;
        }
        for col in 0..w {
            let fx = x + col;
            if fx >= fw {
                break;
            }
            let i = (fy * fw + fx) * 4;
            if i + 3 < fb.len() {
                out.put_pixel(
                    col as u32,
                    row as u32,
                    image::Rgba([fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]),
                );
            }
        }
    }
    out
}

/// Compare a framebuffer region against a reference RGBA image.
/// Returns true when the fraction of matching pixels ≥ `match_pct`.
pub(crate) fn region_image_matches(
    fb: &[u8],
    fw: u16,
    fh: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    reference: &image::RgbaImage,
    tolerance: u8,
    match_pct: f32,
) -> bool {
    // A region that is empty or not wholly on the screen shows nothing to
    // compare: it would be read as black, which a dark reference matches.
    if w == 0 || h == 0 || x as u32 + w as u32 > fw as u32 || y as u32 + h as u32 > fh as u32 {
        return false;
    }
    let current = extract_fb_region(fb, fw, fh, x, y, w, h);
    // Resize current to reference dimensions if they differ (handles scale changes).
    let current = if current.width() != reference.width() || current.height() != reference.height()
    {
        image::imageops::resize(
            &current,
            reference.width(),
            reference.height(),
            image::imageops::FilterType::Nearest,
        )
    } else {
        current
    };
    let t = tolerance as i32;
    let total = (reference.width() * reference.height()) as u64;
    if total == 0 {
        return false;
    }
    let matching = current
        .pixels()
        .zip(reference.pixels())
        .filter(|(c, r)| {
            (c[0] as i32 - r[0] as i32).abs() <= t
                && (c[1] as i32 - r[1] as i32).abs() <= t
                && (c[2] as i32 - r[2] as i32).abs() <= t
        })
        .count() as u64;
    (matching as f32 / total as f32) >= match_pct
}

#[cfg(test)]
mod server_tests;

#[cfg(test)]
mod region_tests {
    use super::*;

    #[test]
    fn a_region_off_the_screen_matches_nothing() {
        let black = vec![0u8; 10 * 10 * 4];
        let reference = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
        assert!(region_image_matches(&black, 10, 10, 6, 6, 4, 4, &reference, 0, 1.0));
        assert!(!region_image_matches(&black, 10, 10, 7, 6, 4, 4, &reference, 0, 1.0));
        assert!(!region_image_matches(&black, 10, 10, 6, 7, 4, 4, &reference, 0, 1.0));
        assert!(!region_image_matches(&black, 10, 10, 6, 6, 0, 4, &reference, 0, 1.0));
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    /// Play one click without a connection; `stopped` says whether the
    /// macro was stopped before it began. The events it sent come back.
    fn play_a_click(
        stopped: Arc<AtomicBool>,
        on_event: impl Fn(&BridgeEvent, &mpsc::SyncSender<VncCommand>) + Send,
    ) -> Vec<String> {
        let (tx, event_rx) = mpsc::channel();
        let event_tx = EventTx::new(tx, Default::default());
        let (cmd_tx, mut cmd_rx) = mpsc::sync_channel(8);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        std::thread::scope(|scope| {
            let seen = scope.spawn(move || {
                let mut seen = Vec::new();
                for event in event_rx {
                    on_event(&event, &cmd_tx);
                    seen.push(format!("{event:?}"));
                }
                seen
            });
            let click = vec![MacroStep::Click { x: 1, y: 1 }];
            let mut client = None;
            let playback =
                execute_macro(click, Vec::new(), 1.0, 1.0, &mut client, &event_tx, &mut cmd_rx);
            runtime.block_on(stoppable(stopped, playback));
            drop(event_tx);
            seen.join().unwrap()
        })
    }

    #[test]
    fn a_macro_stopped_before_it_starts_runs_no_step() {
        let seen = play_a_click(Arc::new(AtomicBool::new(true)), |_, _| {});
        assert_eq!(seen, ["PlaybackStopped"]);
    }

    /// Without a connection the click fails and the macro waits for the
    /// user; stopping it there ends it.
    #[test]
    fn a_paused_macro_ends_when_it_is_stopped() {
        let stopped = Arc::new(AtomicBool::new(false));
        let seen = play_a_click(stopped.clone(), |event, _| {
            if matches!(event, BridgeEvent::PlaybackPaused { .. }) {
                stopped.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(seen.last().unwrap(), "PlaybackStopped", "{seen:?}");
    }

    /// Abort at a failure pause arrives as a command, not through the flag.
    #[test]
    fn aborting_a_paused_macro_reports_it_stopped_not_failed() {
        let seen = play_a_click(Arc::new(AtomicBool::new(false)), |event, commands| {
            if matches!(event, BridgeEvent::PlaybackPaused { .. }) {
                commands.send(VncCommand::PlayStop).unwrap();
            }
        });
        assert_eq!(seen.last().unwrap(), "PlaybackStopped", "{seen:?}");
    }
}
