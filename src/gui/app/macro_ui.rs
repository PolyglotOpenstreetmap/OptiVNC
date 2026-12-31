//! Macro recording, playback and editing UI (the `macros` feature). The core
//! session UI in the parent module calls into the hooks below.

use base64::Engine as _;
use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Rect, RichText, Sense, Stroke, vec2,
};

use super::OptiVncApp;
use crate::bridge::{BridgeEvent, VncCommand};
use crate::gui::overlay::{DragState, RegionStatus, VerifyOverlay, screen_to_vnc};
use crate::input::keysym;
use crate::macro_engine::{Macro, MacroStep, Sub, fit_area};

#[derive(PartialEq)]
enum Mode {
    /// Mouse events are forwarded to the VNC server
    Normal,
    /// Left-drag draws a verify region
    DrawVerify,
}

#[derive(PartialEq, Default)]
enum VerifyMode {
    #[default]
    Color,
    Ocr,
    Image,
}
// ── Flow-panel drill-down context ────────────────────────────────────────────

/// What the flow panel is currently viewing.  `None` means the top-level macro.
#[derive(Clone, Debug, PartialEq)]
enum FlowSubView {
    /// A named subroutine (shows that sub's internal steps).
    Sub(String),
    /// A `Group` step at this index in the top-level step list.
    Group(usize),
    /// A `Repeat` step at this index in the top-level step list.
    Repeat(usize),
}

// ── Branch editor context ─────────────────────────────────────────────────────

/// Identifies which nested `Vec<MacroStep>` the branch editor is currently operating on.
#[derive(Clone, Debug, PartialEq)]
enum BranchCtx {
    GroupSteps(usize),  // steps[i].steps
    RepeatSteps(usize), // steps[i].steps  (for Repeat)
    IfPass(usize),      // steps[i].on_pass
    IfFail(usize),      // steps[i].on_fail
    OnTimeout(usize),   // steps[i].on_timeout
    SubSteps(usize),    // subs[i].steps
}

impl BranchCtx {
    fn title(&self, steps: &[MacroStep], subs: &[Sub]) -> String {
        let step = |i: &usize| {
            let step = steps.get(*i).map(fmt_step).unwrap_or_default();
            step.chars().take(24).collect::<String>()
        };
        match self {
            BranchCtx::GroupSteps(i) => match steps.get(*i) {
                Some(MacroStep::Group { name, .. }) => format!("◆ {name} — child steps"),
                _ => "Group — child steps".into(),
            },
            BranchCtx::RepeatSteps(i) => match steps.get(*i) {
                Some(MacroStep::Repeat { count, .. }) => format!("↺ Repeat ×{count} — loop body"),
                _ => "Repeat — loop body".into(),
            },
            BranchCtx::IfPass(i) => format!("✓ On Pass  ({})", step(i)),
            BranchCtx::IfFail(i) => format!("✗ On Fail  ({})", step(i)),
            BranchCtx::OnTimeout(i) => format!("⏱ On Timeout  ({})", step(i)),
            BranchCtx::SubSteps(i) => format!(
                "Sub «{}»",
                subs.get(*i).map(|s| s.name.as_str()).unwrap_or("?")
            ),
        }
    }

    fn get_steps<'a>(&self, steps: &'a [MacroStep], subs: &'a [Sub]) -> &'a [MacroStep] {
        match self {
            BranchCtx::GroupSteps(i) => {
                if let Some(MacroStep::Group { steps: s, .. }) = steps.get(*i) {
                    s
                } else {
                    &[]
                }
            }
            BranchCtx::RepeatSteps(i) => {
                if let Some(MacroStep::Repeat { steps: s, .. }) = steps.get(*i) {
                    s
                } else {
                    &[]
                }
            }
            BranchCtx::IfPass(i) => match steps.get(*i) {
                Some(MacroStep::IfPixelMatch { on_pass, .. }) => on_pass,
                Some(MacroStep::IfRegionMatch { on_pass, .. }) => on_pass,
                Some(MacroStep::IfOcrContains { on_pass, .. }) => on_pass,
                _ => &[],
            },
            BranchCtx::IfFail(i) => match steps.get(*i) {
                Some(MacroStep::IfPixelMatch { on_fail, .. }) => on_fail,
                Some(MacroStep::IfRegionMatch { on_fail, .. }) => on_fail,
                Some(MacroStep::IfOcrContains { on_fail, .. }) => on_fail,
                _ => &[],
            },
            BranchCtx::OnTimeout(i) => match steps.get(*i) {
                Some(MacroStep::VerifyRegion { on_timeout, .. }) => on_timeout,
                Some(MacroStep::VerifyRegionOcr { on_timeout, .. }) => on_timeout,
                Some(MacroStep::VerifyRegionImage { on_timeout, .. }) => on_timeout,
                Some(MacroStep::WaitForPixel { on_timeout, .. }) => on_timeout,
                _ => &[],
            },
            BranchCtx::SubSteps(i) => subs.get(*i).map(|s| s.steps.as_slice()).unwrap_or(&[]),
        }
    }

    fn set_steps(
        &self,
        steps: &mut [MacroStep],
        subs: &mut [Sub],
        new_steps: Vec<MacroStep>,
    ) {
        match self {
            BranchCtx::GroupSteps(i) => {
                if let Some(MacroStep::Group { steps: s, .. }) = steps.get_mut(*i) {
                    *s = new_steps;
                }
            }
            BranchCtx::RepeatSteps(i) => {
                if let Some(MacroStep::Repeat { steps: s, .. }) = steps.get_mut(*i) {
                    *s = new_steps;
                }
            }
            BranchCtx::IfPass(i) => match steps.get_mut(*i) {
                Some(MacroStep::IfPixelMatch { on_pass, .. }) => *on_pass = new_steps,
                Some(MacroStep::IfRegionMatch { on_pass, .. }) => *on_pass = new_steps,
                Some(MacroStep::IfOcrContains { on_pass, .. }) => *on_pass = new_steps,
                _ => {}
            },
            BranchCtx::IfFail(i) => match steps.get_mut(*i) {
                Some(MacroStep::IfPixelMatch { on_fail, .. }) => *on_fail = new_steps,
                Some(MacroStep::IfRegionMatch { on_fail, .. }) => *on_fail = new_steps,
                Some(MacroStep::IfOcrContains { on_fail, .. }) => *on_fail = new_steps,
                _ => {}
            },
            BranchCtx::OnTimeout(i) => match steps.get_mut(*i) {
                Some(MacroStep::VerifyRegion { on_timeout, .. }) => *on_timeout = new_steps,
                Some(MacroStep::VerifyRegionOcr { on_timeout, .. }) => *on_timeout = new_steps,
                Some(MacroStep::VerifyRegionImage { on_timeout, .. }) => *on_timeout = new_steps,
                Some(MacroStep::WaitForPixel { on_timeout, .. }) => *on_timeout = new_steps,
                _ => {}
            },
            BranchCtx::SubSteps(i) => {
                if let Some(s) = subs.get_mut(*i) {
                    s.steps = new_steps;
                }
            }
        }
    }
}

/// Every list of steps a step can have, seen from the step alone.
const OWN_LISTS: [BranchCtx; 5] = [
    BranchCtx::GroupSteps(0),
    BranchCtx::RepeatSteps(0),
    BranchCtx::IfPass(0),
    BranchCtx::IfFail(0),
    BranchCtx::OnTimeout(0),
];

/// Give `new`, made in the step dialog, the steps inside the step it
/// replaces: the dialog does not show those.
fn keep_children(new: &mut MacroStep, old: &MacroStep) {
    for list in OWN_LISTS {
        let steps = list.get_steps(std::slice::from_ref(old), &[]).to_vec();
        list.set_steps(std::slice::from_mut(new), &mut [], steps);
    }
}

// ── Step editor ───────────────────────────────────────────────────────────────

const STEP_TYPE_NAMES: &[&str] = &[
    "Click",
    "Double-click",
    "Right-click",
    "Drag", // 0-3
    "Type text",
    "Key press",
    "Key combo", // 4-6
    "Wait (ms)",
    "Wait for pixel", // 7-8
    "Verify region (color)",
    "Verify region (OCR)", // 9-10
    "Screenshot",
    "Comment",
    "Group", // 11-13
    "If pixel matches",
    "If region matches",
    "If OCR contains",       // 14-16
    "Call subroutine",       // 17
    "Label (anchor)",        // 18
    "Jump to label",         // 19
    "Verify region (image)", // 20
    "Repeat N times",        // 21
];

#[derive(Default, Clone)]
struct StepDraft {
    type_idx: usize,
    // Coordinates
    x: String,
    y: String,
    from_x: String,
    from_y: String,
    to_x: String,
    to_y: String,
    // Region size
    w: String,
    h: String,
    // Text / name / path  (TypeText.text, Comment.text, Group.name)
    text: String,
    path: String,
    // Timing
    ms: String,
    timeout_ms: String,
    // Key
    keysym_str: String,
    modifiers_str: String,
    // Pixel / region colours
    r: String,
    g: String,
    b: String,
    expected_r: String,
    expected_g: String,
    expected_b: String,
    tolerance: String,
    // Verify metadata
    label: String,
    expected_text: String,
    // VerifyRegionImage
    reference_png: String, // base64-encoded PNG captured from VNC frame
    match_pct: String,     // "0.95"
    // Repeat
    count: String, // iteration count
}

impl StepDraft {
    fn for_type(type_idx: usize) -> Self {
        let mut d = StepDraft {
            type_idx,
            ..Default::default()
        };
        match type_idx {
            7 => d.ms = "500".into(),
            8 => {
                d.tolerance = "10".into();
                d.timeout_ms = "5000".into();
            }
            9 => {
                d.tolerance = "20".into();
                d.timeout_ms = "3000".into();
            }
            10 => d.timeout_ms = "5000".into(),
            14 => d.tolerance = "10".into(),
            15 => d.tolerance = "20".into(),
            20 => {
                d.tolerance = "10".into();
                d.match_pct = "0.95".into();
                d.timeout_ms = "3000".into();
            }
            21 => d.count = "3".into(),
            _ => {}
        }
        d
    }
}


/// Per-session recorder / player / editor state (`VncSession::mac`).
pub(super) struct MacroState {
    // ── Macro ─────────────────────────────────────────────────────────────────
    macro_name: String,
    steps: Vec<MacroStep>,
    overlays: Vec<VerifyOverlay>,
    /// Named reusable subroutines (CallSub steps refer to these by name).
    subs: Vec<Sub>,
    /// The macro as it was last saved or loaded.
    saved: Option<Macro>,
    /// Show the question before a load replaces unsaved steps.
    confirm_load: bool,
    /// Pending name for the "add subroutine" input field.
    new_sub_name: String,

    // ── Recording ─────────────────────────────────────────────────────────────
    recording: bool,
    /// Timestamp of the last recorded step — used to insert WaitMs timing gaps
    last_recorded_at: Option<std::time::Instant>,

    // ── Playback ──────────────────────────────────────────────────────────────
    pub(super) playing: bool,
    /// Set to drop what is left of the macro being played (see
    /// `VncCommand::PlayMacro`); each playback gets its own.
    pub(super) play_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// A playback was started and its last event (done, stopped or failed)
    /// has not come back yet. Play stays off until it has, so that event
    /// can never be taken for the end of a newer playback.
    pub(super) play_ending: bool,
    play_status: String,
    /// Index of the step currently executing during playback
    playing_step: Option<usize>,

    // ── Interaction mode ──────────────────────────────────────────────────────
    mode: Mode,
    drag: Option<DragState>,
    /// Where the left button went down for the drag on the remote.
    pub(super) drag_from: (u16, u16),
    // ── Label dialog ──────────────────────────────────────────────────────────
    pending_region: Option<(u16, u16, u16, u16)>,
    /// The size of the remote screen `pending_region` was drawn on.
    pending_size: (u16, u16),
    pending_label: String,
    pending_verify_mode: VerifyMode,
    /// Text recognized (or edited) for the pending OCR verify step
    pending_ocr_text: String,
    /// `Some` after a scan attempt: path to the saved debug PNG
    ocr_debug_path: Option<String>,
    /// `true` after a scan attempt that returned no text (so we can distinguish
    /// "not yet run" from "ran but found nothing")
    ocr_ran_empty: bool,

    // ── Sidebar selection & multi-select ──────────────────────────────────────
    selected_step: Option<usize>,
    /// Anchor for shift-click range selection.
    range_anchor: Option<usize>,
    /// When Some((lo, hi)), show the "name this subroutine" dialog.
    pending_sub_group: Option<(usize, usize)>,
    pending_sub_name: String,

    // ── Branch editor ─────────────────────────────────────────────────────────
    branch_editor_open: bool,
    branch_ctx: Option<BranchCtx>,
    branch_sel: Option<usize>,
    /// When true the step-editor dialog writes into the branch instead of main steps.
    branch_edit_mode: bool,

    // ── Playback control ──────────────────────────────────────────────────────
    play_paused: bool,
    play_paused_reason: String,

    // ── Recording resolution (stored so playback can scale coordinates) ───────
    record_w: u16,
    record_h: u16,

    // ── Step editor ───────────────────────────────────────────────────────────
    step_editor_open: bool,
    /// `Some(i)` = editing existing step i (of the branch in
    /// `branch_edit_mode`); `None` = adding a new step
    edit_target: Option<usize>,
    step_draft: StepDraft,

    // ── Flow-graph view ───────────────────────────────────────────────────────
    /// When true, the right panel shows the visual flowchart instead of the
    /// plain step list.
    flow_view: bool,
    /// Wall-clock instant when the current playback step began (for countdown).
    playback_step_start: Option<std::time::Instant>,
    /// `Some` when the flow panel is drilling into a subroutine or Group.
    flow_sub_view: Option<FlowSubView>,
    /// Selected step index inside the current `flow_sub_view` (None = top-level selection).
    flow_sub_selected: Option<usize>,
}

impl Default for MacroState {
    fn default() -> Self {
        Self {
            macro_name: "untitled".into(),
            steps: Vec::new(),
            overlays: Vec::new(),
            subs: Vec::new(),
            saved: None,
            confirm_load: false,
            new_sub_name: String::new(),
            recording: false,
            last_recorded_at: None,
            playing: false,
            play_stop: Default::default(),
            play_ending: false,
            play_status: String::new(),
            playing_step: None,
            mode: Mode::Normal,
            drag: None,
            drag_from: (0, 0),
            pending_region: None,
            pending_size: (0, 0),
            pending_label: String::new(),
            pending_verify_mode: VerifyMode::Color,
            pending_ocr_text: String::new(),
            ocr_debug_path: None,
            ocr_ran_empty: false,
            selected_step: None,
            range_anchor: None,
            pending_sub_group: None,
            pending_sub_name: String::new(),
            branch_editor_open: false,
            branch_ctx: None,
            branch_sel: None,
            branch_edit_mode: false,
            play_paused: false,
            play_paused_reason: String::new(),
            record_w: 0,
            record_h: 0,
            step_editor_open: false,
            edit_target: None,
            step_draft: StepDraft::default(),
            flow_view: true,
            playback_step_start: None,
            flow_sub_view: None,
            flow_sub_selected: None,
        }
    }
}

impl MacroState {
    /// Stop a playing (or paused) macro: nothing more of it is sent after
    /// the step it is at. Returns whether one was playing.
    pub(super) fn stop_playback(&mut self) -> bool {
        if !self.playing {
            return false;
        }
        self.play_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.playing = false;
        self.play_paused = false;
        self.playing_step = None;
        self.playback_step_start = None;
        true
    }

    /// The macro in the editor.
    fn to_macro(&self) -> Macro {
        Macro {
            name: self.macro_name.clone(),
            steps: self.steps.clone(),
            record_w: self.record_w,
            record_h: self.record_h,
            subs: self.subs.clone(),
        }
    }

    fn unsaved(&self) -> bool {
        !(self.steps.is_empty() && self.subs.is_empty())
            && self.saved.as_ref() != Some(&self.to_macro())
    }

    fn has_sub(&self, name: &str) -> bool {
        self.subs.iter().any(|sub| sub.name == name)
    }

    fn free_sub_name(&self) -> String {
        let mut n = self.subs.len() + 1;
        while self.has_sub(&format!("Sub{n}")) {
            n += 1;
        }
        format!("Sub{n}")
    }

