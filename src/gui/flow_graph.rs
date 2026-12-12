/// Visual flowchart renderer for macro steps.
///
/// Draws a top-down flow diagram with:
/// - Rounded rectangles for action steps
/// - Diamonds (rhomboids) for decision / verify steps
/// - Connector arrows for the happy path
/// - Branch labels (fail / timeout) on decision nodes
/// - Redirect arrows when a branch ends in a JumpTo
/// - Active-node highlight + countdown timer bar
/// - Back-edge arrows for top-level JumpTo steps
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};

use crate::macro_engine::MacroStep;

// ── Canvas geometry constants ─────────────────────────────────────────────────

pub const CANVAS_W: f32 = 320.0;
const NODE_W: f32 = 210.0;
const ACTION_H: f32 = 46.0;
const DECISION_H: f32 = 60.0;
const V_GAP: f32 = 38.0;
const SIDE_X: f32 = (CANVAS_W - NODE_W) / 2.0;
/// X-coordinate for right-side redirect arrow routing (stays outside node column).
const REDIRECT_X: f32 = CANVAS_W - 8.0;

// ── Data structures ───────────────────────────────────────────────────────────

pub struct BranchInfo {
    pub pass_count: usize,
    pub fail_count: usize,
    pub timeout_count: usize,
}

pub struct NodeLayout {
    pub step_idx: usize,
    /// Bounding rect in canvas-relative coords (origin = canvas top-left)
    pub rect: Rect,
    pub is_decision: bool,
    pub timeout_ms: u64,
    pub branch: BranchInfo,
    /// If the fail/on_fail branch's last step is a JumpTo, this holds that label.
    pub fail_jumpto: Option<String>,
    /// If the pass/on_pass branch's last step is a JumpTo, this holds that label.
    pub pass_jumpto: Option<String>,
    /// If the timeout/on_timeout branch's last step is a JumpTo, this holds that label.
    pub timeout_jumpto: Option<String>,
}

// ── Layout computation ────────────────────────────────────────────────────────

/// Compute per-node layout.  Returns `(layouts, total_canvas_height)`.
pub fn compute_layout(steps: &[MacroStep]) -> (Vec<NodeLayout>, f32) {
    let mut out = Vec::with_capacity(steps.len());
    let mut y = 12.0_f32;

    for (i, step) in steps.iter().enumerate() {
        let (is_decision, h) = node_shape(step);
        let timeout_ms = node_timeout(step);
        let branch = node_branch_info(step);
        let (fail_j, pass_j, timeout_j) = node_jump_targets(step);
        let rect = Rect::from_min_size(Pos2::new(SIDE_X, y), Vec2::new(NODE_W, h));
        out.push(NodeLayout {
            step_idx: i,
            rect,
            is_decision,
            timeout_ms,
            branch,
            fail_jumpto: fail_j,
            pass_jumpto: pass_j,
            timeout_jumpto: timeout_j,
        });
        y += h + V_GAP;
    }

    (out, (y + 8.0).max(60.0))
}

fn node_shape(step: &MacroStep) -> (bool, f32) {
    match step {
        MacroStep::IfPixelMatch { .. }
        | MacroStep::IfRegionMatch { .. }
        | MacroStep::IfOcrContains { .. }
        | MacroStep::VerifyRegion { .. }
        | MacroStep::VerifyRegionOcr { .. }
        | MacroStep::VerifyRegionImage { .. } => (true, DECISION_H),
        _ => (false, ACTION_H),
    }
}

fn node_timeout(step: &MacroStep) -> u64 {
    match step {
        MacroStep::WaitMs { ms, .. } => *ms,
        MacroStep::WaitForPixel { timeout_ms, .. } => *timeout_ms,
        MacroStep::VerifyRegion { timeout_ms, .. } => *timeout_ms,
        MacroStep::VerifyRegionOcr { timeout_ms, .. } => *timeout_ms,
        MacroStep::VerifyRegionImage { timeout_ms, .. } => *timeout_ms,
        _ => 0,
    }
}

