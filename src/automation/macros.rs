//! Macro recording and playback on a [`VncSession`] (the `macros` feature).

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use super::VncSession;
use crate::error::{Result, VncError};
use crate::macro_engine::{Macro, MacroRecorder, MacroStep, Sub};

/// Maximum depth of nested groups / subroutine calls while playing a macro, so
/// a circular `CallSub` fails instead of recursing forever.
const MAX_NEST_DEPTH: usize = 32;

impl VncSession {
    // ── Macro recording & playback ────────────────────────────────────────────

    pub fn start_recording(&mut self) {
        self.recorder = Some(MacroRecorder::new());
    }

    pub fn stop_recording(&mut self, name: impl Into<String>) -> Option<Macro> {
        self.recorder.take().map(|r| r.finish(name))
    }

    /// Play a macro, including its control flow: groups, repeats, branches,
    /// subroutines, labels/jumps, and verification steps (with their
    /// `on_timeout` recovery paths). A failed verification or an unsupported
    /// step is an error — it is never silently skipped.
    ///
    /// A macro that says which screen size it was recorded at is fitted
    /// to this session's screen first.
    pub async fn play_macro(&mut self, m: &Macro) -> Result<()> {
        // The screen as it is now: a host may have changed its size since
        // the connection was made.
        let (width, height) = {
            let fb = self.client.framebuffer.read().await;
            (fb.width, fb.height)
        };
        let m = &m.fitted(width, height);
        let mut i = 0;
        while i < m.steps.len() {
            match self.exec_flow(&m.steps[i], &m.subs, 0).await? {
                None => i += 1,
                Some(label) => {
                    // A JumpTo resolves against the top-level step list.
                    let target = m
                        .steps
                        .iter()
                        .position(|s| matches!(s, MacroStep::Label { name } if *name == label))
                        .ok_or_else(|| {
                            VncError::Protocol(format!("JumpTo: label '{label}' not found"))
                        })?;
                    i = target + 1;
                }
            }
        }
        Ok(())
    }

    /// Run a list of steps; `Ok(Some(label))` means a `JumpTo` wants to leave it.
    async fn exec_list(
        &mut self,
        steps: &[MacroStep],
        subs: &[Sub],
        depth: usize,
    ) -> Result<Option<String>> {
        for step in steps {
            if let Some(label) = self.exec_flow(step, subs, depth).await? {
                return Ok(Some(label));
            }
        }
        Ok(None)
    }

    /// Run the `on_timeout` recovery steps of a failed wait/verify, or fail with
    /// `message` when the step has none.
    async fn on_timeout(
        &mut self,
        branch: &[MacroStep],
        subs: &[Sub],
        depth: usize,
        message: String,
    ) -> Result<Option<String>> {
        if branch.is_empty() {
            return Err(VncError::Protocol(message));
        }
        self.exec_list(branch, subs, depth + 1).await
    }

    /// OCR a region of a fresh frame. The OCR engine is loaded per call.
    async fn ocr_text(&self, x: u16, y: u16, w: u16, h: u16) -> Result<String> {
        self.client.request_update(true).await.ok();
        self.client.wait_for_update(200).await.ok();
        let (data, fw, fh) = {
            let fb = self.client.framebuffer.read().await;
            (fb.data.clone(), fb.width, fb.height)
        };
        let text = tokio::task::spawn_blocking(move || {
            let engine = crate::ocr::load_engine()?;
            crate::ocr::recognize_region(&engine, &data, fw, fh, x, y, w, h)
        })
        .await
        .map_err(|e| VncError::Protocol(format!("OCR task failed: {e}")))?;
        text.map_err(|e| VncError::Protocol(format!("OCR failed: {e}")))
    }