    /// Why steps `lo..=hi` cannot become a subroutine called `name`.
    fn extract_problem(&self, lo: usize, hi: usize, name: &str) -> Option<String> {
        if name.is_empty() {
            return Some("The subroutine needs a name.".into());
        }
        if self.has_sub(name) {
            return Some(format!("There is already a subroutine called {name}."));
        }
        // A jump only finds labels in the main steps.
        self.steps[lo..=hi].iter().find_map(|step| match step {
            MacroStep::Label { name }
                if jumps_to(&self.steps, name)
                    || self.subs.iter().any(|sub| jumps_to(&sub.steps, name)) =>
            {
                Some(format!("The label {name} is jumped to, so it has to stay in the main steps."))
            }
            _ => None,
        })
    }

    /// Open the step dialog, to change step `target` or to add one. With
    /// `in_branch` the step is one of the list `branch_ctx`.
    fn open_step_editor(&mut self, draft: StepDraft, target: Option<usize>, in_branch: bool) {
        self.step_draft = draft;
        self.edit_target = target;
        self.branch_edit_mode = in_branch;
        self.step_editor_open = true;
    }

    fn close_step_editor(&mut self) {
        self.step_editor_open = false;
        self.edit_target = None;
        self.branch_edit_mode = false;
    }

    /// Open the window with the steps inside a step or subroutine.
    fn open_branch_editor(&mut self, ctx: BranchCtx) {
        if self.branch_edit_mode {
            // It was for the list shown until now.
            self.close_step_editor();
        }
        self.branch_ctx = Some(ctx);
        self.branch_editor_open = true;
        self.branch_sel = None;
    }

    fn close_branch_editor(&mut self) {
        if self.branch_edit_mode {
            self.close_step_editor();
        }
        self.branch_ctx = None;
        self.branch_editor_open = false;
        self.branch_sel = None;
    }

    /// Replace the steps inside a step or subroutine. A dialog open on one
    /// of them closes, as they may be renumbered.
    fn set_branch(&mut self, ctx: &BranchCtx, steps: Vec<MacroStep>) {
        if self.branch_edit_mode {
            self.close_step_editor();
        }
        if self.branch_ctx.as_ref() == Some(ctx) {
            self.branch_sel = self.branch_sel.filter(|sel| *sel < steps.len());
        }
        self.flow_sub_selected = None;
        ctx.set_steps(&mut self.steps, &mut self.subs, steps);
    }

    fn select(&mut self, step: Option<usize>) {
        self.selected_step = step;
        self.range_anchor = step;
    }

    /// The main steps (or subroutines) were renumbered or replaced: close
    /// all that is open on one of them. `selected` is the step to select.
    fn forget_positions(&mut self, selected: Option<usize>) {
        self.close_step_editor();
        self.close_branch_editor();
        self.pending_sub_group = None;
        self.flow_sub_view = None;
        self.flow_sub_selected = None;
        self.select(selected);
    }

    /// Give the areas drawn on the screen the new number of their step, or
    /// drop them when it is gone.
    fn renumber_overlays(&mut self, new: impl Fn(usize) -> Option<usize>) {
        self.overlays.retain_mut(|o| new(o.step_idx).map(|i| o.step_idx = i).is_some());
    }

    fn insert_step(&mut self, at: usize, step: MacroStep) {
        self.steps.insert(at, step);
        self.renumber_overlays(|i| Some(if i >= at { i + 1 } else { i }));
        self.forget_positions(Some(at));
    }

    fn delete_step(&mut self, at: usize) {
        self.steps.remove(at);
        self.renumber_overlays(|i| match i {
            i if i == at => None,
            i if i > at => Some(i - 1),
            i => Some(i),
        });
        let selected = match self.selected_step {
            Some(s) if s == at => at.checked_sub(1),
            Some(s) if s > at => Some(s - 1),
            other => other,
        };
        self.forget_positions(selected);
    }

    /// Swap two steps; `to` is where the selected one goes.
    fn move_step(&mut self, from: usize, to: usize) {
        self.steps.swap(from, to);
        self.renumber_overlays(|i| match i {
            i if i == from => Some(to),
            i if i == to => Some(from),
            i => Some(i),
        });
        self.forget_positions(Some(to));
    }

    /// Put what was filled in in the step dialog where it belongs.
    fn apply_step(&mut self, mut step: MacroStep) {
        if self.branch_edit_mode {
            let Some(ctx) = self.branch_ctx.clone() else {
                return;
            };
            let mut working = ctx.get_steps(&self.steps, &self.subs).to_vec();
            if let Some(idx) = self.edit_target {
                keep_children(&mut step, &working[idx]);
                working[idx] = step;
                ctx.set_steps(&mut self.steps, &mut self.subs, working);
            } else {
                let at = self.branch_sel.map_or(working.len(), |s| (s + 1).min(working.len()));
                working.insert(at, step);
                self.set_branch(&ctx, working);
                self.branch_sel = Some(at);
                if self.flow_branch().as_ref() == Some(&ctx) {
                    self.flow_sub_selected = Some(at);
                }
            }
        } else if let Some(idx) = self.edit_target {
            // Cascade-rename: if a Label's name changed, update all
            // JumpTo steps (everywhere) that pointed to the old name.
            if let (MacroStep::Label { name: new }, MacroStep::Label { name: old }) =
                (&step, &self.steps[idx])
                && new != old
            {
                let old = old.clone();
                rename_label_references(&mut self.steps, &old, new);
                for sub in &mut self.subs {
                    rename_label_references(&mut sub.steps, &old, new);
                }
            }
            keep_children(&mut step, &self.steps[idx]);
            let old = std::mem::replace(&mut self.steps[idx], step);
            if std::mem::discriminant(&old) != std::mem::discriminant(&self.steps[idx]) {
                // A window with the steps inside it has nothing to show now.
                self.forget_positions(Some(idx));
            }
        } else {
            let at = self.selected_step.map_or(self.steps.len(), |s| (s + 1).min(self.steps.len()));
            self.insert_step(at, step);
        }
    }

    /// The list of steps the flow panel shows, if not the main one.
    fn flow_branch(&self) -> Option<BranchCtx> {
        match self.flow_sub_view.as_ref()? {
            FlowSubView::Sub(name) => {
                self.subs.iter().position(|sub| &sub.name == name).map(BranchCtx::SubSteps)
            }
            FlowSubView::Group(i) => Some(BranchCtx::GroupSteps(*i)),
            FlowSubView::Repeat(i) => Some(BranchCtx::RepeatSteps(*i)),
        }
    }

    /// Insert a step into the list of steps the flow panel shows.
    fn insert_in_flow(&mut self, at: usize, step: MacroStep) {
        if let Some(ctx) = self.flow_branch() {
            let mut branch = ctx.get_steps(&self.steps, &self.subs).to_vec();
            let at = at.min(branch.len());
            branch.insert(at, step);
            self.set_branch(&ctx, branch);
            if self.branch_ctx.as_ref() == Some(&ctx) {
                // The window with the same steps stays on the step it was on.
                self.branch_sel = self.branch_sel.map(|sel| if sel >= at { sel + 1 } else { sel });
            }
            self.flow_sub_selected = Some(at);
        } else {
            let at = at.min(self.steps.len());
            self.insert_step(at, step);
        }
    }

    pub(super) fn halt(&mut self) {
        self.recording = false;
        self.playing = false;
        self.play_paused = false;
    }

    /// Stop recording and playback because the macro module is switched
    /// off. Nothing of a playing macro is sent after the step it is at,
    /// also when it has not started yet. The macro in the editor stays as
    /// it is, with the steps recorded so far. Returns what to tell the
    /// user, if anything was stopped.
    pub(super) fn switch_off(&mut self) -> Option<String> {
        let stopped = if self.recording {
            Some(format!("Recorded {} steps", self.steps.len()))
        } else if self.playing {
            Some("Playback stopped".into())
        } else {
            None
        };
        self.play_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.halt();
        self.playing_step = None;
        self.playback_step_start = None;
        self.mode = Mode::Normal;
        self.drag = None;
        stopped
    }
}

impl OptiVncApp {
    // ── Hooks called from the core session UI ────────────────────────────────

    /// Record / playback / save / load controls, appended to the toolbar row.
    pub(super) fn macro_toolbar(&mut self, ui: &mut egui::Ui, connected: bool) {
            ui.separator();

            // Record
            if self.s.mac.recording {
                if ui
                    .button(RichText::new("■ Stop Recording").color(Color32::LIGHT_RED))
                    .clicked()
                {
                    self.s.mac.recording = false;
                    self.s.mac.mode = Mode::Normal;
                    self.s.status = format!("Recorded {} steps", self.s.mac.steps.len());
                }
            } else {
                if ui
                    .add_enabled(
                        connected,
                        egui::Button::new(
                            RichText::new("● Record").color(Color32::from_rgb(220, 60, 60)),
                        ),
                    )
                    .clicked()
                {
                    self.s.mac.recording = true;
                    self.s.mac.last_recorded_at = None;
                    self.fit_to_screen();
                    // Do NOT clear steps — new steps are appended after the existing ones
                    self.s.mac.select(self.s.mac.steps.len().checked_sub(1));
                    self.s.status = "Recording… (appending)".into();
                }
            }

            // Play / pause / stop controls
            if self.s.mac.playing {
                if self.s.mac.play_paused {
                    // Paused (user-requested or step failed) — offer Resume / Skip / Abort
                    if ui.button("▶ Resume").clicked() {
                        self.s.send_cmd(VncCommand::PlayResume).ok();
                        self.s.mac.play_paused = false;
                        self.s.status = "Resuming…".into();
                    }
                    if ui.button("⏭ Skip").clicked() {
                        self.s.send_cmd(VncCommand::PlaySkip).ok();
                        self.s.mac.play_paused = false;
                        self.s.status = "Skipping step…".into();
                    }
                    if ui
                        .button(RichText::new("■ Abort").color(Color32::from_rgb(220, 80, 80)))
                        .clicked()
                    {
                        self.s.stop_macro();
                        self.s.status = "Playback aborted".into();
                    }
                    // Show the pause reason inline
                    if !self.s.mac.play_paused_reason.is_empty() {
                        ui.colored_label(
                            Color32::from_rgb(255, 200, 50),
                            format!("⚠ {}", self.s.mac.play_paused_reason),
                        );
                    }
                } else {
                    // Actively running — offer Pause and Stop
                    if ui.button("⏸ Pause").clicked() {
                        self.s.send_cmd(VncCommand::PlayPause).ok();
                    }
                    if ui
                        .button(RichText::new("■ Stop").color(Color32::from_rgb(220, 80, 80)))
                        .clicked()
                    {
                        self.s.stop_macro();
                        self.s.status = "Playback stopped".into();
                    }
                }
            } else {
                if ui
                    .add_enabled(
                        connected && !self.s.mac.steps.is_empty() && !self.s.mac.play_ending,
                        egui::Button::new("▶ Play"),
                    )
                    .clicked()
                {
                    self.start_playback();
                }
            }

            ui.separator();

            // Add Verify Region (only while recording)
            if self.s.mac.recording {
                let drawing = self.s.mac.mode == Mode::DrawVerify;
                if ui
                    .add(egui::Button::new(
                        RichText::new(if drawing {
                            "✔ Drawing…"
                        } else {
                            "+ Verify Region"
                        })
                        .color(if drawing {
                            Color32::YELLOW
                        } else {
                            Color32::WHITE
                        }),
                    ))
                    .clicked()
                {
                    self.s.mac.mode = if drawing {
                        Mode::Normal
                    } else {
                        Mode::DrawVerify
                    };
                }
            }

            ui.separator();

            // Save / Load
            if ui.button("💾 Save").clicked() {
                let default_name = format!("{}.json", self.s.mac.macro_name);
                if let Some(path) = ask_for_file(Some(&default_name)) {
                    let path_str = path.to_string_lossy().to_string();
                    let m = self.s.mac.to_macro();
                    match m.save(&path_str) {
                        Ok(_) => {
                            self.s.status = format!("Saved → {path_str}");
                            if types_text(&m.steps) || m.subs.iter().any(|s| types_text(&s.steps)) {
                                self.s.status += "  ⚠ Typed text is in the file as it is, also a password";
                            }
                            self.s.mac.saved = Some(m);
                        }
                        Err(e) => self.s.status = format!("Save error: {e}"),
                    }
                }
            }

            if ui.button("📂 Load").clicked() {
                if self.s.mac.unsaved() {
                    self.s.mac.confirm_load = true;
                } else {
                    self.load_macro();
                }
            }
    }

    /// Ask for a macro file and put that macro in the editor.
    fn load_macro(&mut self) {
        let Some(path) = ask_for_file(None) else {
            return;
        };
        match Macro::load(path.to_str().unwrap_or("")) {
            Ok(m) => {
                self.s.mac.macro_name = m.name.clone();
                self.s.mac.steps = m.steps.clone();
                self.s.mac.record_w = m.record_w;
                self.s.mac.record_h = m.record_h;
                self.s.mac.subs = m.subs.clone();
                self.s.mac.saved = Some(m);
                self.s.mac.overlays.clear();
                self.s.mac.forget_positions(None);
                self.s.status = format!("Loaded \"{}\"", self.s.mac.macro_name);
            }
            Err(e) => self.s.status = format!("Load error: {e}"),
        }
    }