fn node_branch_info(step: &MacroStep) -> BranchInfo {
    match step {
        MacroStep::IfPixelMatch {
            on_pass, on_fail, ..
        } => BranchInfo {
            pass_count: on_pass.len(),
            fail_count: on_fail.len(),
            timeout_count: 0,
        },
        MacroStep::IfRegionMatch {
            on_pass, on_fail, ..
        } => BranchInfo {
            pass_count: on_pass.len(),
            fail_count: on_fail.len(),
            timeout_count: 0,
        },
        MacroStep::IfOcrContains {
            on_pass, on_fail, ..
        } => BranchInfo {
            pass_count: on_pass.len(),
            fail_count: on_fail.len(),
            timeout_count: 0,
        },
        MacroStep::VerifyRegion { on_timeout, .. } => BranchInfo {
            pass_count: 0,
            fail_count: 0,
            timeout_count: on_timeout.len(),
        },
        MacroStep::VerifyRegionOcr { on_timeout, .. } => BranchInfo {
            pass_count: 0,
            fail_count: 0,
            timeout_count: on_timeout.len(),
        },
        MacroStep::VerifyRegionImage { on_timeout, .. } => BranchInfo {
            pass_count: 0,
            fail_count: 0,
            timeout_count: on_timeout.len(),
        },
        MacroStep::WaitForPixel { on_timeout, .. } => BranchInfo {
            pass_count: 0,
            fail_count: 0,
            timeout_count: on_timeout.len(),
        },
        _ => BranchInfo {
            pass_count: 0,
            fail_count: 0,
            timeout_count: 0,
        },
    }
}

/// Returns (fail_jumpto, pass_jumpto, timeout_jumpto) – the target label if the
/// last step in that branch is a `JumpTo`.
fn node_jump_targets(step: &MacroStep) -> (Option<String>, Option<String>, Option<String>) {
    fn last_jump(branch: &[MacroStep]) -> Option<String> {
        branch.last().and_then(|s| {
            if let MacroStep::JumpTo { label } = s {
                Some(label.clone())
            } else {
                None
            }
        })
    }
    match step {
        MacroStep::IfPixelMatch {
            on_pass, on_fail, ..
        } => (last_jump(on_fail), last_jump(on_pass), None),
        MacroStep::IfRegionMatch {
            on_pass, on_fail, ..
        } => (last_jump(on_fail), last_jump(on_pass), None),
        MacroStep::IfOcrContains {
            on_pass, on_fail, ..
        } => (last_jump(on_fail), last_jump(on_pass), None),
        MacroStep::VerifyRegion { on_timeout, .. } => (None, None, last_jump(on_timeout)),
        MacroStep::VerifyRegionOcr { on_timeout, .. } => (None, None, last_jump(on_timeout)),
        MacroStep::VerifyRegionImage { on_timeout, .. } => (None, None, last_jump(on_timeout)),
        MacroStep::WaitForPixel { on_timeout, .. } => (None, None, last_jump(on_timeout)),
        _ => (None, None, None),
    }
}

// ── Main draw entry point ─────────────────────────────────────────────────────