    /// Execute one step, including nested control flow. Boxed because it is
    /// async-recursive.
    fn exec_flow<'a>(
        &'a mut self,
        step: &'a MacroStep,
        subs: &'a [Sub],
        depth: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>>> + 'a>> {
        Box::pin(async move {
            if depth > MAX_NEST_DEPTH {
                return Err(VncError::Protocol(format!(
                    "maximum nesting depth ({MAX_NEST_DEPTH}) exceeded — possible circular CallSub"
                )));
            }
            match step {
                MacroStep::Label { .. } | MacroStep::Comment { .. } => Ok(None),
                MacroStep::JumpTo { label } => Ok(Some(label.clone())),
                MacroStep::Group { steps, .. } => self.exec_list(steps, subs, depth + 1).await,
                MacroStep::Repeat { count, steps } => {
                    for _ in 0..*count {
                        if let Some(label) = self.exec_list(steps, subs, depth + 1).await? {
                            return Ok(Some(label));
                        }
                    }
                    Ok(None)
                }
                MacroStep::CallSub { name } => {
                    let sub = subs.iter().find(|s| s.name == *name).ok_or_else(|| {
                        VncError::Protocol(format!("Subroutine \"{name}\" not found"))
                    })?;
                    self.exec_list(&sub.steps, subs, depth + 1).await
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
                    self.client.request_update(true).await.ok();
                    self.client.wait_for_update(200).await.ok();
                    let matched = self.pixel_matches(*x, *y, *r, *g, *b, *tolerance).await;
                    let branch = if matched { on_pass } else { on_fail };
                    self.exec_list(branch, subs, depth + 1).await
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
                    self.client.request_update(true).await.ok();
                    self.client.wait_for_update(200).await.ok();
                    let (r, g, b) = self
                        .client
                        .framebuffer
                        .read()
                        .await
                        .region_avg_color(*x, *y, *w, *h);
                    let t = *tolerance as i32;
                    let matched = (r as i32 - *expected_r as i32).abs() <= t
                        && (g as i32 - *expected_g as i32).abs() <= t
                        && (b as i32 - *expected_b as i32).abs() <= t;
                    let branch = if matched { on_pass } else { on_fail };
                    self.exec_list(branch, subs, depth + 1).await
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
                    let text = self.ocr_text(*x, *y, *w, *h).await?;
                    let branch = if text.contains(expected_text.as_str()) {
                        on_pass
                    } else {
                        on_fail
                    };
                    self.exec_list(branch, subs, depth + 1).await
                }
                MacroStep::WaitForPixel {
                    x,
                    y,
                    r,
                    g,
                    b,
                    tolerance,
                    timeout_ms,
                    on_timeout,
                } => {
                    if self
                        .wait_for_pixel(*x, *y, *r, *g, *b, *tolerance, *timeout_ms)
                        .await?
                    {
                        return Ok(None);
                    }
                    let message =
                        format!("WaitForPixel at ({x},{y}) timed out after {timeout_ms}ms");
                    self.on_timeout(on_timeout, subs, depth, message).await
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
                    on_timeout,
                } => {
                    if self
                        .wait_for_region_color(
                            *x,
                            *y,
                            *w,
                            *h,
                            *expected_r,
                            *expected_g,
                            *expected_b,
                            *tolerance,
                            *timeout_ms,
                        )
                        .await?
                    {
                        return Ok(None);
                    }
                    let message = format!(
                        "Verify region '{label}' failed: expected colour not found within {timeout_ms}ms"
                    );
                    self.on_timeout(on_timeout, subs, depth, message).await
                }
                MacroStep::VerifyRegionOcr {
                    x,
                    y,
                    w,
                    h,
                    expected_text,
                    timeout_ms,
                    label,
                    on_timeout,
                } => {
                    let deadline = Instant::now() + Duration::from_millis(*timeout_ms);
                    let mut last;
                    loop {
                        last = self.ocr_text(*x, *y, *w, *h).await?;
                        if last.contains(expected_text.as_str()) {
                            return Ok(None);
                        }
                        if Instant::now() >= deadline {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    let message = format!(
                        "OCR verify '{label}' timed out: expected \"{expected_text}\", last read \"{last}\""
                    );
                    self.on_timeout(on_timeout, subs, depth, message).await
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
                    on_timeout,
                } => {
                    use base64::Engine as _;
                    let reference = base64::engine::general_purpose::STANDARD
                        .decode(reference_png)
                        .ok()
                        .filter(|png| !png.is_empty())
                        .and_then(|png| image::load_from_memory(&png).ok())
                        .ok_or_else(|| {
                            VncError::Protocol(format!(
                                "Image verify '{label}': no usable reference image"
                            ))
                        })?
                        .to_rgba8();
                    let deadline = Instant::now() + Duration::from_millis(*timeout_ms);
                    loop {
                        // Never wait past the step's own time; a picture
                        // that comes later is not in time.
                        let left = deadline.saturating_duration_since(Instant::now());
                        // A host that is gone is an error, not a screen
                        // to compare; one that has nothing new is fine.
                        self.client.request_update(true).await?;
                        let wait = left.min(Duration::from_millis(200)).as_millis() as u64;
                        self.client.wait_for_update(wait.max(1)).await.ok();
                        if !self.client.is_connected() {
                            return Err(VncError::ConnectionClosed);
                        }
                        let alike = {
                            let fb = self.client.framebuffer.read().await;
                            crate::bridge::playback::region_image_matches(
                                &fb.data, fb.width, fb.height, *x, *y, *w, *h, &reference,
                                *tolerance, *match_pct,
                            )
                        };
                        if alike {
                            return Ok(None);
                        }
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        tokio::time::sleep(left.min(Duration::from_millis(100))).await;
                    }
                    let message =
                        format!("Image verify '{label}' failed: not seen within {timeout_ms}ms");
                    self.on_timeout(on_timeout, subs, depth, message).await
                }
                leaf => {
                    self.execute_step(leaf.clone()).await?;
                    Ok(None)
                }
            }
        })
    }

    /// Execute one *leaf* step (input, screenshot, wait). Control-flow and
    /// verification steps need a macro context — use [`Self::play_macro`].
    pub async fn execute_step(&mut self, step: MacroStep) -> Result<()> {
        match step {
            MacroStep::Click { x, y } => self.click(x, y).await?,
            MacroStep::DoubleClick { x, y } => self.double_click(x, y).await?,
            MacroStep::RightClick { x, y } => self.right_click(x, y).await?,
            MacroStep::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => self.drag(from_x, from_y, to_x, to_y).await?,
            MacroStep::TypeText { text } => self.type_text(&text).await?,
            MacroStep::KeyPress { keysym } => self.key_press(keysym).await?,
            MacroStep::KeyCombo { modifiers, key } => self.key_combo(&modifiers, key).await?,
            MacroStep::Screenshot { path } => self
                .save_screenshot(&path)
                .await
                .map_err(|e| VncError::Protocol(e.to_string()))?,
            MacroStep::WaitMs { ms } => tokio::time::sleep(Duration::from_millis(ms)).await,
            MacroStep::Comment { .. } | MacroStep::Label { .. } => {}
            other => {
                return Err(VncError::Protocol(format!(
                    "{other:?} is a control-flow or verification step; run it through play_macro"
                )));
            }
        }
        Ok(())
    }

    // ── Internal ──────────────────────────────────────────────────────────────

    pub(super) fn rec(&mut self, step: MacroStep) {
        if let Some(r) = &mut self.recorder {
            r.record(step);
        }
    }
}