    /// Asks before a load replaces steps that are in no file.
    fn confirm_load_dialog(&mut self, ctx: &egui::Context) {
        if !self.s.mac.confirm_load {
            return;
        }
        egui::Window::new("Load another macro?")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("The macro in the editor has changes that are not saved. Loading another one drops them.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Load another").clicked() {
                        self.s.mac.confirm_load = false;
                        self.load_macro();
                    }
                    if ui.button("Cancel").clicked() {
                        self.s.mac.confirm_load = false;
                    }
                });
            });
    }

    /// Right-hand panel: the step list or the flow graph.
    pub(super) fn macro_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("sidebar")
            .min_size(240.0)
            .default_size(280.0)
            .show(ui, |ui| {
                // Tab bar
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.s.mac.flow_view, false, RichText::new("☰ List"));
                    ui.selectable_value(&mut self.s.mac.flow_view, true, RichText::new("⬡ Flow"));
                });
                ui.separator();

                if self.s.mac.flow_view {
                    self.flow_panel(ui);
                } else {
                    self.sidebar(ui);
                }
            });
    }

    /// Floating macro dialogs and editor windows.
    pub(super) fn macro_dialogs(&mut self, ctx: &egui::Context) {
        // Floating label dialog
        self.label_dialog(ctx);

        // Floating step editor
        self.step_editor(ctx);

        // Branch / sub editor window
        self.branch_editor(ctx);

        // "Name this subroutine" modal
        self.sub_name_dialog(ctx);

        self.confirm_load_dialog(ctx);
    }

    /// Verify regions, click targets and playback progress over the VNC image.
    pub(super) fn paint_macro_overlays(&self, ui: &egui::Ui, painter: &egui::Painter, img: Rect) {
        // ── Overlays ──────────────────────────────────────────────────────────
        // Verify-region overlays (always show, dimmed when not the selected step)
        for o in &self.s.mac.overlays {
            o.draw(painter, img, self.s.vnc_w, self.s.vnc_h);
        }

        // Drag preview for new region
        if let Some(d) = &self.s.mac.drag {
            d.draw_preview(painter, img, self.s.vnc_w, self.s.vnc_h);
        }

        // ── Click-target dots (design + recording modes) ───────────────────
        // Show numbered dots for every click-type step in the macro.
        // Selected step gets a larger brighter dot; others are small and faint.
        if !self.s.mac.playing {
            let sx = img.width() / self.s.vnc_w as f32;
            let sy = img.height() / self.s.vnc_h as f32;
            for (i, step) in self.s.mac.steps.iter().enumerate() {
                if let Some((cx, cy)) = click_pos(step) {
                    let sp = img.min + vec2(cx as f32 * sx, cy as f32 * sy);
                    let sel = self.s.mac.selected_step == Some(i);
                    let (r, col) = if sel {
                        (7.0_f32, Color32::from_rgba_unmultiplied(255, 90, 0, 230))
                    } else {
                        (4.0_f32, Color32::from_rgba_unmultiplied(100, 160, 255, 160))
                    };
                    painter.circle_filled(sp, r, col);
                    painter.circle_stroke(
                        sp,
                        r,
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 120)),
                    );
                    painter.text(
                        sp + vec2(r + 2.0, -8.0),
                        Align2::LEFT_TOP,
                        format!("{}", i + 1),
                        FontId::proportional(9.5),
                        Color32::WHITE,
                    );
                }
            }
        }

        // ── Playback active-step overlay ───────────────────────────────────
        if let (true, Some(idx)) = (self.s.mac.playing, self.s.mac.playing_step) {
            let time = ui.ctx().input(|i| i.time);
            let elapsed_ms = self
                .s.mac.playback_step_start
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0);
            let pulse_t = (time * 4.0).sin() as f32 * 0.4 + 0.6;
            let sx = img.width() / self.s.vnc_w as f32;
            let sy = img.height() / self.s.vnc_h as f32;

            if let Some(step) = self.s.mac.steps.get(idx) {
                match step {
                    // ── Verify / wait-for-region: box + countdown ──────────
                    MacroStep::VerifyRegion {
                        x,
                        y,
                        w,
                        h,
                        timeout_ms,
                        label,
                        ..
                    }
                    | MacroStep::VerifyRegionOcr {
                        x,
                        y,
                        w,
                        h,
                        timeout_ms,
                        label,
                        ..
                    }
                    | MacroStep::VerifyRegionImage {
                        x,
                        y,
                        w,
                        h,
                        timeout_ms,
                        label,
                        ..
                    } => {
                        let min = img.min + vec2(*x as f32 * sx, *y as f32 * sy);
                        let sz = vec2(*w as f32 * sx, *h as f32 * sy);
                        let r = Rect::from_min_size(min, sz);

                        let border_g = lerp_u8(130, 255, pulse_t);
                        let border = Color32::from_rgb(255, border_g, 30);
                        painter.rect_filled(
                            r,
                            CornerRadius::ZERO,
                            Color32::from_rgba_unmultiplied(255, 200, 0, 25),
                        );
                        painter.rect_stroke(
                            r,
                            CornerRadius::ZERO,
                            Stroke::new(2.5, border),
                            egui::StrokeKind::Middle,
                        );

                        // Countdown timer bar at bottom of region
                        if *timeout_ms > 0 {
                            let remaining = timeout_ms.saturating_sub(elapsed_ms);
                            let pct = (remaining as f32 / *timeout_ms as f32).clamp(0.0, 1.0);
                            let bar_h = 4.0_f32;
                            let bar_rect = Rect::from_min_size(
                                r.left_bottom() - vec2(0.0, bar_h),
                                vec2(r.width() * pct, bar_h),
                            );
                            let bar_col = timer_bar_color(pct);
                            painter.rect_filled(bar_rect, CornerRadius::same(2), bar_col);

                            let timer_text = format!("{:.1}s", remaining as f64 / 1000.0);
                            let display = if label.is_empty() {
                                timer_text
                            } else {
                                format!("{label}  {}", timer_text)
                            };
                            painter.text(
                                r.min + vec2(3.0, 3.0),
                                Align2::LEFT_TOP,
                                &display,
                                FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                        } else if !label.is_empty() {
                            painter.text(
                                r.min + vec2(3.0, 3.0),
                                Align2::LEFT_TOP,
                                label.as_str(),
                                FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                        }
                    }

                    // ── If-region check: orange outline ────────────────────
                    MacroStep::IfRegionMatch { x, y, w, h, .. } => {
                        let r = Rect::from_min_size(
                            img.min + vec2(*x as f32 * sx, *y as f32 * sy),
                            vec2(*w as f32 * sx, *h as f32 * sy),
                        );
                        let col = Color32::from_rgb(lerp_u8(180, 255, pulse_t), 165, 50);
                        painter.rect_stroke(
                            r,
                            CornerRadius::ZERO,
                            Stroke::new(2.0, col),
                            egui::StrokeKind::Middle,
                        );
                        painter.text(
                            r.min + vec2(3.0, 3.0),
                            Align2::LEFT_TOP,
                            "?",
                            FontId::proportional(12.0),
                            col,
                        );
                    }

                    // ── Wait-for-pixel / If-pixel: pulsing ring ────────────
                    MacroStep::WaitForPixel {
                        x, y, timeout_ms, ..
                    } => {
                        let sp = img.min + vec2(*x as f32 * sx, *y as f32 * sy);
                        let ring = 8.0 + 5.0 * pulse_t;
                        let col = Color32::from_rgb(155, 110, 255);
                        painter.circle_stroke(sp, ring, Stroke::new(2.0, col));
                        painter.circle_filled(sp, 3.0, col);

                        if *timeout_ms > 0 {
                            let remaining = timeout_ms.saturating_sub(elapsed_ms);
                            painter.text(
                                sp + vec2(12.0, -8.0),
                                Align2::LEFT_TOP,
                                format!("{:.1}s", remaining as f64 / 1000.0),
                                FontId::proportional(10.0),
                                col,
                            );
                        }
                    }

                    MacroStep::IfPixelMatch { x, y, .. } => {
                        let sp = img.min + vec2(*x as f32 * sx, *y as f32 * sy);
                        let ring = 7.0 + 4.0 * pulse_t;
                        let col = Color32::from_rgb(255, 165, 50);
                        painter.circle_stroke(sp, ring, Stroke::new(2.0, col));
                        painter.circle_filled(sp, 3.0, col);
                    }

                    // ── WaitMs: progress bar at top of screen ──────────────
                    MacroStep::WaitMs { ms } => {
                        if *ms > 0 {
                            let pct = 1.0 - (elapsed_ms as f32 / *ms as f32).clamp(0.0, 1.0);
                            let bar_w = img.width() * pct;
                            painter.rect_filled(
                                Rect::from_min_size(img.left_top(), vec2(bar_w, 4.0)),
                                CornerRadius::ZERO,
                                Color32::from_rgba_unmultiplied(155, 110, 255, 200),
                            );
                            let remaining = ms.saturating_sub(elapsed_ms);
                            painter.text(
                                img.center_top() + vec2(0.0, 7.0),
                                Align2::CENTER_TOP,
                                format!("Wait  {:.1}s", remaining as f64 / 1000.0),
                                FontId::proportional(11.0),
                                Color32::from_rgb(200, 170, 255),
                            );
                        }
                    }

                    // ── Click steps: animated crosshair ────────────────────
                    _ => {
                        if let Some((cx, cy)) = click_pos(step) {
                            let sp = img.min + vec2(cx as f32 * sx, cy as f32 * sy);
                            let r = 10.0 + 3.0 * pulse_t;
                            let col = Color32::from_rgb(255, 60, 60);
                            let st = Stroke::new(2.0, col);
                            painter.line_segment([sp - vec2(r, r), sp + vec2(r, r)], st);
                            painter.line_segment([sp + vec2(-r, r), sp + vec2(r, -r)], st);
                            painter.circle_stroke(sp, 6.0, Stroke::new(1.5, col));
                        }
                    }
                }
            }
        }

        // Mode hint
        if self.s.mac.mode == Mode::DrawVerify {
            painter.text(
                img.min + vec2(6.0, 4.0),
                Align2::LEFT_TOP,
                "Draw a region to verify  (ESC to cancel)",
                FontId::proportional(12.0),
                Color32::YELLOW,
            );
        }
    }

    /// Route canvas mouse input according to the interaction mode.
    pub(super) fn handle_canvas_input(
        &mut self,
        resp: &egui::Response,
        img: Rect,
        ctx: &egui::Context,
    ) {
        match self.s.mac.mode {
            Mode::Normal => self.handle_normal_input(resp, img),
            Mode::DrawVerify => self.handle_draw_input(resp, img, ctx),
        }
    }

    pub(super) fn on_playback_event(&mut self, evt: BridgeEvent) {
        if matches!(
            evt,
            BridgeEvent::PlaybackDone
                | BridgeEvent::PlaybackStopped
                | BridgeEvent::PlaybackFailed { .. }
        ) {
            self.s.mac.play_ending = false;
            // Keys read-only left down while the macro played: the bridge
            // takes ordinary commands again. Also when the playback was
            // stopped here (switching read-only on does), so before the
            // early return below.
            self.s.release_keys_down();
        }
        // The user (or switching macros off) already ended this playback:
        // what is left of it says nothing about the state now.
        if !self.s.mac.playing {
            return;
        }
        match evt {
                BridgeEvent::PlaybackStep {
                    index,
                    total,
                    label,
                } => {
                    // Reset the per-step timer whenever a new step begins.
                    if self.s.mac.playing_step != Some(index) {
                        self.s.mac.playback_step_start = Some(std::time::Instant::now());
                    }
                    self.s.mac.playing_step = Some(index);
                    self.s.mac.play_status = format!("Step {}/{}: {}", index + 1, total, label);
                    self.s.status = self.s.mac.play_status.clone();
                }
                BridgeEvent::PlaybackDone => {
                    self.s.mac.playing = false;
                    self.s.mac.play_paused = false;
                    self.s.mac.playing_step = None;
                    self.s.mac.playback_step_start = None;
                    self.s.status = "Playback complete ✓".into();
                    for o in &mut self.s.mac.overlays {
                        o.status = RegionStatus::Pending;
                    }
                    // Release all mouse buttons so the VNC server doesn't see a stuck button.
                    self.s.send_past_read_only(VncCommand::Pointer {
                            x: 0,
                            y: 0,
                            buttons: 0,
                        })
                        .ok();
                }
                BridgeEvent::PlaybackStopped => {
                    self.s.mac.playing = false;
                    self.s.mac.play_paused = false;
                    self.s.mac.playing_step = None;
                    self.s.mac.playback_step_start = None;
                    self.s.status = "Playback stopped".into();
                    for o in &mut self.s.mac.overlays {
                        o.status = RegionStatus::Pending;
                    }
                    self.s.send_past_read_only(VncCommand::Pointer {
                            x: 0,
                            y: 0,
                            buttons: 0,
                        })
                        .ok();
                }
                BridgeEvent::PlaybackFailed { step, reason } => {
                    self.s.mac.playing = false;
                    self.s.mac.play_paused = false;
                    self.s.mac.playing_step = None;
                    self.s.mac.playback_step_start = None;
                    self.s.status = format!("Step {} failed: {}", step + 1, reason);
                    for o in self.s.mac.overlays.iter_mut().filter(|o| o.step_idx == step) {
                        o.status = RegionStatus::Fail;
                    }
                    // Release all mouse buttons so the VNC server doesn't see a stuck button.
                    self.s.send_past_read_only(VncCommand::Pointer {
                            x: 0,
                            y: 0,
                            buttons: 0,
                        })
                        .ok();
                }
                BridgeEvent::PlaybackPaused { step, reason } => {
                    self.s.mac.play_paused = true;
                    self.s.mac.play_paused_reason = reason.clone();
                    self.s.mac.playing_step = Some(step);
                    self.s.status = format!("⏸ Paused at step {}: {}", step + 1, reason);
                }
            _ => {}
        }
    }

    // ── Recording ────────────────────────────────────────────────────────────

    pub(super) fn record_click(&mut self, vx: u16, vy: u16) {
            if self.s.mac.recording && !self.s.read_only {
                self.push_recorded_step(MacroStep::Click { x: vx, y: vy });
            }
    }

    pub(super) fn record_right_click(&mut self, vx: u16, vy: u16) {
            if self.s.mac.recording && !self.s.read_only {
                self.push_recorded_step(MacroStep::RightClick { x: vx, y: vy });
            }
    }

    pub(super) fn record_drag(&mut self, (to_x, to_y): (u16, u16)) {
        // Also when read-only ended it: the drag was made.
        if self.s.mac.recording {
            let (from_x, from_y) = self.s.mac.drag_from;
            self.push_recorded_step(MacroStep::Drag { from_x, from_y, to_x, to_y });
        }
    }

    pub(super) fn record_double_click(&mut self, vx: u16, vy: u16) {
        if self.s.mac.recording && !self.s.read_only {
            // Both clicks came as single ones too: they become this step.
            let clicks = match &self.s.mac.steps[..] {
                [.., MacroStep::Click { .. }, MacroStep::WaitMs { .. }, MacroStep::Click { .. }] => 3,
                [.., MacroStep::Click { .. }, MacroStep::Click { .. }] => 2,
                _ => return,
            };
            let first = self.s.mac.steps.len() - clicks;
            let extracting = self.s.mac.pending_sub_group.map(|(_, hi)| hi);
            if self.s.mac.edit_target.max(extracting) >= Some(first) {
                self.s.mac.forget_positions(None);
            }
            self.s.mac.steps.truncate(first);
            self.push_recorded_step(MacroStep::DoubleClick { x: vx, y: vy });
        }
    }

    pub(super) fn record_text(&mut self, text: &str) {
        // Record: merge consecutive characters into one TypeText step
        if self.s.mac.recording && !self.s.read_only {
            // Not into one that is being edited: Apply would drop them.
            let last = self.s.mac.steps.len().checked_sub(1);
            let edited = !self.s.mac.branch_edit_mode && self.s.mac.edit_target == last;
            match self.s.mac.steps.last_mut() {
                Some(MacroStep::TypeText { text: existing }) if !edited => {
                    // Extend the existing TypeText — no timing gap for continued typing
                    existing.push_str(text);
                }
                _ => {
                    self.push_recorded_step(MacroStep::TypeText { text: text.to_string() });
                }
            }
        }
    }

    /// Record a key with the modifiers that were sent with it.
    pub(super) fn record_key(&mut self, modifiers: egui::Modifiers, sym: u32) {
        if self.s.mac.recording && !self.s.read_only {
            let mut mods = Vec::new();
            if modifiers.shift {
                mods.push(keysym::SHIFT_L);
            }
            if modifiers.ctrl {
                mods.push(keysym::CTRL_L);
            }
            if modifiers.alt {
                mods.push(keysym::ALT_L);
            }
            self.push_recorded_step(if mods.is_empty() {
                MacroStep::KeyPress { keysym: sym }
            } else {
                MacroStep::KeyCombo { modifiers: mods, key: sym }
            });
        }
    }

    /// Move the steps to the size the remote screen has now: what is
    /// recorded from here on is for that size.
    fn fit_to_screen(&mut self) {
        let (width, height) = (self.s.vnc_w, self.s.vnc_h);
        let mac = &mut self.s.mac;
        if (mac.record_w, mac.record_h) == (width, height) || width == 0 || height == 0 {
            return;
        }
        // An open dialog has a position of the old size filled in.
        mac.close_step_editor();
        let fitted = mac.to_macro().fitted(width, height);
        mac.steps = fitted.steps;
        mac.subs = fitted.subs;
        (mac.record_w, mac.record_h) = (width, height);
        for o in &mut mac.overlays {
            if let Some(
                MacroStep::VerifyRegion { x, y, w, h, .. }
                | MacroStep::VerifyRegionOcr { x, y, w, h, .. }
                | MacroStep::VerifyRegionImage { x, y, w, h, .. },
            ) = mac.steps.get(o.step_idx)
            {
                (o.vnc_x, o.vnc_y, o.vnc_w, o.vnc_h) = (*x, *y, *w, *h);
            }
        }
    }

    /// Push a step while recording, inserting a WaitMs gap from the previous step if needed.
    fn push_recorded_step(&mut self, step: MacroStep) {
        self.fit_to_screen();
        if let Some(last) = self.s.mac.last_recorded_at {
            let ms = last.elapsed().as_millis() as u64;
            if ms > 50 {
                self.s.mac.steps.push(MacroStep::WaitMs { ms });
            }
        }
        self.s.mac.last_recorded_at = Some(std::time::Instant::now());
        self.s.mac.steps.push(step);
        self.s.mac.select(self.s.mac.steps.len().checked_sub(1));
    }

    // ── Sidebar: macro step list ──────────────────────────────────────────────

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Macro").strong());
        ui.horizontal(|ui| {
            ui.label("Name:");
            ui.text_edit_singleline(&mut self.s.mac.macro_name);
        });
        ui.add_space(4.0);
        ui.separator();

        // Collect mutations requested during the loop; apply after.
        let mut to_delete: Option<usize> = None;
        let mut to_edit: Option<usize> = None;
        let mut open_branch: Option<BranchCtx> = None;
        let mut move_up = false;
        let mut move_down = false;

        if self.s.mac.steps.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("No steps yet.\nClick ➕ Add step, or enable 🔴 Record\nand interact with the VNC screen.").weak().italics());
        } else {
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 64.0)
                .show(ui, |ui| {
                    for i in 0..self.s.mac.steps.len() {
                        let is_group = matches!(&self.s.mac.steps[i], MacroStep::Group { .. });
                        let is_active = self.s.mac.playing_step == Some(i);

                        // Compute range-selection highlight
                        let in_range = match (self.s.mac.range_anchor, self.s.mac.selected_step) {
                            (Some(a), Some(s)) => {
                                let lo = a.min(s);
                                let hi = a.max(s);
                                i >= lo && i <= hi
                            }
                            _ => self.s.mac.selected_step == Some(i),
                        };

                        if is_group {
                            // ── Group header ─────────────────────────────────────
                            let (gname, has_children) =
                                if let MacroStep::Group { name, steps, .. } = &self.s.mac.steps[i] {
                                    (name.clone(), !steps.is_empty())
                                } else {
                                    (String::new(), false)
                                };

                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let hdr = RichText::new(format!("◆ {gname}")).strong();
                                // Only tint with the accent color when unselected — a fixed
                                // color here would fight egui's own selected-row text color,
                                // which is chosen to stay readable against the selection
                                // highlight (this is what made selected group headers
                                // nearly invisible).
                                let hdr = if in_range {
                                    hdr
                                } else {
                                    hdr.color(Color32::from_rgb(130, 190, 255))
                                };
                                let resp = ui.selectable_label(in_range, hdr);
                                if resp.clicked() {
                                    let shift = ui.input(|inp| inp.modifiers.shift);
                                    if shift {
                                        self.s.mac.selected_step = Some(i);
                                    } else {
                                        self.s.mac.selected_step =
                                            if in_range && !shift { None } else { Some(i) };
                                        self.s.mac.range_anchor = self.s.mac.selected_step;
                                    }
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("×").on_hover_text("Delete").clicked() {
                                            to_delete = Some(i);
                                        }
                                        if ui.small_button("✎").on_hover_text("Edit name").clicked()
                                        {
                                            to_edit = Some(i);
                                        }
                                        if ui
                                            .small_button("▶")
                                            .on_hover_text("Edit child steps")
                                            .clicked()
                                        {
                                            open_branch = Some(BranchCtx::GroupSteps(i));
                                        }
                                    },
                                );
                            });
                            if !has_children {
                                ui.indent(format!("ghint_{i}"), |ui| {
                                    ui.weak("(empty — click ▶ to add steps)");
                                });
                            }
                        } else {
                            // ── Regular step ─────────────────────────────────────
                            let label = fmt_step(&self.s.mac.steps[i]);
                            let number = i + 1;
                            let text = if is_active {
                                RichText::new(format!("{number:>2}. ▶ {label}"))
                                    .color(Color32::from_rgb(255, 200, 50))
                                    .strong()
                            } else {
                                RichText::new(format!("{number:>2}.   {label}"))
                            };

                            ui.horizontal(|ui| {
                                let resp = ui.selectable_label(in_range, text);
                                if resp.clicked() {
                                    let shift = ui.input(|inp| inp.modifiers.shift);
                                    if shift {
                                        self.s.mac.selected_step = Some(i);
                                    } else {
                                        self.s.mac.selected_step =
                                            if in_range && self.s.mac.range_anchor == Some(i) {
                                                None
                                            } else {
                                                Some(i)
                                            };
                                        self.s.mac.range_anchor = self.s.mac.selected_step;
                                    }
                                }
                                if is_active {
                                    resp.scroll_to_me(None);
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("×")
                                            .on_hover_text("Delete step")
                                            .clicked()
                                        {
                                            to_delete = Some(i);
                                        }
                                        if ui.small_button("✎").on_hover_text("Edit step").clicked()
                                        {
                                            to_edit = Some(i);
                                        }
                                        // Branch edit buttons for compound steps
                                        match &self.s.mac.steps[i] {
                                            MacroStep::IfPixelMatch { .. }
                                            | MacroStep::IfRegionMatch { .. }
                                            | MacroStep::IfOcrContains { .. } => {
                                                if ui
                                                    .small_button("✗")
                                                    .on_hover_text("Edit on_fail branch")
                                                    .clicked()
                                                {
                                                    open_branch = Some(BranchCtx::IfFail(i));
                                                }
                                                if ui
                                                    .small_button("✓")
                                                    .on_hover_text("Edit on_pass branch")
                                                    .clicked()
                                                {
                                                    open_branch = Some(BranchCtx::IfPass(i));
                                                }
                                            }
                                            MacroStep::VerifyRegion { .. }
                                            | MacroStep::VerifyRegionOcr { .. }
                                            | MacroStep::VerifyRegionImage { .. }
                                            | MacroStep::WaitForPixel { .. } => {
                                                if ui
                                                    .small_button("⏱")
                                                    .on_hover_text("Edit on_timeout branch")
                                                    .clicked()
                                                {
                                                    open_branch = Some(BranchCtx::OnTimeout(i));
                                                }
                                            }
                                            MacroStep::Repeat { .. } => {
                                                if ui
                                                    .small_button("↺")
                                                    .on_hover_text("Edit loop body steps")
                                                    .clicked()
                                                {
                                                    open_branch = Some(BranchCtx::RepeatSteps(i));
                                                }
                                            }
                                            _ => {}
                                        }
                                    },
                                );
                            });

                            // Indented verify overlays for this step
                            for o in self.s.mac.overlays.iter().filter(|o| o.step_idx == i) {
                                ui.indent(format!("ov_{i}_{}", o.label), |ui| {
                                    ui.label(format!("  {} {}", o.icon(), o.label));
                                });
                            }
                        }
                    }

                    // Bottom controls: move + group-selection
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if let Some(sel) = self.s.mac.selected_step {
                            if ui
                                .add_enabled(sel > 0, egui::Button::new("↑").small())
                                .on_hover_text("Move up")
                                .clicked()
                            {
                                move_up = true;
                            }
                            if ui
                                .add_enabled(
                                    sel + 1 < self.s.mac.steps.len(),
                                    egui::Button::new("↓").small(),
                                )
                                .on_hover_text("Move down")
                                .clicked()
                            {
                                move_down = true;
                            }
                            ui.weak(format!("step {}", sel + 1));
                        }
                        // Group-selection button: appears when a range of ≥2 steps is highlighted
                        if let (Some(a), Some(s)) = (self.s.mac.range_anchor, self.s.mac.selected_step) {
                            if a != s {
                                ui.separator();
                                if ui
                                    .button("⊞ Extract to subroutine")
                                    .on_hover_text("Extract selected steps into a named subroutine")
                                    .clicked()
                                {
                                    let lo = a.min(s);
                                    let hi = a.max(s);
                                    self.s.mac.pending_sub_group = Some((lo, hi));
                                    self.s.mac.pending_sub_name = self.s.mac.free_sub_name();
                                }
                            }
                        }
                    });
                });
        }

        // ── Apply mutations ───────────────────────────────────────────────────

        if let Some(idx) = to_delete {
            self.s.mac.delete_step(idx);
        }

        if let Some(idx) = to_edit {
            let draft = step_to_draft(&self.s.mac.steps[idx]);
            self.s.mac.open_step_editor(draft, Some(idx), false);
        }

        if let Some(ctx) = open_branch {
            self.s.mac.open_branch_editor(ctx);
        }

        if let Some(sel) = self.s.mac.selected_step {
            if move_up && sel > 0 {
                self.s.mac.move_step(sel, sel - 1);
            }
            if move_down && sel + 1 < self.s.mac.steps.len() {
                self.s.mac.move_step(sel, sel + 1);
            }
        }

        // ── Add step button ───────────────────────────────────────────────────
        ui.separator();
        if ui.button("➕ Add step").clicked() {
            self.s.mac.open_step_editor(StepDraft::for_type(0), None, false);
        }

        // ── Subroutines ───────────────────────────────────────────────────────
        ui.add_space(8.0);
        ui.separator();
        ui.label(RichText::new("Subroutines").strong());

        let mut sub_to_delete: Option<usize> = None;
        let mut sub_to_edit: Option<usize> = None;
        for (si, sub) in self.s.mac.subs.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(&sub.name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("✕")
                        .on_hover_text("Delete subroutine")
                        .clicked()
                    {
                        sub_to_delete = Some(si);
                    }
                    if ui.small_button("▶").on_hover_text("Edit steps").clicked() {
                        sub_to_edit = Some(si);
                    }
                });
            });
        }
        if let Some(si) = sub_to_edit {
            self.s.mac.open_branch_editor(BranchCtx::SubSteps(si));
        }
        if let Some(si) = sub_to_delete {
            self.s.mac.subs.remove(si);
            self.s.mac.forget_positions(self.s.mac.selected_step);
        }

        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.s.mac.new_sub_name);
            if ui.button("+ Sub").clicked() {
                let name = self.s.mac.new_sub_name.trim().to_string();
                if !name.is_empty() && !self.s.mac.has_sub(&name) {
                    self.s.mac.subs.push(Sub {
                        name,
                        steps: vec![],
                    });
                    self.s.mac.new_sub_name.clear();
                }
            }
        });
    }

    fn handle_draw_input(&mut self, resp: &egui::Response, img: Rect, ctx: &egui::Context) {
        // ESC cancels
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.s.mac.mode = Mode::Normal;
            self.s.mac.drag = None;
            return;
        }

        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pos) = resp.interact_pointer_pos() {
                if img.contains(pos) {
                    let p = screen_to_vnc(pos, img, self.s.vnc_w, self.s.vnc_h);
                    self.s.mac.drag = Some(DragState {
                        start: p,
                        current: p,
                    });
                }
            }
        }

        if resp.dragged_by(egui::PointerButton::Primary) {
            if let (Some(d), Some(pos)) = (&mut self.s.mac.drag, resp.interact_pointer_pos()) {
                d.current = screen_to_vnc(pos, img, self.s.vnc_w, self.s.vnc_h);
            }
        }

        if resp.drag_stopped() {
            if let Some(d) = self.s.mac.drag.take() {
                let (x, y, w, h) = d.region();
                if w > 3 && h > 3 {
                    self.s.mac.pending_region = Some((x, y, w, h));
                    self.s.mac.pending_size = (self.s.vnc_w, self.s.vnc_h);
                    self.s.mac.pending_label = String::new();
                    self.s.mac.pending_ocr_text = String::new();
                    self.s.mac.ocr_ran_empty = false;
                    self.s.mac.ocr_debug_path = None;
                }
            }
        }
    }

    // ── Label dialog ──────────────────────────────────────────────────────────

    fn label_dialog(&mut self, ctx: &egui::Context) {
        let Some(drawn) = self.s.mac.pending_region else {
            return;
        };
        // Where it is now: the remote screen may have changed size since.
        let drawn_on = self.s.mac.pending_size;
        let (x, y, w, h) = fit_area(drawn, drawn_on, (self.s.vnc_w, self.s.vnc_h));

        let mut open = true;
        egui::Window::new("Label Verify Region")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!("Region  ({x}, {y})  {w} × {h} px"));
                ui.add_space(4.0);

                // ── Verify mode toggle ────────────────────────────────────────
                ui.horizontal(|ui| {
                    ui.label("Verify by:");
                    ui.radio_value(&mut self.s.mac.pending_verify_mode, VerifyMode::Color, "Avg color");
                    ui.radio_value(&mut self.s.mac.pending_verify_mode, VerifyMode::Image, "Image");
                    ui.radio_value(&mut self.s.mac.pending_verify_mode, VerifyMode::Ocr, "OCR text");
                });
                ui.add_space(4.0);

                // ── Mode-specific content ─────────────────────────────────────
                match self.s.mac.pending_verify_mode {
                    VerifyMode::Color => {
                        // Nothing extra — color is sampled on Add
                        let (er, eg, eb) = sample_region_color(
                            &self.s.last_frame, self.s.vnc_w, self.s.vnc_h, x, y, w, h,
                        );
                        let swatch = egui::Color32::from_rgb(er, eg, eb);
                        ui.horizontal(|ui| {
                            ui.label("Sampled colour:");
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(20.0, 14.0), egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, 2.0, swatch);
                            ui.label(format!("#{er:02X}{eg:02X}{eb:02X}"));
                        });
                    }
                    VerifyMode::Image => {
                        if self.s.last_frame.is_empty() {
                            ui.colored_label(
                                egui::Color32::from_rgb(220, 80, 80),
                                "⚠ No VNC frame available — connect and wait for a frame first.",
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(format!("Reference: {} × {} px captured", w, h));
                                ui.colored_label(
                                    egui::Color32::from_rgb(80, 180, 80),
                                    "✓ ready",
                                );
                            });
                            ui.label("Tolerance:");
                            // Tolerance and match_pct are set at the step level —
                            // defaults (10px tolerance, 95% match) will be used on Add.
                            ui.small("Defaults: tolerance = 10, match = 95 % of pixels.");
                            ui.small("Edit the step afterward to fine-tune.");
                        }
                    }
                    VerifyMode::Ocr => {
                        if let Some(err) = &self.ocr_load_error.clone() {
                            ui.colored_label(
                                egui::Color32::from_rgb(220, 80, 80),
                                format!("OCR unavailable: {err}"),
                            );
                            ui.small("Run `cargo install ocrs-cli` then `ocrs <any-image>` once to download models to ~/.cache/ocrs/");
                        } else {
                            // Scan button
                            let btn_label = if self.s.mac.pending_ocr_text.is_empty() {
                                "Scan region text"
                            } else {
                                "Re-scan"
                            };
                            if ui.button(btn_label).clicked() {
                                self.run_ocr_on_pending(x, y, w, h);
                            }

                            // Show debug path and OCR result / "no text" feedback
                            if let Some(path) = &self.s.mac.ocr_debug_path {
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    ui.label("Region saved to:");
                                    ui.monospace(path);
                                });
                                ui.small("Run  ocrs <path>  in a terminal to test the models directly.");
                            }

                            ui.add_space(2.0);
                            ui.label("Expected text (edit if needed):");
                            ui.text_edit_multiline(&mut self.s.mac.pending_ocr_text);
                            let no_text = self.s.mac.pending_ocr_text.trim().is_empty();
                            if no_text && self.s.mac.ocr_ran_empty {
                                ui.colored_label(
                                    egui::Color32::from_rgb(200, 140, 0),
                                    "⚠ No text found — open the saved PNG to check what the engine sees.",
                                );
                                ui.small("Tips: select a larger area, ensure the VNC image is sharp, or zoom in.");
                            } else if no_text {
                                ui.small("Click \"Scan region text\" to recognize text in this region, or type it.");
                            }
                        }
                    }
                }

                ui.add_space(4.0);
                ui.label("Label (optional):");
                let edit = ui.text_edit_singleline(&mut self.s.mac.pending_label);
                let enter = edit.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter));

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let add_ok = match self.s.mac.pending_verify_mode {
                        VerifyMode::Color => true,
                        VerifyMode::Image => !self.s.last_frame.is_empty(),
                        VerifyMode::Ocr => {
                            self.ocr_load_error.is_none()
                                && !self.s.mac.pending_ocr_text.trim().is_empty()
                        }
                    };
                    if ui.add_enabled(add_ok, egui::Button::new("Add")).clicked() || (add_ok && enter) {
                        if self.s.mac.record_w == 0 || self.s.mac.record_h == 0 {
                            // As when recording: the macro is for this size.
                            self.fit_to_screen();
                        }
                        // The steps have positions for the size recorded at.
                        let recorded_at = (self.s.mac.record_w, self.s.mac.record_h);
                        let at = fit_area(drawn, drawn_on, recorded_at);
                        match self.s.mac.pending_verify_mode {
                            VerifyMode::Color => {
                                let (er, eg, eb) = sample_region_color(
                                    &self.s.last_frame, self.s.vnc_w, self.s.vnc_h, x, y, w, h,
                                );
                                self.s.mac.steps.push(MacroStep::VerifyRegion {
                                    x: at.0, y: at.1, w: at.2, h: at.3,
                                    expected_r: er, expected_g: eg, expected_b: eb,
                                    tolerance: 20,
                                    timeout_ms: 3_000,
                                    label: self.s.mac.pending_label.clone(),
                                    on_timeout: vec![],
                                });
                                let step_idx = self.s.mac.steps.len() - 1;
                                self.s.mac.overlays.push(VerifyOverlay::new(
                                    step_idx, x, y, w, h, &self.s.mac.pending_label,
                                ));
                                let lbl = &self.s.mac.pending_label;
                                self.s.status = format!(
                                    "Verify region \"{lbl}\" added (expected #{er:02X}{eg:02X}{eb:02X})"
                                );
                            }
                            VerifyMode::Image => {
                                let lbl = self.s.mac.pending_label.clone();
                                self.s.mac.steps.push(MacroStep::VerifyRegionImage {
                                    x: at.0, y: at.1, w: at.2, h: at.3,
                                    reference_png: capture_region_png(
                                        &self.s.last_frame, self.s.vnc_w, self.s.vnc_h, x, y, w, h,
                                    ),
                                    tolerance: 10,
                                    match_pct: 0.95,
                                    timeout_ms: 3_000,
                                    label: lbl.clone(),
                                    on_timeout: vec![],
                                });
                                let step_idx = self.s.mac.steps.len() - 1;
                                self.s.mac.overlays.push(VerifyOverlay::new(
                                    step_idx, x, y, w, h, &lbl,
                                ));
                                self.s.status = format!("Image verify \"{lbl}\" added ({w}×{h} px reference)");
                            }
                            VerifyMode::Ocr => {
                                let text = self.s.mac.pending_ocr_text.trim().to_string();
                                self.s.mac.steps.push(MacroStep::VerifyRegionOcr {
                                    x: at.0, y: at.1, w: at.2, h: at.3,
                                    expected_text: text.clone(),
                                    timeout_ms: 5_000,
                                    label: self.s.mac.pending_label.clone(),
                                    on_timeout: vec![],
                                });
                                let step_idx = self.s.mac.steps.len() - 1;
                                self.s.mac.overlays.push(VerifyOverlay::new_ocr(
                                    step_idx, x, y, w, h,
                                    &self.s.mac.pending_label,
                                    &text,
                                ));
                                let lbl = &self.s.mac.pending_label;
                                self.s.status = format!(
                                    "OCR verify region \"{lbl}\" added (expected: \"{text}\")"
                                );
                            }
                        }
                        self.s.mac.pending_region = None;
                        self.s.mac.mode = Mode::Normal;
                    }
                    if ui.button("Cancel").clicked() {
                        self.s.mac.pending_region = None;
                    }
                });
            });

        if !open {
            self.s.mac.pending_region = None;
        }
    }

    /// Load the OCR engine if not yet loaded, then recognize text in the pending region.
    fn run_ocr_on_pending(&mut self, x: u16, y: u16, w: u16, h: u16) {
        // Load engine on first use
        if self.ocr_engine.is_none() && self.ocr_load_error.is_none() {
            match crate::ocr::load_engine() {
                Ok(engine) => {
                    self.ocr_engine = Some(engine);
                    self.ocr_load_error = None;
                }
                Err(e) => {
                    self.ocr_load_error = Some(e.to_string());
                    return;
                }
            }
        }
        // Always save a debug PNG so the user can inspect what the engine sees.
        // The file is overwritten on every scan.
        match crate::ocr::save_debug_region(&self.s.last_frame, self.s.vnc_w, self.s.vnc_h, x, y, w, h) {
            Ok(p) => self.s.mac.ocr_debug_path = Some(p.to_string_lossy().into_owned()),
            Err(e) => self.s.mac.ocr_debug_path = Some(format!("(save failed: {e})")),
        }

        if let Some(engine) = &self.ocr_engine {
            match crate::ocr::recognize_region(
                engine,
                &self.s.last_frame,
                self.s.vnc_w,
                self.s.vnc_h,
                x,
                y,
                w,
                h,
            ) {
                Ok(text) => {
                    self.s.mac.ocr_ran_empty = text.is_empty();
                    // Propose the first line as a label if the user hasn't typed one
                    if self.s.mac.pending_label.is_empty() {
                        let proposed: String =
                            text.lines().next().unwrap_or("").chars().take(30).collect();
                        self.s.mac.pending_label = proposed;
                    }
                    self.s.mac.pending_ocr_text = text;
                }
                Err(e) => {
                    self.s.mac.ocr_ran_empty = true;
                    self.s.status = format!("OCR error: {e}");
                }
            }
        }
    }

    // ── Step editor dialog ────────────────────────────────────────────────────

    fn step_editor(&mut self, ctx: &egui::Context) {
        if !self.s.mac.step_editor_open {
            return;
        }

        let title = if self.s.mac.edit_target.is_some() {
            "Edit Step"
        } else {
            "Add Step"
        };
        let mut open = true;

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .min_width(340.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                // ── Step type selector ────────────────────────────────────────
                let type_name = STEP_TYPE_NAMES
                    .get(self.s.mac.step_draft.type_idx)
                    .copied()
                    .unwrap_or("?");
                let draft = &mut self.s.mac.step_draft;
                let old_type = draft.type_idx;
                egui::ComboBox::from_label("Type")
                    .selected_text(type_name)
                    .show_ui(ui, |ui| {
                        for (i, &name) in STEP_TYPE_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut draft.type_idx, i, name);
                        }
                    });
                if draft.type_idx != old_type {
                    // The usual values of the new type, at the same place.
                    let old = std::mem::take(draft);
                    *draft = StepDraft {
                        x: old.x,
                        y: old.y,
                        w: old.w,
                        h: old.h,
                        ..StepDraft::for_type(old.type_idx)
                    };
                }
                ui.add_space(6.0);

                // ── Type-specific fields ──────────────────────────────────────
                egui::Grid::new("step_draft_grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        match self.s.mac.step_draft.type_idx {
                            0 | 1 | 2 => {
                                // Click / DoubleClick / RightClick
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                            }
                            3 => {
                                // Drag
                                ui.label("From X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.from_x);
                                ui.end_row();
                                ui.label("From Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.from_y);
                                ui.end_row();
                                ui.label("To X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.to_x);
                                ui.end_row();
                                ui.label("To Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.to_y);
                                ui.end_row();
                            }
                            4 => {
                                // TypeText
                                ui.label("Text:");
                                ui.text_edit_multiline(&mut self.s.mac.step_draft.text);
                                ui.end_row();
                            }
                            5 => {
                                // KeyPress
                                ui.label("Keysym (hex):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.keysym_str);
                                ui.end_row();
                            }
                            6 => {
                                // KeyCombo
                                ui.label("Key (hex):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.keysym_str);
                                ui.end_row();
                                ui.label("Modifiers (hex, space-sep):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.modifiers_str);
                                ui.end_row();
                            }
                            7 => {
                                // WaitMs
                                ui.label("Delay (ms):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.ms);
                                ui.end_row();
                            }
                            8 => {
                                // WaitForPixel
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("R:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.r);
                                ui.end_row();
                                ui.label("G:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.g);
                                ui.end_row();
                                ui.label("B:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.b);
                                ui.end_row();
                                ui.label("Tolerance:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.tolerance);
                                ui.end_row();
                                ui.label("Timeout (ms):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.timeout_ms);
                                ui.end_row();
                            }
                            9 => {
                                // VerifyRegion (color)
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("W:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.w);
                                ui.end_row();
                                ui.label("H:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.h);
                                ui.end_row();
                                ui.label("Exp. R:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_r);
                                ui.end_row();
                                ui.label("Exp. G:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_g);
                                ui.end_row();
                                ui.label("Exp. B:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_b);
                                ui.end_row();
                                ui.label("Tolerance:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.tolerance);
                                ui.end_row();
                                ui.label("Timeout (ms):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.timeout_ms);
                                ui.end_row();
                                ui.label("Label:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.label);
                                ui.end_row();
                            }
                            10 => {
                                // VerifyRegionOcr
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("W:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.w);
                                ui.end_row();
                                ui.label("H:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.h);
                                ui.end_row();
                                ui.label("Expected text:");
                                ui.text_edit_multiline(&mut self.s.mac.step_draft.expected_text);
                                ui.end_row();
                                ui.label("Timeout (ms):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.timeout_ms);
                                ui.end_row();
                                ui.label("Label:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.label);
                                ui.end_row();
                            }
                            11 => {
                                // Screenshot
                                ui.label("Path:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.path);
                                ui.end_row();
                            }
                            12 => {
                                // Comment
                                ui.label("Comment:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.text);
                                ui.end_row();
                            }
                            13 => {
                                // Group
                                ui.label("Group name:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.text);
                                ui.end_row();
                                ui.label("");
                                ui.label("(Add child steps via JSON)");
                                ui.end_row();
                            }
                            14 => {
                                // IfPixelMatch
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("R:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.r);
                                ui.end_row();
                                ui.label("G:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.g);
                                ui.end_row();
                                ui.label("B:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.b);
                                ui.end_row();
                                ui.label("Tolerance:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.tolerance);
                                ui.end_row();
                                ui.label("");
                                ui.label("(Add on_pass / on_fail steps via JSON)");
                                ui.end_row();
                            }
                            15 => {
                                // IfRegionMatch
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("W:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.w);
                                ui.end_row();
                                ui.label("H:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.h);
                                ui.end_row();
                                ui.label("Exp. R:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_r);
                                ui.end_row();
                                ui.label("Exp. G:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_g);
                                ui.end_row();
                                ui.label("Exp. B:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_b);
                                ui.end_row();
                                ui.label("Tolerance:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.tolerance);
                                ui.end_row();
                                ui.label("");
                                ui.label("(Add on_pass / on_fail steps via JSON)");
                                ui.end_row();
                            }
                            16 => {
                                // IfOcrContains
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("W:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.w);
                                ui.end_row();
                                ui.label("H:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.h);
                                ui.end_row();
                                ui.label("Expected text:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.expected_text);
                                ui.end_row();
                                ui.label("");
                                ui.label("(Add on_pass / on_fail steps via JSON)");
                                ui.end_row();
                            }
                            17 => {
                                // CallSub
                                ui.label("Sub name:");
                                egui::ComboBox::from_id_salt("callsub_name")
                                    .selected_text(if self.s.mac.step_draft.text.is_empty() {
                                        "—"
                                    } else {
                                        &self.s.mac.step_draft.text
                                    })
                                    .show_ui(ui, |ui| {
                                        for sub in &self.s.mac.subs {
                                            ui.selectable_value(
                                                &mut self.s.mac.step_draft.text,
                                                sub.name.clone(),
                                                &sub.name,
                                            );
                                        }
                                    });
                                ui.end_row();
                            }
                            18 => {
                                // Label anchor
                                ui.label("Label name:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.text);
                                ui.end_row();
                            }
                            19 => {
                                // JumpTo
                                ui.label("Target label:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.text);
                                ui.end_row();
                                // Convenience: list known labels
                                let labels: Vec<String> = self
                                    .s.mac.steps
                                    .iter()
                                    .filter_map(|s| {
                                        if let MacroStep::Label { name } = s {
                                            Some(name.clone())
                                        } else {
                                            None
                                        }
                                    })
                                    .collect();
                                if !labels.is_empty() {
                                    ui.label("Known labels:");
                                    egui::ComboBox::from_id_salt("jumpto_label")
                                        .selected_text(if self.s.mac.step_draft.text.is_empty() {
                                            "—"
                                        } else {
                                            &self.s.mac.step_draft.text
                                        })
                                        .show_ui(ui, |ui| {
                                            for lbl in &labels {
                                                ui.selectable_value(
                                                    &mut self.s.mac.step_draft.text,
                                                    lbl.clone(),
                                                    lbl,
                                                );
                                            }
                                        });
                                    ui.end_row();
                                }
                            }
                            20 => {
                                // VerifyRegionImage
                                ui.label("X:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.x);
                                ui.end_row();
                                ui.label("Y:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.y);
                                ui.end_row();
                                ui.label("W:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.w);
                                ui.end_row();
                                ui.label("H:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.h);
                                ui.end_row();
                                ui.label("Tolerance (0-255):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.tolerance);
                                ui.end_row();
                                ui.label("Match % (0.0-1.0):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.match_pct);
                                ui.end_row();
                                ui.label("Timeout (ms):");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.timeout_ms);
                                ui.end_row();
                                ui.label("Label:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.label);
                                ui.end_row();
                                // Reference image status + recapture button
                                let has_ref = !self.s.mac.step_draft.reference_png.is_empty();
                                if has_ref {
                                    ui.label("Reference:");
                                    ui.colored_label(
                                        egui::Color32::from_rgb(80, 180, 80),
                                        "✓ image captured",
                                    );
                                    ui.end_row();
                                } else {
                                    ui.label("Reference:");
                                    ui.colored_label(
                                        egui::Color32::from_rgb(220, 80, 80),
                                        "✗ none",
                                    );
                                    ui.end_row();
                                }
                                let x = self.s.mac.step_draft.x.trim().parse::<u16>().unwrap_or(0);
                                let y = self.s.mac.step_draft.y.trim().parse::<u16>().unwrap_or(0);
                                let w = self.s.mac.step_draft.w.trim().parse::<u16>().unwrap_or(0);
                                let h = self.s.mac.step_draft.h.trim().parse::<u16>().unwrap_or(0);
                                ui.label("");
                                let btn_label = if has_ref {
                                    "📷 Re-capture"
                                } else {
                                    "📷 Capture from VNC"
                                };
                                if ui.button(btn_label).clicked() {
                                    let png = capture_region_png(
                                        &self.s.last_frame,
                                        self.s.vnc_w,
                                        self.s.vnc_h,
                                        x,
                                        y,
                                        w,
                                        h,
                                    );
                                    if !png.is_empty() {
                                        self.s.mac.step_draft.reference_png = png;
                                    }
                                }
                                ui.end_row();
                            }
                            21 => {
                                // Repeat N times
                                ui.label("Iterations:");
                                ui.text_edit_singleline(&mut self.s.mac.step_draft.count);
                                ui.end_row();
                                ui.label("");
                                ui.label("(Add loop-body steps via ↺ Edit body)");
                                ui.end_row();
                            }
                            _ => {}
                        }
                    });

                let draft = &self.s.mac.step_draft;
                let no_text = matches!(draft.type_idx, 10 | 16) && draft.expected_text.trim().is_empty();
                if no_text {
                    ui.weak("Type the text to look for.");
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let btn_label = if self.s.mac.edit_target.is_some() { "Apply" } else { "Add" };
                    if ui.add_enabled(!no_text, egui::Button::new(btn_label)).clicked()
                        && let Some(step) = draft_to_step(&self.s.mac.step_draft)
                    {
                        self.s.mac.apply_step(step);
                        self.s.mac.close_step_editor();
                    }
                    if ui.button("Cancel").clicked() {
                        self.s.mac.close_step_editor();
                    }
                });
            });

        if !open {
            self.s.mac.close_step_editor();
        }
    }

    // ── Extract-to-subroutine name dialog ─────────────────────────────────────

    fn sub_name_dialog(&mut self, ctx: &egui::Context) {
        let Some((lo, hi)) = self.s.mac.pending_sub_group else {
            return;
        };
        let mut confirmed = false;
        let mut cancelled = false;
        egui::Window::new("Extract to subroutine")
            .id(egui::Id::unique("sub_name_dlg"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!(
                    "Extracting {} step(s) into a new subroutine.",
                    hi - lo + 1
                ));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    let resp = ui.text_edit_singleline(&mut self.s.mac.pending_sub_name);
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        confirmed = true;
                    }
                });
                let name = self.s.mac.pending_sub_name.trim();
                let problem = self.s.mac.extract_problem(lo, hi, name);
                confirmed &= problem.is_none();
                if let Some(problem) = &problem {
                    ui.colored_label(Color32::from_rgb(220, 80, 80), problem);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(problem.is_none(), egui::Button::new("Create"))
                        .clicked()
                    {
                        confirmed = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                });
            });

        if confirmed {
            let name = self.s.mac.pending_sub_name.trim().to_string();
            let extracted: Vec<MacroStep> = self.s.mac.steps.drain(lo..=hi).collect();
            // Insert a CallSub in place of the extracted steps
            self.s.mac.steps
                .insert(lo, MacroStep::CallSub { name: name.clone() });
            self.s.mac.renumber_overlays(|i| match i {
                i if i < lo => Some(i),
                i if i > hi => Some(i - (hi - lo)),
                _ => None,
            });
            self.s.mac.forget_positions(Some(lo));
            // Add the new subroutine
            self.s.mac.subs.push(crate::macro_engine::Sub {
                name,
                steps: extracted,
            });
        } else if cancelled {
            self.s.mac.pending_sub_group = None;
        }
    }

    // ── Branch editor window ──────────────────────────────────────────────────

    fn branch_editor(&mut self, ctx: &egui::Context) {
        if !self.s.mac.branch_editor_open {
            return;
        }

        let title = self
            .s.mac.branch_ctx
            .as_ref()
            .map(|c| c.title(&self.s.mac.steps, &self.s.mac.subs))
            .unwrap_or_else(|| "Branch Editor".into());

        let mut open = self.s.mac.branch_editor_open;
        egui::Window::new(&title)
            .id(egui::Id::unique("branch_editor"))
            .open(&mut open)
            .min_width(280.0)
            .max_height(480.0)
            .resizable(true)
            .show(ctx, |ui| {
                // Get a working copy of the branch steps.
                let working: Vec<MacroStep> = self
                    .s.mac.branch_ctx
                    .as_ref()
                    .map(|c| c.get_steps(&self.s.mac.steps, &self.s.mac.subs).to_vec())
                    .unwrap_or_default();

                let mut to_delete: Option<usize> = None;
                let mut to_edit: Option<usize> = None;
                let mut move_up = false;
                let mut move_down = false;

                if working.is_empty() {
                    ui.label(RichText::new("No steps yet.").weak().italics());
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for (j, step) in working.iter().enumerate() {
                                let sel = self.s.mac.branch_sel == Some(j);
                                let label = fmt_step(step);
                                let text = RichText::new(format!("{:>2}.   {label}", j + 1));
                                ui.horizontal(|ui| {
                                    let resp = ui.selectable_label(sel, text);
                                    if resp.clicked() {
                                        self.s.mac.branch_sel = if sel { None } else { Some(j) };
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button("×")
                                                .on_hover_text("Delete")
                                                .clicked()
                                            {
                                                to_delete = Some(j);
                                            }
                                            if ui
                                                .small_button("✎")
                                                .on_hover_text("Edit step")
                                                .clicked()
                                            {
                                                to_edit = Some(j);
                                            }
                                        },
                                    );
                                });
                            }
                        });

                    ui.horizontal(|ui| {
                        if let Some(sel) = self.s.mac.branch_sel {
                            if ui
                                .add_enabled(sel > 0, egui::Button::new("↑").small())
                                .clicked()
                            {
                                move_up = true;
                            }
                            if ui
                                .add_enabled(
                                    sel + 1 < working.len(),
                                    egui::Button::new("↓").small(),
                                )
                                .clicked()
                            {
                                move_down = true;
                            }
                        }
                    });
                }

                ui.separator();
                if ui.button("➕ Add step").clicked() {
                    self.s.mac.open_step_editor(StepDraft::for_type(0), None, true);
                }

                // Apply mutations to working copy then write back.
                let mut updated = working.clone();
                if let Some(j) = to_delete {
                    updated.remove(j);
                    self.s.mac.branch_sel = match self.s.mac.branch_sel {
                        Some(sel) if sel == j => j.checked_sub(1),
                        Some(sel) if sel > j => Some(sel - 1),
                        other => other,
                    };
                }
                if let Some(j) = to_edit {
                    self.s.mac.open_step_editor(step_to_draft(&working[j]), Some(j), true);
                }
                if let Some(sel) = self.s.mac.branch_sel {
                    if move_up && sel > 0 {
                        updated.swap(sel, sel - 1);
                        self.s.mac.branch_sel = Some(sel - 1);
                    }
                    if move_down && sel + 1 < updated.len() {
                        updated.swap(sel, sel + 1);
                        self.s.mac.branch_sel = Some(sel + 1);
                    }
                }
                if updated != working
                    && let Some(ctx_ref) = self.s.mac.branch_ctx.clone()
                {
                    self.s.mac.set_branch(&ctx_ref, updated);
                }
            });

        if !open {
            self.s.mac.close_branch_editor();
        }
    }

    // ── Visual flow-graph panel ───────────────────────────────────────────────

    fn flow_panel(&mut self, ui: &mut egui::Ui) {
        use crate::gui::flow_graph::{self, CANVAS_W};

        let in_sub = self.s.mac.flow_sub_view.is_some();

        // ── Breadcrumb / back navigation ──────────────────────────────────────
        if in_sub {
            ui.horizontal(|ui| {
                if ui
                    .small_button("◀ Main")
                    .on_hover_text("Return to the main macro flow")
                    .clicked()
                {
                    self.s.mac.flow_sub_view = None;
                    self.s.mac.flow_sub_selected = None;
                }
                // Separator + current context name
                match self.s.mac.flow_sub_view.clone() {
                    Some(FlowSubView::Sub(ref name)) => {
                        ui.label("›");
                        ui.label(RichText::new(format!("«{name}»")).strong().small());
                        // "Edit all sub steps" — opens the existing branch editor
                        if let Some(si) = self.s.mac.subs.iter().position(|s| &s.name == name) {
                            if ui
                                .small_button("✎ Edit sub steps")
                                .on_hover_text("Open the branch editor for this subroutine")
                                .clicked()
                            {
                                self.s.mac.open_branch_editor(BranchCtx::SubSteps(si));
                            }
                        }
                    }
                    Some(FlowSubView::Group(idx)) => {
                        if let Some(MacroStep::Group { name, .. }) = self.s.mac.steps.get(idx) {
                            let name = name.clone();
                            ui.label("›");
                            ui.label(RichText::new(format!("◆ {name}")).strong().small());
                            if ui
                                .small_button("✎ Edit group steps")
                                .on_hover_text("Open the branch editor for this group")
                                .clicked()
                            {
                                self.s.mac.open_branch_editor(BranchCtx::GroupSteps(idx));
                            }
                        }
                    }
                    Some(FlowSubView::Repeat(idx)) => {
                        if let Some(MacroStep::Repeat { count, .. }) = self.s.mac.steps.get(idx) {
                            let count = *count;
                            ui.label("›");
                            ui.label(RichText::new(format!("↺ Repeat ×{count}")).strong().small());
                            if ui
                                .small_button("✎ Edit body steps")
                                .on_hover_text("Open the branch editor for this repeat loop")
                                .clicked()
                            {
                                self.s.mac.open_branch_editor(BranchCtx::RepeatSteps(idx));
                            }
                        }
                    }
                    None => {}
                }
            });
            ui.separator();
        }

        // ── Resolve which steps to display ────────────────────────────────────
        // Clone to avoid holding a borrow of `self` across the UI code below.
        let display_steps: Vec<MacroStep> = match &self.s.mac.flow_sub_view {
            None => self.s.mac.steps.clone(),
            Some(FlowSubView::Sub(name)) => {
                let name = name.clone();
                self.s.mac.subs
                    .iter()
                    .find(|s| s.name == name)
                    .map(|s| s.steps.clone())
                    .unwrap_or_default()
            }
            Some(FlowSubView::Group(idx)) => {
                let idx = *idx;
                match self.s.mac.steps.get(idx) {
                    Some(MacroStep::Group { steps, .. }) => steps.clone(),
                    _ => Vec::new(),
                }
            }
            Some(FlowSubView::Repeat(idx)) => {
                let idx = *idx;
                match self.s.mac.steps.get(idx) {
                    Some(MacroStep::Repeat { steps, .. }) => steps.clone(),
                    _ => Vec::new(),
                }
            }
        };

        if display_steps.is_empty() {
            ui.add_space(8.0);
            let msg = if in_sub {
                "No steps in this context yet.\nUse ✎ Edit steps above to add some."
            } else {
                "No steps yet.\nAdd steps or enable Record."
            };
            ui.label(RichText::new(msg).weak().italics());
            return;
        }

        let time = ui.ctx().input(|i| i.time);
        let elapsed_ms = self
            .s.mac.playback_step_start
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);

        // Playback tracking only applies to top-level steps
        let active_step = if in_sub { None } else { self.s.mac.playing_step };
        // Selection index: sub view uses flow_sub_selected, main uses selected_step
        let selected = if in_sub {
            self.s.mac.flow_sub_selected
        } else {
            self.s.mac.selected_step
        };

        // ── Add-step toolbar ──────────────────────────────────────────────────
        // Show in both main view and sub view (sub view inserts into the branch).
        if !self.s.mac.playing {
            let insert_pos = selected.map(|s| s + 1).unwrap_or(if in_sub {
                display_steps.len()
            } else {
                self.s.mac.steps.len()
            });
            let hint = if let Some(s) = selected {
                format!("after step {}", s + 1)
            } else {
                "at end".into()
            };
            ui.horizontal(|ui| {
                // ➕ Generic add step — opens the full step editor
                if ui
                    .button("➕")
                    .on_hover_text(format!("Add step ({hint})"))
                    .clicked()
                {
                    let branch = self.s.mac.flow_branch();
                    let in_branch = branch.is_some();
                    if in_branch {
                        self.s.mac.branch_ctx = branch;
                        self.s.mac.branch_sel = selected;
                    }
                    self.s.mac.open_step_editor(StepDraft::for_type(0), None, in_branch);
                }

                if !in_sub {
                    ui.separator();

                    // ⚓ Quick-insert a Label step at the selected position.
                    // Playback only looks for labels in the main steps.
                    if ui
                        .button("⚓ Label")
                        .on_hover_text(format!(
                            "Insert a Label anchor ({hint}) — use it as a jump target for loops"
                        ))
                        .clicked()
                    {
                        // Generate a unique label name
                        let existing: Vec<String> = self
                            .s.mac.steps
                            .iter()
                            .filter_map(|s| {
                                if let MacroStep::Label { name } = s {
                                    Some(name.clone())
                                } else {
                                    None
                                }
                            })
                            .collect();
                        let mut n = existing.len() + 1;
                        let label_name = loop {
                            let candidate = format!("label_{n}");
                            if !existing.contains(&candidate) {
                                break candidate;
                            }
                            n += 1;
                        };
                        let new_step = MacroStep::Label { name: label_name };
                        self.s.mac.insert_in_flow(insert_pos, new_step);
                    }
                }

                ui.separator();

                // 🔀 Quick-insert a JumpTo step
                let labels: Vec<String> = self
                    .s.mac.steps
                    .iter()
                    .filter_map(|s| {
                        if let MacroStep::Label { name } = s {
                            Some(name.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
                if !labels.is_empty() {
                    ui.weak("↻ Jump:");
                    egui::ComboBox::from_id_salt("flow_quick_jumpto")
                        .selected_text("— pick —")
                        .width(90.0)
                        .show_ui(ui, |ui| {
                            for lbl in &labels {
                                if ui.selectable_label(false, lbl.as_str()).clicked() {
                                    let new_step = MacroStep::JumpTo { label: lbl.clone() };
                                    self.s.mac.insert_in_flow(insert_pos, new_step);
                                }
                            }
                        });
                }
            });
            ui.separator();
        }

        let (layouts, total_h) = flow_graph::compute_layout(&display_steps);

        // Reserve vertical space for the branch-controls strip that appears below
        // the canvas.  Without this the ScrollArea fills the whole panel and the
        // controls scroll out of view.
        let selected_is_branching = !in_sub
            && !self.s.mac.playing
            && self
                .s.mac.selected_step
                .and_then(|i| self.s.mac.steps.get(i))
                .map_or(false, |step| {
                    matches!(
                        step,
                        MacroStep::IfPixelMatch { .. }
                            | MacroStep::IfRegionMatch { .. }
                            | MacroStep::IfOcrContains { .. }
                            | MacroStep::VerifyRegion { .. }
                            | MacroStep::VerifyRegionOcr { .. }
                            | MacroStep::VerifyRegionImage { .. }
                            | MacroStep::WaitForPixel { .. }
                    )
                });
        // pass/fail steps need two branch rows; timeout-only steps need one
        let has_two_branches =
            self.s.mac.selected_step
                .and_then(|i| self.s.mac.steps.get(i))
                .map_or(false, |step| {
                    matches!(
                        step,
                        MacroStep::IfPixelMatch { .. }
                            | MacroStep::IfRegionMatch { .. }
                            | MacroStep::IfOcrContains { .. }
                    )
                });
        let branch_reserve: f32 = if selected_is_branching {
            // separator(8) + header(24) + space(4) + branch rows
            // pass/fail rows: 22+28+4 = 54px each
            // timeout row has an extra label line: 22+20+28+4 = 74px
            36.0 + if has_two_branches { 2.0 * 56.0 } else { 76.0 } + 28.0
        } else {
            0.0
        };
        // The add-step toolbar above the canvas also consumes ~32px when not playing
        let toolbar_h = if self.s.mac.playing { 0.0 } else { 32.0 };
        let canvas_max_h = (ui.available_height() - branch_reserve - toolbar_h).max(80.0);

        egui::ScrollArea::both()
            .auto_shrink([false; 2])
            .max_height(canvas_max_h)
            .show(ui, |ui| {
                let (canvas_rect, _) =
                    ui.allocate_exact_size(vec2(CANVAS_W, total_h), Sense::hover());

                // Dark canvas background
                ui.painter().rect_filled(
                    canvas_rect,
                    CornerRadius::ZERO,
                    Color32::from_rgb(22, 26, 34),
                );

                let painter = ui.painter_at(canvas_rect);

                flow_graph::draw_flow(
                    &painter,
                    canvas_rect.min,
                    &layouts,
                    &display_steps,
                    active_step,
                    time,
                    elapsed_ms,
                );

                for layout in &layouts {
                    let abs = flow_graph::abs_rect(canvas_rect.min, layout);
                    let step = &display_steps[layout.step_idx];

                    // Step-number badge
                    flow_graph::draw_step_badge(
                        &painter,
                        abs,
                        layout.step_idx + 1,
                        active_step == Some(layout.step_idx),
                    );

                    // "Drill-in" indicator on expandable nodes (in main view)
                    if !in_sub {
                        let drillable = match step {
                            MacroStep::CallSub { name } => self
                                .s.mac.subs
                                .iter()
                                .any(|s| &s.name == name && !s.steps.is_empty()),
                            MacroStep::Group { steps: gs, .. } => !gs.is_empty(),
                            MacroStep::Repeat { steps: rs, .. } => !rs.is_empty(),
                            _ => false,
                        };
                        if drillable {
                            painter.text(
                                abs.right_bottom() - vec2(3.0, 3.0),
                                egui::Align2::RIGHT_BOTTOM,
                                "⤵",
                                FontId::proportional(9.5),
                                Color32::from_rgb(100, 220, 170),
                            );
                        }
                    }

                    // Selection highlight
                    if selected == Some(layout.step_idx) && active_step != Some(layout.step_idx) {
                        painter.rect_stroke(
                            abs,
                            CornerRadius::same(4),
                            Stroke::new(2.0, Color32::from_rgb(210, 210, 255)),
                            egui::StrokeKind::Middle,
                        );
                    }

                    // Interaction
                    let node_id = egui::Id::unique(("flow_node", in_sub, layout.step_idx));
                    let resp = ui.interact(abs, node_id, Sense::click());

                    if resp.clicked() {
                        if in_sub {
                            self.s.mac.flow_sub_selected = Some(layout.step_idx);
                        } else {
                            self.s.mac.select(Some(layout.step_idx));
                        }
                    }

                    if resp.double_clicked() {
                        if !in_sub {
                            // Main view: drill into CallSub / Group; edit everything else
                            match step {
                                MacroStep::CallSub { name } => {
                                    let name = name.clone();
                                    let has_steps = self
                                        .s.mac.subs
                                        .iter()
                                        .any(|s| s.name == name && !s.steps.is_empty());
                                    if has_steps {
                                        self.s.mac.flow_sub_view = Some(FlowSubView::Sub(name));
                                        self.s.mac.flow_sub_selected = None;
                                    } else if let Some(si) =
                                        self.s.mac.subs.iter().position(|s| s.name == name)
                                    {
                                        // Sub exists but is empty: open its editor
                                        self.s.mac.open_branch_editor(BranchCtx::SubSteps(si));
                                    }
                                }
                                MacroStep::Group { steps: gs, .. } if !gs.is_empty() => {
                                    self.s.mac.flow_sub_view = Some(FlowSubView::Group(layout.step_idx));
                                    self.s.mac.flow_sub_selected = None;
                                }
                                MacroStep::Repeat { steps: rs, .. } if !rs.is_empty() => {
                                    self.s.mac.flow_sub_view = Some(FlowSubView::Repeat(layout.step_idx));
                                    self.s.mac.flow_sub_selected = None;
                                }
                                _ => {
                                    let at = Some(layout.step_idx);
                                    self.s.mac.open_step_editor(step_to_draft(step), at, false);
                                }
                            }
                        } else {
                            // Sub view: select only (edit via ✎ Edit sub steps)
                            self.s.mac.flow_sub_selected = Some(layout.step_idx);
                        }
                    }

                    // Tooltip hints
                    if !in_sub {
                        match step {
                            MacroStep::CallSub { name } => {
                                let has_steps = self
                                    .s.mac.subs
                                    .iter()
                                    .any(|s| &s.name == name && !s.steps.is_empty());
                                if has_steps {
                                    resp.on_hover_text(
                                        "Double-click to drill into this subroutine",
                                    );
                                }
                            }
                            MacroStep::Group { steps: gs, .. } if !gs.is_empty() => {
                                resp.on_hover_text("Double-click to drill into this group");
                            }
                            MacroStep::Repeat { steps: rs, .. } if !rs.is_empty() => {
                                resp.on_hover_text("Double-click to drill into this repeat loop");
                            }
                            _ => {}
                        }
                    } else {
                        resp.on_hover_text("Click to select · use ✎ Edit sub steps to edit");
                    }
                }
            }); // end ScrollArea

        // ── Bottom info / branch controls ─────────────────────────────────────
        if in_sub {
            // Sub view: read-only info for the selected step
            if let Some(si) = self.s.mac.flow_sub_selected {
                if let Some(step) = display_steps.get(si) {
                    let lbl = flow_graph::short_label(step);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("  Step {}  ·  {lbl}", si + 1))
                                .small()
                                .weak(),
                        );
                    });
                    ui.weak("To edit branches, use ✎ Edit sub steps above.");
                }
            }
        } else {
            // Main view: full branch controls for decision nodes
            if !self.s.mac.playing {
                let is_branching =
                    self.s.mac.selected_step
                        .and_then(|i| self.s.mac.steps.get(i))
                        .map_or(false, |step| {
                            matches!(
                                step,
                                MacroStep::IfPixelMatch { .. }
                                    | MacroStep::IfRegionMatch { .. }
                                    | MacroStep::IfOcrContains { .. }
                                    | MacroStep::VerifyRegion { .. }
                                    | MacroStep::VerifyRegionOcr { .. }
                                    | MacroStep::VerifyRegionImage { .. }
                                    | MacroStep::WaitForPixel { .. }
                            )
                        });
                if is_branching {
                    let sel = self.s.mac.selected_step.unwrap();
                    self.show_branch_controls(ui, sel);
                }
            }
        }
    }

    // ── Branch-controls panel (shown below the flow graph) ────────────────────

    /// Show branch routing controls for the selected decision / verify node.
    ///
    /// This lets the user:
    ///  - see how many steps are in each branch
    ///  - open the full branch editor with one click
    ///  - set a "quick redirect" (appends / replaces a trailing JumpTo in the
    ///    branch) without opening the editor at all
    fn show_branch_controls(&mut self, ui: &mut egui::Ui, sel: usize) {
        use crate::gui::flow_graph::short_label;

        let step_label: String = self
            .s.mac.steps
            .get(sel)
            .map(|s| short_label(s).chars().take(28).collect())
            .unwrap_or_default();

        ui.separator();
        ui.add_space(2.0);
        ui.label(
            RichText::new(format!("Branches  ·  step {}  {step_label}", sel + 1))
                .strong()
                .small(),
        );
        ui.add_space(4.0);

        // Collect known label names for the dropdown once (avoids borrow issues)
        let known_labels: Vec<String> = self
            .s.mac.steps
            .iter()
            .filter_map(|s| {
                if let MacroStep::Label { name } = s {
                    Some(name.clone())
                } else {
                    None
                }
            })
            .collect();

        let has_pass_branch = matches!(
            self.s.mac.steps.get(sel),
            Some(MacroStep::IfPixelMatch { .. })
                | Some(MacroStep::IfRegionMatch { .. })
                | Some(MacroStep::IfOcrContains { .. })
        );
        let has_fail_branch = has_pass_branch;
        let has_timeout_branch = matches!(
            self.s.mac.steps.get(sel),
            Some(MacroStep::VerifyRegion { .. })
                | Some(MacroStep::VerifyRegionOcr { .. })
                | Some(MacroStep::VerifyRegionImage { .. })
                | Some(MacroStep::WaitForPixel { .. })
        );

        // ── PASS branch ───────────────────────────────────────────────────────
        if has_pass_branch {
            let branch = BranchCtx::IfPass(sel)
                .get_steps(&self.s.mac.steps, &self.s.mac.subs)
                .to_vec();
            let mut redirect = get_jumpto_from_branch(&branch);
            let orig_redirect = redirect.clone();

            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(55, 200, 80), "✓ Pass");
                ui.weak(format!("({} steps)", branch.len()));
                if ui
                    .small_button("✎ Edit")
                    .on_hover_text("Edit pass-branch steps")
                    .clicked()
                {
                    self.s.mac.open_branch_editor(BranchCtx::IfPass(sel));
                }
            });
            ui.horizontal(|ui| {
                ui.weak("↳ jump to:");
                egui::ComboBox::from_id_salt("flow_pass_redirect")
                    .selected_text(redirect.as_deref().unwrap_or("— next step —"))
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut redirect, None, "— next step —");
                        for lbl in &known_labels {
                            ui.selectable_value(&mut redirect, Some(lbl.clone()), lbl.as_str());
                        }
                    });
            });
            if redirect != orig_redirect {
                let mut new_branch = branch;
                set_jumpto_in_branch(&mut new_branch, redirect);
                self.s.mac.set_branch(&BranchCtx::IfPass(sel), new_branch);
            }
            ui.add_space(4.0);
        }

        // ── FAIL branch ───────────────────────────────────────────────────────
        if has_fail_branch {
            let branch = BranchCtx::IfFail(sel)
                .get_steps(&self.s.mac.steps, &self.s.mac.subs)
                .to_vec();
            let mut redirect = get_jumpto_from_branch(&branch);
            let orig_redirect = redirect.clone();

            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(220, 90, 70), "✗ Fail");
                ui.weak(format!("({} steps)", branch.len()));
                if ui
                    .small_button("✎ Edit")
                    .on_hover_text("Edit fail-branch steps")
                    .clicked()
                {
                    self.s.mac.open_branch_editor(BranchCtx::IfFail(sel));
                }
            });
            ui.horizontal(|ui| {
                ui.weak("↳ jump to:");
                egui::ComboBox::from_id_salt("flow_fail_redirect")
                    .selected_text(redirect.as_deref().unwrap_or("— next step —"))
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut redirect, None, "— next step —");
                        for lbl in &known_labels {
                            ui.selectable_value(&mut redirect, Some(lbl.clone()), lbl.as_str());
                        }
                    });
            });
            if redirect != orig_redirect {
                let mut new_branch = branch;
                set_jumpto_in_branch(&mut new_branch, redirect);
                self.s.mac.set_branch(&BranchCtx::IfFail(sel), new_branch);
            }
            ui.add_space(4.0);
        }

        // ── TIMEOUT / FAIL branch ─────────────────────────────────────────────
        if has_timeout_branch {
            let branch = BranchCtx::OnTimeout(sel)
                .get_steps(&self.s.mac.steps, &self.s.mac.subs)
                .to_vec();
            let mut redirect = get_jumpto_from_branch(&branch);
            let orig_redirect = redirect.clone();

            ui.horizontal(|ui| {
                // For Verify/Wait steps "timeout" == "condition not met" == fail
                ui.colored_label(Color32::from_rgb(220, 90, 70), "✗ Fail");
                ui.weak("(condition not met / timeout)");
            });
            ui.horizontal(|ui| {
                ui.weak(format!("  {} steps in branch", branch.len()));
                if ui
                    .small_button("✎ Edit")
                    .on_hover_text("Edit what runs when the condition is not met")
                    .clicked()
                {
                    self.s.mac.open_branch_editor(BranchCtx::OnTimeout(sel));
                }
            });
            ui.horizontal(|ui| {
                ui.weak("↳ jump to:");
                egui::ComboBox::from_id_salt("flow_timeout_redirect")
                    .selected_text(redirect.as_deref().unwrap_or("— next step —"))
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut redirect, None, "— next step —");
                        for lbl in &known_labels {
                            ui.selectable_value(&mut redirect, Some(lbl.clone()), lbl.as_str());
                        }
                    });
            });
            if redirect != orig_redirect {
                let mut new_branch = branch;
                set_jumpto_in_branch(&mut new_branch, redirect);
                self.s.mac.set_branch(&BranchCtx::OnTimeout(sel), new_branch);
            }

            if known_labels.is_empty() {
                ui.add_space(2.0);
                ui.colored_label(
                    Color32::from_rgb(180, 140, 40),
                    "⚠ Add a Label step above the retry point to enable jump targets",
                );
            }
        }
    }

    // ── Playback ──────────────────────────────────────────────────────────────

    fn start_playback(&mut self) {
        if self.s.read_only {
            self.s.status = "Read-only: untick Read-only in the toolbar to play a macro".into();
            return;
        }
        self.s.mac.playing = true;
        self.s.mac.play_paused = false;
        self.s.mac.play_paused_reason = String::new();
        self.s.mac.play_status = "Starting…".into();
        self.s.status = "Playing macro…".into();
        for o in &mut self.s.mac.overlays {
            o.status = RegionStatus::Pending;
        }

        // Scale recorded coordinates to the current VNC resolution.
        // If no resolution was recorded (old macros) use 1:1.
        let (scale_x, scale_y) = if self.s.mac.record_w > 0 && self.s.mac.record_h > 0 {
            (
                self.s.vnc_w as f32 / self.s.mac.record_w as f32,
                self.s.vnc_h as f32 / self.s.mac.record_h as f32,
            )
        } else {
            (1.0, 1.0)
        };

        // Cancel any earlier macro still running before it gets a flag of
        // its own; the new one starts with the flag unset.
        self.s.mac.play_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.s.mac.play_stop = Default::default();
        self.s.mac.play_ending = true;
        self.s.send_cmd(VncCommand::PlayMacro {
                steps: self.s.mac.steps.clone(),
                subs: self.s.mac.subs.clone(),
                scale_x,
                scale_y,
                stopped: self.s.mac.play_stop.clone(),
            })
            .ok();
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Ask for the file to save as (with a suggested name) or to open.
#[cfg(not(test))]
fn ask_for_file(save_as: Option<&str>) -> Option<std::path::PathBuf> {
    let dialog = rfd::FileDialog::new().add_filter("Macro JSON", &["json"]);
    match save_as {
        Some(name) => dialog.set_file_name(name).save_file(),
        None => dialog.pick_file(),
    }
}
#[cfg(test)]
use ui_tests::ask_for_file;

fn fmt_step(s: &MacroStep) -> String {
    match s {
        MacroStep::Click { x, y } => format!("Click ({x},{y})"),
        MacroStep::DoubleClick { x, y } => format!("Dbl-click ({x},{y})"),
        MacroStep::RightClick { x, y } => format!("R-click ({x},{y})"),
        MacroStep::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => format!("Drag ({from_x},{from_y})→({to_x},{to_y})"),
        MacroStep::TypeText { text } => format!("Type {:?}", text.chars().take(18).collect::<String>()),
        MacroStep::KeyPress { keysym } => format!("Key 0x{keysym:04X}"),
        MacroStep::KeyCombo { key, .. } => format!("Combo 0x{key:04X}"),
        MacroStep::WaitMs { ms } => format!("Wait {ms} ms"),
        MacroStep::VerifyRegion { label, .. } => format!("✓ \"{label}\""),
        MacroStep::VerifyRegionOcr { label, .. } => format!("[T] \"{label}\""),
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
        MacroStep::VerifyRegionImage { label, w, h, .. } => format!("[img] \"{label}\" ({w}×{h})"),
        MacroStep::Repeat { count, steps } => format!("↺ ×{count} ({} steps)", steps.len()),
    }
}

fn click_pos(s: &MacroStep) -> Option<(u16, u16)> {
    match s {
        MacroStep::Click { x, y }
        | MacroStep::DoubleClick { x, y }
        | MacroStep::RightClick { x, y } => Some((*x, *y)),
        _ => None,
    }
}

// ── Step draft helpers ────────────────────────────────────────────────────────

/// Convert a `MacroStep` into a flat `StepDraft` for the editor UI.
fn step_to_draft(step: &MacroStep) -> StepDraft {
    let mut d = StepDraft::default();
    match step {
        MacroStep::Click { x, y } => {
            d.type_idx = 0;
            d.x = x.to_string();
            d.y = y.to_string();
        }
        MacroStep::DoubleClick { x, y } => {
            d.type_idx = 1;
            d.x = x.to_string();
            d.y = y.to_string();
        }
        MacroStep::RightClick { x, y } => {
            d.type_idx = 2;
            d.x = x.to_string();
            d.y = y.to_string();
        }
        MacroStep::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => {
            d.type_idx = 3;
            d.from_x = from_x.to_string();
            d.from_y = from_y.to_string();
            d.to_x = to_x.to_string();
            d.to_y = to_y.to_string();
        }
        MacroStep::TypeText { text } => {
            d.type_idx = 4;
            d.text = text.clone();
        }
        MacroStep::KeyPress { keysym } => {
            d.type_idx = 5;
            d.keysym_str = format!("{keysym:04X}");
        }
        MacroStep::KeyCombo { modifiers, key } => {
            d.type_idx = 6;
            d.keysym_str = format!("{key:04X}");
            d.modifiers_str = modifiers
                .iter()
                .map(|m| format!("{m:04X}"))
                .collect::<Vec<_>>()
                .join(" ");
        }
        MacroStep::WaitMs { ms } => {
            d.type_idx = 7;
            d.ms = ms.to_string();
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
            d.type_idx = 8;
            d.x = x.to_string();
            d.y = y.to_string();
            d.r = r.to_string();
            d.g = g.to_string();
            d.b = b.to_string();
            d.tolerance = tolerance.to_string();
            d.timeout_ms = timeout_ms.to_string();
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
            d.type_idx = 9;
            d.x = x.to_string();
            d.y = y.to_string();
            d.w = w.to_string();
            d.h = h.to_string();
            d.expected_r = expected_r.to_string();
            d.expected_g = expected_g.to_string();
            d.expected_b = expected_b.to_string();
            d.tolerance = tolerance.to_string();
            d.timeout_ms = timeout_ms.to_string();
            d.label = label.clone();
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
            d.type_idx = 10;
            d.x = x.to_string();
            d.y = y.to_string();
            d.w = w.to_string();
            d.h = h.to_string();
            d.expected_text = expected_text.clone();
            d.timeout_ms = timeout_ms.to_string();
            d.label = label.clone();
        }
        MacroStep::Screenshot { path } => {
            d.type_idx = 11;
            d.path = path.clone();
        }
        MacroStep::Comment { text } => {
            d.type_idx = 12;
            d.text = text.clone();
        }
        MacroStep::Group { name, .. } => {
            d.type_idx = 13;
            d.text = name.clone();
        }
        MacroStep::IfPixelMatch {
            x,
            y,
            r,
            g,
            b,
            tolerance,
            ..
        } => {
            d.type_idx = 14;
            d.x = x.to_string();
            d.y = y.to_string();
            d.r = r.to_string();
            d.g = g.to_string();
            d.b = b.to_string();
            d.tolerance = tolerance.to_string();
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
            ..
        } => {
            d.type_idx = 15;
            d.x = x.to_string();
            d.y = y.to_string();
            d.w = w.to_string();
            d.h = h.to_string();
            d.expected_r = expected_r.to_string();
            d.expected_g = expected_g.to_string();
            d.expected_b = expected_b.to_string();
            d.tolerance = tolerance.to_string();
        }
        MacroStep::IfOcrContains {
            x,
            y,
            w,
            h,
            expected_text,
            ..
        } => {
            d.type_idx = 16;
            d.x = x.to_string();
            d.y = y.to_string();
            d.w = w.to_string();
            d.h = h.to_string();
            d.expected_text = expected_text.clone();
        }
        MacroStep::CallSub { name } => {
            d.type_idx = 17;
            d.text = name.clone();
        }
        MacroStep::Label { name } => {
            d.type_idx = 18;
            d.text = name.clone();
        }
        MacroStep::JumpTo { label } => {
            d.type_idx = 19;
            d.text = label.clone();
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
            d.type_idx = 20;
            d.x = x.to_string();
            d.y = y.to_string();
            d.w = w.to_string();
            d.h = h.to_string();
            d.reference_png = reference_png.clone();
            d.tolerance = tolerance.to_string();
            d.match_pct = match_pct.to_string();
            d.timeout_ms = timeout_ms.to_string();
            d.label = label.clone();
        }
        MacroStep::Repeat { count, .. } => {
            d.type_idx = 21;
            d.count = count.to_string();
        }
    }
    d
}

/// Try to rebuild a `MacroStep` from a `StepDraft`.  Returns `None` if
/// required numeric fields cannot be parsed (e.g. non-numeric coordinates).
fn draft_to_step(d: &StepDraft) -> Option<MacroStep> {
    let pu16 = |s: &str| -> Option<u16> { s.trim().parse().ok() };
    let pu8 = |s: &str| -> u8 { s.trim().parse().unwrap_or(0) };
    let pu64 = |s: &str| -> u64 { s.trim().parse().unwrap_or(0) };
    let phex = |s: &str| -> Option<u32> { u32::from_str_radix(s.trim(), 16).ok() };

    Some(match d.type_idx {
        0 => MacroStep::Click {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
        },
        1 => MacroStep::DoubleClick {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
        },
        2 => MacroStep::RightClick {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
        },
        3 => MacroStep::Drag {
            from_x: pu16(&d.from_x)?,
            from_y: pu16(&d.from_y)?,
            to_x: pu16(&d.to_x)?,
            to_y: pu16(&d.to_y)?,
        },
        4 => MacroStep::TypeText {
            text: d.text.clone(),
        },
        5 => MacroStep::KeyPress {
            keysym: phex(&d.keysym_str)?,
        },
        6 => {
            let modifiers = d
                .modifiers_str
                .split_whitespace()
                .filter_map(|s| u32::from_str_radix(s, 16).ok())
                .collect();
            MacroStep::KeyCombo {
                modifiers,
                key: phex(&d.keysym_str)?,
            }
        }
        7 => MacroStep::WaitMs { ms: pu64(&d.ms) },
        8 => MacroStep::WaitForPixel {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            r: pu8(&d.r),
            g: pu8(&d.g),
            b: pu8(&d.b),
            tolerance: pu8(&d.tolerance),
            timeout_ms: pu64(&d.timeout_ms),
            on_timeout: vec![],
        },
        9 => MacroStep::VerifyRegion {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            w: pu16(&d.w)?,
            h: pu16(&d.h)?,
            expected_r: pu8(&d.expected_r),
            expected_g: pu8(&d.expected_g),
            expected_b: pu8(&d.expected_b),
            tolerance: pu8(&d.tolerance),
            timeout_ms: pu64(&d.timeout_ms),
            label: d.label.clone(),
            on_timeout: vec![],
        },
        10 => MacroStep::VerifyRegionOcr {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            w: pu16(&d.w)?,
            h: pu16(&d.h)?,
            expected_text: d.expected_text.clone(),
            timeout_ms: pu64(&d.timeout_ms),
            label: d.label.clone(),
            on_timeout: vec![],
        },
        11 => MacroStep::Screenshot {
            path: d.path.clone(),
        },
        12 => MacroStep::Comment {
            text: d.text.clone(),
        },
        13 => MacroStep::Group {
            name: d.text.clone(),
            steps: vec![],
        },
        14 => MacroStep::IfPixelMatch {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            r: pu8(&d.r),
            g: pu8(&d.g),
            b: pu8(&d.b),
            tolerance: pu8(&d.tolerance),
            on_pass: vec![],
            on_fail: vec![],
        },
        15 => MacroStep::IfRegionMatch {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            w: pu16(&d.w)?,
            h: pu16(&d.h)?,
            expected_r: pu8(&d.expected_r),
            expected_g: pu8(&d.expected_g),
            expected_b: pu8(&d.expected_b),
            tolerance: pu8(&d.tolerance),
            on_pass: vec![],
            on_fail: vec![],
        },
        16 => MacroStep::IfOcrContains {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            w: pu16(&d.w)?,
            h: pu16(&d.h)?,
            expected_text: d.expected_text.clone(),
            on_pass: vec![],
            on_fail: vec![],
        },
        17 => MacroStep::CallSub {
            name: d.text.clone(),
        },
        18 => MacroStep::Label {
            name: d.text.clone(),
        },
        19 => MacroStep::JumpTo {
            label: d.text.clone(),
        },
        21 => MacroStep::Repeat {
            count: d.count.trim().parse().unwrap_or(1),
            steps: vec![],
        },
        20 => MacroStep::VerifyRegionImage {
            x: pu16(&d.x)?,
            y: pu16(&d.y)?,
            w: pu16(&d.w)?,
            h: pu16(&d.h)?,
            reference_png: d.reference_png.clone(),
            tolerance: pu8(&d.tolerance),
            match_pct: d.match_pct.trim().parse().unwrap_or(0.95),
            timeout_ms: pu64(&d.timeout_ms),
            label: d.label.clone(),
            on_timeout: vec![],
        },
        _ => return None,
    })
}

/// Extract a rectangular region from the VNC framebuffer and encode as a base64 PNG.
/// Returns an empty string if the frame is empty or the region is zero-sized.
fn capture_region_png(fb: &[u8], fw: u16, fh: u16, rx: u16, ry: u16, rw: u16, rh: u16) -> String {
    if fb.is_empty() || rw == 0 || rh == 0 {
        return String::new();
    }
    let (fw, fh) = (fw as usize, fh as usize);
    let (rx, ry, rw, rh) = (rx as usize, ry as usize, rw as usize, rh as usize);
    let mut img = image::RgbaImage::new(rw as u32, rh as u32);
    for row in 0..rh {
        let fy = ry + row;
        if fy >= fh {
            break;
        }
        for col in 0..rw {
            let fx = rx + col;
            if fx >= fw {
                break;
            }
            let i = (fy * fw + fx) * 4;
            if i + 3 < fb.len() {
                img.put_pixel(
                    col as u32,
                    row as u32,
                    image::Rgba([fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]),
                );
            }
        }
    }
    let mut buf = Vec::new();
    use image::ImageEncoder as _;
    if image::codecs::png::PngEncoder::new(&mut buf)
        .write_image(
            img.as_raw(),
            rw as u32,
            rh as u32,
            image::ExtendedColorType::Rgba8,
        )
        .is_err()
    {
        return String::new();
    }
    base64::engine::general_purpose::STANDARD.encode(&buf)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)) as u8
}

/// Return the jump-target label if the last step in `branch` is a `JumpTo`.
fn get_jumpto_from_branch(branch: &[MacroStep]) -> Option<String> {
    branch.last().and_then(|s| {
        if let MacroStep::JumpTo { label } = s {
            Some(label.clone())
        } else {
            None
        }
    })
}

/// Set (or clear) a trailing `JumpTo` in `branch`.
///
/// - If `target` is `Some(label)` and the last step is already a `JumpTo`,
///   it is replaced; otherwise a new `JumpTo` is appended.
/// - If `target` is `None`, any trailing `JumpTo` is removed.
fn set_jumpto_in_branch(branch: &mut Vec<MacroStep>, target: Option<String>) {
    // Remove an existing trailing JumpTo
    if matches!(branch.last(), Some(MacroStep::JumpTo { .. })) {
        branch.pop();
    }
    // Add the new target
    if let Some(label) = target {
        if !label.is_empty() {
            branch.push(MacroStep::JumpTo { label });
        }
    }
}

/// Whether `wanted` holds for any of `steps` or of the steps inside them.
fn any_step(steps: &[MacroStep], wanted: &dyn Fn(&MacroStep) -> bool) -> bool {
    steps.iter().any(|step| {
        let inside = |list: &BranchCtx| {
            any_step(list.get_steps(std::slice::from_ref(step), &[]), wanted)
        };
        wanted(step) || OWN_LISTS.iter().any(inside)
    })
}

fn jumps_to(steps: &[MacroStep], label: &str) -> bool {
    any_step(steps, &|step| matches!(step, MacroStep::JumpTo { label: to } if to == label))
}

fn types_text(steps: &[MacroStep]) -> bool {
    any_step(steps, &|step| matches!(step, MacroStep::TypeText { .. }))
}

/// Recursively walk all steps (and nested branches) and update any
/// `JumpTo { label }` whose label equals `old_name` to `new_name`.
/// Also updates JumpTo steps embedded in on_pass / on_fail / on_timeout branches.
fn rename_label_references(steps: &mut Vec<MacroStep>, old_name: &str, new_name: &str) {
    for step in steps.iter_mut() {
        match step {
            MacroStep::JumpTo { label } if label == old_name => {
                *label = new_name.to_string();
            }
            MacroStep::Group { steps: inner, .. } | MacroStep::Repeat { steps: inner, .. } => {
                rename_label_references(inner, old_name, new_name);
            }
            MacroStep::IfPixelMatch {
                on_pass, on_fail, ..
            }
            | MacroStep::IfRegionMatch {
                on_pass, on_fail, ..
            }
            | MacroStep::IfOcrContains {
                on_pass, on_fail, ..
            } => {
                rename_label_references(on_pass, old_name, new_name);
                rename_label_references(on_fail, old_name, new_name);
            }
            MacroStep::VerifyRegion { on_timeout, .. }
            | MacroStep::VerifyRegionOcr { on_timeout, .. }
            | MacroStep::VerifyRegionImage { on_timeout, .. }
            | MacroStep::WaitForPixel { on_timeout, .. } => {
                rename_label_references(on_timeout, old_name, new_name);
            }
            _ => {}
        }
    }
}

fn timer_bar_color(pct: f32) -> Color32 {
    if pct > 0.5 {
        Color32::from_rgb(60, 200, 80)
    } else if pct > 0.2 {
        Color32::from_rgb(220, 185, 40)
    } else {
        Color32::from_rgb(220, 60, 60)
    }
}

/// Average colour of a rectangular region from a raw RGBA byte slice.
fn sample_region_color(
    data: &[u8],
    fw: u16,
    fh: u16,
    rx: u16,
    ry: u16,
    rw: u16,
    rh: u16,
) -> (u8, u8, u8) {
    if data.is_empty() || rw == 0 || rh == 0 {
        return (128, 128, 128);
    }
    let (fw, fh) = (fw as usize, fh as usize);
    let (mut rs, mut gs, mut bs, mut n) = (0u64, 0u64, 0u64, 0u64);
    for y in ry as usize..(ry + rh) as usize {
        if y >= fh {
            break;
        }
        for x in rx as usize..(rx + rw) as usize {
            if x >= fw {
                break;
            }
            let i = (y * fw + x) * 4;
            if i + 2 < data.len() {
                rs += data[i] as u64;
                gs += data[i + 1] as u64;
                bs += data[i + 2] as u64;
                n += 1;
            }
        }
    }
    if n == 0 {
        return (128, 128, 128);
    }
    ((rs / n) as u8, (gs / n) as u8, (bs / n) as u8)
}

#[cfg(test)]
#[path = "macro_ui_tests.rs"]
mod ui_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::TlsPolicy;
    use crate::hosts::HostList;
    use std::sync::atomic::Ordering;

    /// The list of steps shows the start of a text, cut between letters.
    #[test]
    fn a_step_with_accents_can_be_listed() {
        for cut in 0..20 {
            let text = format!("{}éé日本", "a".repeat(cut));
            assert!(fmt_step(&MacroStep::TypeText { text: text.clone() }).starts_with("Type"));
            let ocr = MacroStep::IfOcrContains {
                x: 0,
                y: 0,
                w: 1,
                h: 1,
                expected_text: text,
                on_pass: vec![],
                on_fail: vec![],
            };
            assert!(!fmt_step(&ocr).is_empty());
        }
    }

    #[test]
    fn switching_macros_off_stops_every_session_and_keeps_its_macro() {
        let first = super::super::VncSession::placeholder();
        let mut app =
            OptiVncApp::assemble(first, HostList::default(), TlsPolicy::default(), false, false);
        app.set_macros_enabled(true);
        let steps = vec![MacroStep::Click { x: 1, y: 2 }, MacroStep::WaitMs { ms: 60_000 }];

        // One tab plays; a detached window records.
        let playing = app.sessions.focused().unwrap();
        app.with_session(playing, |app| {
            app.s.mac.steps = steps.clone();
            app.start_playback();
        });
        let recording = app.open_blank_session();
        app.sessions.detach(recording);
        {
            let mac = &mut app.sessions.get_mut(recording).unwrap().state.mac;
            mac.steps = steps.clone();
            mac.macro_name = "unsaved".into();
            mac.recording = true;
        }
        let stopped = app.sessions.get(playing).unwrap().state.mac.play_stop.clone();
        assert!(!stopped.load(Ordering::Relaxed));

        app.set_macros_enabled(false);
        assert!(stopped.load(Ordering::Relaxed), "the rest of the macro is dropped");
        for id in [playing, recording] {
            let mac = &app.sessions.get(id).unwrap().state.mac;
            assert!(!mac.playing && !mac.play_paused && !mac.recording);
            assert_eq!(mac.steps, steps);
        }
        assert_eq!(app.sessions.get(recording).unwrap().state.mac.macro_name, "unsaved");

        // Switching on again starts nothing, and a new playback is not
        // stopped by the old one's stop.
        app.set_macros_enabled(true);
        let mac = &app.sessions.get(playing).unwrap().state.mac;
        assert!(!mac.playing && stopped.load(Ordering::Relaxed));
        app.with_session(playing, |app| app.start_playback());
        let mac = &app.sessions.get(playing).unwrap().state.mac;
        assert!(mac.playing && !mac.play_stop.load(Ordering::Relaxed));
        assert!(stopped.load(Ordering::Relaxed));
    }

    #[test]
    fn the_end_of_a_stopped_playback_does_not_end_a_newer_one() {
        let first = super::super::VncSession::placeholder();
        let mut app =
            OptiVncApp::assemble(first, HostList::default(), TlsPolicy::default(), false, false);
        app.set_macros_enabled(true);
        let id = app.sessions.focused().unwrap();
        app.with_session(id, |app| {
            app.s.mac.steps = vec![MacroStep::WaitMs { ms: 60_000 }];
            app.start_playback();
        });
        let old = app.sessions.get(id).unwrap().state.mac.play_stop.clone();
        app.set_macros_enabled(false);
        // Play stays off until the stopped playback has reported its end.
        assert!(app.sessions.get(id).unwrap().state.mac.play_ending);

        app.with_session(id, |app| app.on_playback_event(BridgeEvent::PlaybackStopped));
        let state = &app.sessions.get(id).unwrap().state;
        assert!(!state.mac.play_ending && !state.mac.playing);
        assert_eq!(state.status, "Playback stopped");

        // A newer playback is cancelled-and-replaced flag-wise, and a late
        // event of an inactive playback changes nothing.
        app.with_session(id, |app| app.start_playback());
        assert!(old.load(Ordering::Relaxed));
        app.with_session(id, |app| {
            app.s.mac.playing = false;
            app.s.status = "kept".into();
            app.on_playback_event(BridgeEvent::PlaybackDone);
        });
        assert_eq!(app.sessions.get(id).unwrap().state.status, "kept");
    }
}