/// Draw the complete flow graph.
///
/// `origin` – top-left of the canvas in screen coordinates.
/// `active_step` – currently executing step index (highlighted).
/// `step_elapsed_ms` – ms the current step has been running (for timer bar).
/// `time` – wall-clock seconds (animation pulse).
pub fn draw_flow(
    painter: &Painter,
    origin: Pos2,
    layouts: &[NodeLayout],
    steps: &[MacroStep],
    active_step: Option<usize>,
    time: f64,
    step_elapsed_ms: u64,
) {
    if layouts.is_empty() {
        return;
    }

    // ── 1. Happy-path connectors (behind everything) ──────────────────────────
    for i in 0..layouts.len().saturating_sub(1) {
        let from = &layouts[i];
        let to = &layouts[i + 1];
        let p1 = origin + vec2(from.rect.center().x, from.rect.max.y);
        let p2 = origin + vec2(to.rect.center().x, to.rect.min.y);
        let stroke = Stroke::new(2.0, Color32::from_rgb(55, 160, 75));
        painter.line_segment([p1, p2], stroke);
        draw_arrowhead(painter, p2, stroke);
    }

    // ── 2. Top-level JumpTo back-edges (left side, blue) ─────────────────────
    // Collect first so we can assign staggered X lanes — multiple back-edges
    // going to different depths must not overlap each other.
    {
        let mut back_edges: Vec<(&NodeLayout, &NodeLayout)> = Vec::new();
        for layout in layouts.iter() {
            if let MacroStep::JumpTo { label } = &steps[layout.step_idx] {
                if let Some(target) = layouts.iter().find(
                    |l| matches!(&steps[l.step_idx], MacroStep::Label { name } if name == label),
                ) {
                    back_edges.push((layout, target));
                }
            }
        }
        // Sort by source step index ascending: the shallowest back-jump (closest
        // to its target) gets lane 0 (innermost/closest to nodes), the deepest
        // back-jump gets the highest lane (outermost/furthest from nodes).
        back_edges.sort_by_key(|(from, _to)| from.step_idx);
        let n = back_edges.len();
        // inner_x_offset is the base (innermost) lane — always 0 when using
        // the sorted order where lane 0 = shallowest arc = closest to nodes.
        let inner_x_offset = 0.0_f32;
        for (lane, (from, to)) in back_edges.iter().enumerate() {
            // Deepest arc (last in sorted order) gets the largest x_offset = outermost
            let x_offset = (n - 1 - lane) as f32 * 14.0;
            draw_left_back_edge(
                painter,
                origin,
                from,
                to,
                Color32::from_rgba_unmultiplied(120, 175, 255, 170),
                x_offset,
                inner_x_offset,
            );
        }
    }

    // ── 3. Branch redirect arrows (right side, coloured) ─────────────────────
    draw_redirect_arrows(painter, origin, layouts, steps);

    // ── 4. Nodes (drawn on top) ───────────────────────────────────────────────
    for layout in layouts {
        let step = &steps[layout.step_idx];
        let is_active = active_step == Some(layout.step_idx);
        let abs = abs_rect(origin, layout);
        draw_node(painter, abs, layout, step, is_active, step_elapsed_ms, time);
    }
}

// ── Redirect arrows ───────────────────────────────────────────────────────────

/// Draw coloured right-side arrows for every branch that has a JumpTo target.
fn draw_redirect_arrows(
    painter: &Painter,
    origin: Pos2,
    layouts: &[NodeLayout],
    steps: &[MacroStep],
) {
    // Assign a right-side lane to each source node that has at least one redirect.
    // Lanes are staggered inward so arrows don't overlap.
    let mut lane = 0usize;

    for from in layouts {
        let has_any = from.fail_jumpto.is_some()
            || from.pass_jumpto.is_some()
            || from.timeout_jumpto.is_some();
        if !has_any {
            continue;
        }

        let lane_x = origin.x + REDIRECT_X - lane as f32 * 10.0;

        // Fail  → red/orange
        draw_one_redirect(
            painter,
            origin,
            from,
            &from.fail_jumpto,
            layouts,
            steps,
            Color32::from_rgba_unmultiplied(220, 90, 70, 200),
            lane_x,
        );
        // Pass  → green
        draw_one_redirect(
            painter,
            origin,
            from,
            &from.pass_jumpto,
            layouts,
            steps,
            Color32::from_rgba_unmultiplied(60, 195, 80, 200),
            lane_x,
        );
        // Timeout → amber
        draw_one_redirect(
            painter,
            origin,
            from,
            &from.timeout_jumpto,
            layouts,
            steps,
            Color32::from_rgba_unmultiplied(220, 165, 40, 200),
            lane_x,
        );

        lane += 1;
    }
}

fn draw_one_redirect(
    painter: &Painter,
    origin: Pos2,
    from: &NodeLayout,
    jumpto: &Option<String>,
    layouts: &[NodeLayout],
    steps: &[MacroStep],
    col: Color32,
    lane_x: f32,
) {
    let Some(ref label) = *jumpto else { return };

    // Find the target Label node
    let Some(to) = layouts
        .iter()
        .find(|l| matches!(&steps[l.step_idx], MacroStep::Label { name } if name == label))
    else {
        return;
    };

    let stroke = Stroke::new(1.8, col);

    // Source: right center of the FROM node
    let from_pt = origin + vec2(from.rect.max.x, from.rect.center().y);
    // Target: right center of the TO node (we come in from the right)
    let to_pt = origin + vec2(to.rect.max.x, to.rect.center().y);

    let corner_a = Pos2::new(lane_x, from_pt.y);
    let corner_b = Pos2::new(lane_x, to_pt.y);

    painter.line_segment([from_pt, corner_a], stroke);
    painter.line_segment([corner_a, corner_b], stroke);
    painter.line_segment([corner_b, to_pt], stroke);

    // Arrow pointing INTO the target from the right
    let ah = 5.0_f32;
    painter.line_segment([to_pt, to_pt + vec2(ah, ah * 0.6)], stroke);
    painter.line_segment([to_pt, to_pt + vec2(ah, -ah * 0.6)], stroke);

    // Small label tag at the elbow
    let tag_pos = Pos2::new(lane_x + 2.0, (from_pt.y + to_pt.y) * 0.5);
    painter.text(
        tag_pos,
        Align2::LEFT_CENTER,
        format!(":{label}"),
        FontId::proportional(8.0),
        col,
    );
}

// ── Node drawing ─────────────────────────────────────────────────────────────

fn draw_node(
    painter: &Painter,
    rect: Rect,
    layout: &NodeLayout,
    step: &MacroStep,
    is_active: bool,
    elapsed_ms: u64,
    time: f64,
) {
    let (base_fill, base_stroke) = node_palette(step);
    let pulse_t = (time * 4.0).sin() as f32 * 0.5 + 0.5;

    let (fill, stroke_col, stroke_w) = if is_active {
        let warm = lerp_u8(160, 255, pulse_t);
        (
            Color32::from_rgba_unmultiplied(75, 60, 10, 240),
            Color32::from_rgb(255, warm, 30),
            2.5_f32,
        )
    } else {
        (base_fill, base_stroke, 1.5)
    };

    // ── Shape ────────────────────────────────────────────────────────────────
    if layout.is_decision {
        draw_diamond(painter, rect, fill, Stroke::new(stroke_w, stroke_col));
    } else {
        painter.rect_filled(rect, CornerRadius::same(6), fill);
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(stroke_w, stroke_col),
            egui::StrokeKind::Middle,
        );
    }

    // ── Main label ───────────────────────────────────────────────────────────
    let has_timer = is_active && layout.timeout_ms > 0;
    let y_offset = if has_timer { -7.0_f32 } else { 0.0 };

    painter.text(
        rect.center() + vec2(0.0, y_offset),
        Align2::CENTER_CENTER,
        short_label(step),
        FontId::proportional(10.5),
        Color32::WHITE,
    );

    // ── Branch badges (✗N / ⏱N / ✓) with redirect indicator ────────────────
    if layout.is_decision {
        draw_branch_badge(painter, rect, layout, stroke_col);
    }

    // ── Countdown timer bar ───────────────────────────────────────────────────
    if has_timer {
        let remaining_ms = layout.timeout_ms.saturating_sub(elapsed_ms);
        let pct = (remaining_ms as f32 / layout.timeout_ms as f32).clamp(0.0, 1.0);
        let bar_h = 5.0_f32;
        let bar_pad = 4.0_f32;
        let bar_y = rect.max.y - bar_h - bar_pad;
        let bar_w = rect.width() - bar_pad * 2.0;

        // Track
        painter.rect_filled(
            Rect::from_min_size(
                rect.min + vec2(bar_pad, bar_y - rect.min.y),
                vec2(bar_w, bar_h),
            ),
            CornerRadius::same(2),
            Color32::from_rgba_unmultiplied(255, 255, 255, 30),
        );
        // Fill
        painter.rect_filled(
            Rect::from_min_size(
                rect.min + vec2(bar_pad, bar_y - rect.min.y),
                vec2(bar_w * pct, bar_h),
            ),
            CornerRadius::same(2),
            timer_color(pct),
        );
        // Text
        painter.text(
            rect.center_bottom() - vec2(0.0, bar_h + bar_pad - 1.0),
            Align2::CENTER_BOTTOM,
            format!("{:.1}s", remaining_ms as f64 / 1000.0),
            FontId::proportional(8.5),
            Color32::from_rgb(255, 220, 100),
        );
    }
}

fn draw_diamond(painter: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    let c = rect.center();
    let hw = rect.width() * 0.5;
    let hh = rect.height() * 0.5;
    let pts = vec![
        Pos2::new(c.x, c.y - hh), // top
        Pos2::new(c.x + hw, c.y), // right
        Pos2::new(c.x, c.y + hh), // bottom
        Pos2::new(c.x - hw, c.y), // left
    ];
    painter.add(Shape::convex_polygon(pts, fill, stroke));
}

fn draw_branch_badge(painter: &Painter, rect: Rect, layout: &NodeLayout, _base: Color32) {
    let x = rect.max.x + 5.0;
    let cy = rect.center().y;

    // Fail badge
    if layout.branch.fail_count > 0 || layout.fail_jumpto.is_some() {
        let label = if let Some(ref lbl) = layout.fail_jumpto {
            format!("✗→:{lbl}")
        } else {
            format!("✗{}", layout.branch.fail_count)
        };
        painter.text(
            Pos2::new(x, cy - 8.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(8.5),
            Color32::from_rgb(220, 90, 70),
        );
    }

    // Timeout badge
    if layout.branch.timeout_count > 0 || layout.timeout_jumpto.is_some() {
        let label = if let Some(ref lbl) = layout.timeout_jumpto {
            format!("⏱→:{lbl}")
        } else {
            format!("⏱{}", layout.branch.timeout_count)
        };
        painter.text(
            Pos2::new(x, cy + 8.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(8.5),
            Color32::from_rgb(220, 165, 40),
        );
    }

    // Pass badge (happy-flow downward arrow)
    if layout.branch.pass_count > 0 || layout.pass_jumpto.is_some() {
        let label = if let Some(ref lbl) = layout.pass_jumpto {
            format!("✓→:{lbl}")
        } else {
            "✓".to_string()
        };
        painter.text(
            rect.center_bottom() + vec2(0.0, 3.0),
            Align2::CENTER_TOP,
            label,
            FontId::proportional(8.5),
            Color32::from_rgb(55, 200, 80),
        );
    }
}

// ── Connector helpers ─────────────────────────────────────────────────────────

fn draw_arrowhead(painter: &Painter, tip: Pos2, stroke: Stroke) {
    let s = 5.5_f32;
    painter.line_segment([tip, tip + vec2(-s * 0.6, -s)], stroke);
    painter.line_segment([tip, tip + vec2(s * 0.6, -s)], stroke);
}

/// Left-side rectangular back-edge (top-level JumpTo, or used for generic back-jumps).
///
/// `inner_left_x` is the X of the lane closest to the nodes (lane 0).
/// `left_x` is this arc's own vertical X (≤ inner_left_x for outer lanes).
/// The stub exits the node horizontally only as far as `inner_left_x`, then
/// steps further left to `left_x` — this prevents outer stubs from drawing a
/// horizontal line that crosses inner arcs' vertical segments.
fn draw_left_back_edge(
    painter: &Painter,
    origin: Pos2,
    from: &NodeLayout,
    to: &NodeLayout,
    col: Color32,
    x_offset: f32,       // this arc's extra left offset from the base lane
    inner_x_offset: f32, // the innermost lane offset (= 0 for lane 0)
) {
    let stroke = Stroke::new(1.5, col);
    let base_left = origin.x + from.rect.min.x - 14.0 - inner_x_offset; // innermost lane X
    let left_x = origin.x + from.rect.min.x - 14.0 - x_offset; // this arc's X

    // Exit from the left-centre of the source node (JumpTo)
    let p_from = origin + vec2(from.rect.min.x, from.rect.center().y);
    // Arrive at the left-centre of the target node (Label), offset upward slightly
    let target_y = to.rect.min.y + to.rect.height() * 0.35;
    let p_to = origin + vec2(to.rect.min.x, target_y);

    // Shared stub end-point (innermost lane X, at both source and target Y)
    let bus_from = Pos2::new(base_left, p_from.y);
    let bus_to = Pos2::new(base_left, p_to.y);

    // This arc's vertical column
    let c_from = Pos2::new(left_x, p_from.y);
    let c_to = Pos2::new(left_x, p_to.y);

    // ① Horizontal stub from node → innermost bus
    painter.line_segment([p_from, bus_from], stroke);
    // ② Horizontal extension from bus → this arc's column (only for outer lanes)
    if (left_x - base_left).abs() > 1.0 {
        painter.line_segment([bus_from, c_from], stroke);
    }
    // ③ Vertical backbone
    painter.line_segment([c_from, c_to], stroke);
    // ④ Horizontal return from this arc's column → innermost bus
    if (left_x - base_left).abs() > 1.0 {
        painter.line_segment([c_to, bus_to], stroke);
    }
    // ⑤ Horizontal stub from innermost bus → node (arrives at target)
    painter.line_segment([bus_to, p_to], stroke);

    // Arrowhead pointing right (into the target node)
    let ah = 5.0_f32;
    painter.line_segment([p_to, p_to + vec2(ah * 0.8, -ah * 0.5)], stroke);
    painter.line_segment([p_to, p_to + vec2(ah * 0.8, ah * 0.5)], stroke);

    // Small lane label: show which label this jumps to
    let Pos2 { x, y } = Pos2::new(left_x - 1.0, (c_from.y + c_to.y) * 0.5);
    painter.text(
        Pos2::new(x, y),
        egui::Align2::RIGHT_CENTER,
        "↻",
        egui::FontId::proportional(9.0),
        col,
    );
}

#[allow(dead_code)]
fn draw_dashed_line(painter: &Painter, a: Pos2, b: Pos2, stroke: Stroke, dash: f32, gap: f32) {
    let diff = b - a;
    let len = diff.length();
    if len < 1.0 {
        return;
    }
    let dir = diff / len;
    let step = dash + gap;
    let mut t = 0.0_f32;
    while t < len {
        let t2 = (t + dash).min(len);
        painter.line_segment([a + dir * t, a + dir * t2], stroke);
        t += step;
    }
}

// ── Public helpers for the panel ──────────────────────────────────────────────

/// Step-number badge drawn in the top-left corner of a node rect.
pub fn draw_step_badge(painter: &Painter, rect: Rect, number: usize, is_active: bool) {
    let col = if is_active {
        Color32::from_rgb(255, 200, 50)
    } else {
        Color32::from_rgb(155, 155, 175)
    };
    painter.text(
        rect.left_top() + vec2(3.0, 2.0),
        Align2::LEFT_TOP,
        format!("{number}"),
        FontId::proportional(8.5),
        col,
    );
}

/// Absolute screen-space rect for a node (origin = canvas top-left).
pub fn abs_rect(origin: Pos2, layout: &NodeLayout) -> Rect {
    Rect::from_min_max(
        origin + layout.rect.min.to_vec2(),
        origin + layout.rect.max.to_vec2(),
    )
}

// ── Colour palettes ───────────────────────────────────────────────────────────

fn node_palette(step: &MacroStep) -> (Color32, Color32) {
    match step {
        MacroStep::IfPixelMatch { .. }
        | MacroStep::IfRegionMatch { .. }
        | MacroStep::IfOcrContains { .. } => (
            Color32::from_rgba_unmultiplied(140, 80, 10, 235),
            Color32::from_rgb(255, 165, 50),
        ),
        MacroStep::VerifyRegion { .. }
        | MacroStep::VerifyRegionOcr { .. }
        | MacroStep::VerifyRegionImage { .. } => (
            Color32::from_rgba_unmultiplied(10, 90, 155, 235),
            Color32::from_rgb(60, 165, 255),
        ),
        MacroStep::WaitMs { .. } | MacroStep::WaitForPixel { .. } => (
            Color32::from_rgba_unmultiplied(70, 40, 135, 235),
            Color32::from_rgb(155, 110, 255),
        ),
        MacroStep::Comment { .. } => (
            Color32::from_rgba_unmultiplied(45, 45, 50, 220),
            Color32::from_rgb(130, 130, 140),
        ),
        MacroStep::Group { .. } => (
            Color32::from_rgba_unmultiplied(15, 75, 55, 235),
            Color32::from_rgb(50, 175, 135),
        ),
        MacroStep::CallSub { .. } => (
            Color32::from_rgba_unmultiplied(30, 80, 60, 235),
            Color32::from_rgb(60, 195, 150),
        ),
        MacroStep::Label { .. } | MacroStep::JumpTo { .. } => (
            Color32::from_rgba_unmultiplied(50, 50, 75, 220),
            Color32::from_rgb(140, 140, 210),
        ),
        MacroStep::Repeat { .. } => (
            // Warm magenta / loop colour
            Color32::from_rgba_unmultiplied(110, 30, 110, 235),
            Color32::from_rgb(220, 100, 220),
        ),
        _ => (
            Color32::from_rgba_unmultiplied(20, 70, 145, 235),
            Color32::from_rgb(80, 145, 245),
        ),
    }
}

fn timer_color(pct: f32) -> Color32 {
    if pct > 0.5 {
        Color32::from_rgb(60, 200, 80)
    } else if pct > 0.2 {
        Color32::from_rgb(220, 185, 40)
    } else {
        Color32::from_rgb(220, 60, 60)
    }
}

// ── Short label text ──────────────────────────────────────────────────────────

pub fn short_label(step: &MacroStep) -> String {
    fn trunc(s: &str, n: usize) -> &str {
        let end = s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len());
        &s[..end]
    }
    match step {
        MacroStep::Click { x, y } => format!("Click ({x},{y})"),
        MacroStep::DoubleClick { x, y } => format!("Dbl-click ({x},{y})"),
        MacroStep::RightClick { x, y } => format!("R-click ({x},{y})"),
        MacroStep::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => format!("Drag ({from_x},{from_y})→({to_x},{to_y})"),
        MacroStep::TypeText { text } => format!("Type \"{}\"", trunc(text.trim(), 14)),
        MacroStep::KeyPress { keysym } => format!("Key 0x{keysym:X}"),
        MacroStep::KeyCombo { key, .. } => format!("Combo 0x{key:X}"),
        MacroStep::WaitMs { ms } => format!("Wait {ms} ms"),
        MacroStep::WaitForPixel { x, y, .. } => format!("Wait pixel ({x},{y})"),
        MacroStep::VerifyRegion { label, .. } => {
            if label.is_empty() {
                "Verify color".into()
            } else {
                format!("✓ {}", trunc(label, 18))
            }
        }
        MacroStep::VerifyRegionOcr { label, .. } => {
            if label.is_empty() {
                "Verify OCR".into()
            } else {
                format!("[T] {}", trunc(label, 16))
            }
        }
        MacroStep::VerifyRegionImage { label, .. } => {
            if label.is_empty() {
                "Verify image".into()
            } else {
                format!("[img] {}", trunc(label, 14))
            }
        }
        MacroStep::Screenshot { .. } => "Screenshot".into(),
        MacroStep::Comment { text } => format!("# {}", trunc(text, 16)),
        MacroStep::Group { name, steps } => format!("◆ {} ({})", trunc(name, 14), steps.len()),
        MacroStep::IfPixelMatch { x, y, .. } => format!("? Pixel ({x},{y})"),
        MacroStep::IfRegionMatch { x, y, w, h, .. } => format!("? Region ({x},{y} {w}×{h})"),
        MacroStep::IfOcrContains { expected_text, .. } => {
            format!("? OCR \"{}\"", trunc(expected_text, 12))
        }
        MacroStep::CallSub { name } => format!("Call «{}»", trunc(name, 16)),
        MacroStep::Label { name } => format!(":{name}"),
        MacroStep::JumpTo { label } => format!("↻ :{label}"),
        MacroStep::Repeat { count, steps } => format!("↺ ×{count}  ({} steps)", steps.len()),
    }
}

// ── Utilities ─────────────────────────────────────────────────────────────────

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)) as u8
}
