//! The macro editor and recorder, driven with the mouse and the keyboard.

use super::*;
use crate::gui::app::input_tests::{Rig, key, picture};
use egui::{Event, Modifiers, Pos2};
use std::cell::RefCell;
use std::path::PathBuf;

// ── Pressing buttons ─────────────────────────────────────────────────────────

/// Left of this are the remote screen and the windows over it, right of it
/// the list of steps.
const PANEL: f32 = 655.0;

thread_local! {
    static CHOSEN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Stands in for the file dialog.
pub(super) fn ask_for_file(_save_as: Option<&str>) -> Option<PathBuf> {
    CHOSEN.take()
}

/// Press Save or Load and choose `path` in the file dialog.
fn choose(r: &mut Rig, button: &str, path: &std::path::Path) {
    CHOSEN.set(Some(path.into()));
    press(r, button);
}

fn rig(steps: Vec<MacroStep>) -> Rig {
    let mut r = Rig::new(true);
    r.app.set_macros_enabled(true);
    r.state(|s| {
        s.mac.steps = steps;
        s.mac.flow_view = false;
    });
    settle(&mut r);
    r
}

fn settle(r: &mut Rig) {
    // Long enough for the next click not to be the second of a double one.
    r.time += 1.0;
    for _ in 0..3 {
        r.frame(vec![]);
    }
}

fn shown(r: &Rig, text: &str) -> bool {
    r.texts.iter().any(|(shown, _)| shown.contains(text))
}

fn places(r: &Rig, text: &str, wanted: impl Fn(Pos2) -> bool) -> Vec<Pos2> {
    let found = r.texts.iter().filter(|(shown, at)| shown == text && wanted(*at));
    found.map(|(_, at)| *at).collect()
}

fn press_where(r: &mut Rig, text: &str, wanted: impl Fn(Pos2) -> bool) {
    let Some(at) = places(r, text, wanted).pop() else {
        panic!("{text} is not shown: {:?}", r.texts);
    };
    r.click(at, 0.0);
    settle(r);
}

fn press(r: &mut Rig, text: &str) {
    press_where(r, text, |_| true);
}

fn press_in_panel(r: &mut Rig, text: &str) {
    press_where(r, text, |at| at.x > PANEL);
}

fn press_in_window(r: &mut Rig, text: &str) {
    press_where(r, text, |at| at.x < PANEL);
}

/// Press `button` in the row of the panel (or of a window) that shows `row`.
fn press_on_row(r: &mut Rig, in_panel: bool, row: &str, button: &str) {
    let of_row = r
        .texts
        .iter()
        .find(|(shown, at)| shown.ends_with(row) && (at.x > PANEL) == in_panel)
        .map(|(_, at)| *at);
    let Some(row_at) = of_row else {
        panic!("{row} is not shown: {:?}", r.texts);
    };
    press_where(r, button, |at| {
        (at.y - row_at.y).abs() < 9.0 && (at.x > PANEL) == in_panel
    });
}

fn select(r: &mut Rig, row: &str, modifiers: Modifiers) {
    r.mods = modifiers;
    let at = r.texts.iter().find(|(shown, at)| shown.ends_with(row) && at.x > PANEL);
    let at = at.unwrap_or_else(|| panic!("{row} is not shown: {:?}", r.texts)).1;
    r.click(at, 0.0);
    r.mods = Modifiers::NONE;
    r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    settle(r);
}

/// Type at the end of the text field next to `label`.
fn fill(r: &mut Rig, label: &str, text: &str) {
    let at = *places(r, label, |_| true).last().unwrap_or_else(|| panic!("no {label}"));
    r.click(at + vec2(70.0, 0.0), 0.0);
    r.frame(vec![key(Key::End, true, Modifiers::NONE), Event::Text(text.into())]);
    settle(r);
}

fn steps(r: &mut Rig) -> Vec<MacroStep> {
    r.state(|s| s.mac.steps.clone())
}

fn wait(ms: u64) -> MacroStep {
    MacroStep::WaitMs { ms }
}

fn group(name: &str, steps: Vec<MacroStep>) -> MacroStep {
    MacroStep::Group { name: name.into(), steps }
}

/// One of every type of step with steps of its own.
fn compound_steps() -> Vec<MacroStep> {
    let area = r#""x":1,"y":2,"w":3,"h":4,"label":"l","timeout_ms":5,"tolerance":6"#;
    let rgb = r#""r":7,"g":8,"b":9,"expected_r":7,"expected_g":8,"expected_b":9"#;
    let own = |list: &str| format!(r#""{list}":[{{"type":"wait_ms","ms":11}}]"#);
    let both = format!("{},{}", own("on_pass"), own("on_fail"));
    let kinds = [
        ("group", format!(r#""name":"n",{}"#, own("steps"))),
        ("repeat", format!(r#""count":2,{}"#, own("steps"))),
        ("if_pixel_match", both.clone()),
        ("if_region_match", both.clone()),
        ("if_ocr_contains", format!(r#""expected_text":"t",{both}"#)),
        ("wait_for_pixel", own("on_timeout")),
        ("verify_region", own("on_timeout")),
        ("verify_region_ocr", format!(r#""expected_text":"t",{}"#, own("on_timeout"))),
        ("verify_region_image", format!(r#""match_pct":0.5,{}"#, own("on_timeout"))),
    ];
    kinds
        .iter()
        .map(|(kind, own)| {
            serde_json::from_str(&format!(r#"{{"type":"{kind}",{area},{rgb},{own}}}"#)).unwrap()
        })
        .collect()
}

// ── Steps inside other steps ─────────────────────────────────────────────────

#[test]
fn a_step_added_to_a_group_is_the_one_filled_in() {
    let mut r = rig(vec![group("g", vec![])]);
    press_on_row(&mut r, true, "◆ g", "▶");
    press_in_window(&mut r, "➕ Add step");
    fill(&mut r, "X:", "5");
    fill(&mut r, "Y:", "6");
    press(&mut r, "Add");
    assert_eq!(steps(&mut r), [group("g", vec![MacroStep::Click { x: 5, y: 6 }])]);
}

#[test]
fn a_step_in_a_group_can_be_edited() {
    let mut r = rig(vec![group("g", vec![wait(7), wait(5)])]);
    press_on_row(&mut r, true, "◆ g", "▶");
    press_on_row(&mut r, false, "Wait 5 ms", "✎");
    assert!(shown(&r, "Edit Step"));
    fill(&mut r, "Delay (ms):", "0");
    press(&mut r, "Apply");
    assert_eq!(steps(&mut r), [group("g", vec![wait(7), wait(50)])]);
}

#[test]
fn a_step_added_in_the_flow_of_a_group_goes_into_that_group() {
    let two = || vec![group("a", vec![wait(1)]), group("b", vec![wait(2), wait(3)])];
    let mut r = rig(two());
    // The steps of the other group are open too.
    press_on_row(&mut r, true, "◆ a", "▶");
    press(&mut r, "⬡ Flow");
    let node = places(&r, "◆ b (2)", |_| true)[0];
    r.click(node, 0.0);
    r.click(node, 0.0);
    settle(&mut r);
    press_in_panel(&mut r, "Wait 2 ms");
    press_in_panel(&mut r, "➕");
    fill(&mut r, "X:", "5");
    fill(&mut r, "Y:", "6");
    press(&mut r, "Add");
    let click = MacroStep::Click { x: 5, y: 6 };
    let expected = [group("a", vec![wait(1)]), group("b", vec![wait(2), click, wait(3)])];
    assert_eq!(steps(&mut r), expected);
}

/// Playback only finds labels in the main steps.
#[test]
fn the_flow_of_a_group_offers_no_label_that_nothing_could_jump_to() {
    let mut r = rig(vec![group("b", vec![wait(2)])]);
    press(&mut r, "⬡ Flow");
    let buttons = |r: &Rig| places(r, "⚓ Label", |_| true).len();
    assert_eq!(buttons(&r), 1);
    let node = places(&r, "◆ b (1)", |_| true)[0];
    r.click(node, 0.0);
    r.click(node, 0.0);
    settle(&mut r);
    assert_eq!(buttons(&r), 0);
}

#[test]
fn editing_a_step_keeps_the_steps_inside_it() {
    for step in compound_steps() {
        let mut r = rig(vec![step.clone()]);
        let row = match &step {
            MacroStep::Group { name, .. } => format!("◆ {name}"),
            other => fmt_step(other),
        };
        press_on_row(&mut r, true, &row, "✎");
        press(&mut r, "Apply");
        assert_eq!(steps(&mut r), std::slice::from_ref(&step));

        let outer = group("outer", vec![step.clone()]);
        let mut r = rig(vec![outer.clone()]);
        press_on_row(&mut r, true, "◆ outer", "▶");
        press_on_row(&mut r, false, &fmt_step(&step), "✎");
        press(&mut r, "Apply");
        assert_eq!(steps(&mut r), [outer], "inside a group");
    }
}

// ── Windows open while the steps change ──────────────────────────────────────

#[test]
fn the_window_with_the_steps_of_a_step_closes_when_it_is_deleted() {
    let mut r = rig(vec![MacroStep::Repeat { count: 2, steps: vec![] }, wait(1)]);
    press_on_row(&mut r, true, "↺ ×2 (0 steps)", "↺");
    assert!(shown(&r, "loop body"));
    press_on_row(&mut r, true, "Wait 1 ms", "×");
    press_on_row(&mut r, true, "↺ ×2 (0 steps)", "×");
    assert!(!shown(&r, "loop body"));
}

#[test]
fn the_edit_dialog_closes_when_a_step_is_deleted() {
    let mut r = rig(vec![wait(1), wait(2), wait(3)]);
    select(&mut r, "Wait 3 ms", Modifiers::NONE);
    press_on_row(&mut r, true, "Wait 2 ms", "✎");
    press_on_row(&mut r, true, "Wait 1 ms", "×");
    assert!(!shown(&r, "Apply"), "it would change step 3 now");
    assert_eq!(steps(&mut r), [wait(2), wait(3)]);
    // The selection stays on the step it was on.
    assert_eq!(r.state(|s| s.mac.selected_step), Some(1));
}

#[test]
fn a_selection_that_reached_past_the_end_is_forgotten() {
    let mut r = rig(vec![wait(1), wait(2), wait(3), wait(4)]);
    select(&mut r, "Wait 4 ms", Modifiers::NONE);
    select(&mut r, "Wait 2 ms", Modifiers::SHIFT);
    press_on_row(&mut r, true, "Wait 1 ms", "×");
    select(&mut r, "Wait 3 ms", Modifiers::SHIFT);
    press(&mut r, "⊞ Extract to subroutine");
    press(&mut r, "Create");
    let call = MacroStep::CallSub { name: "Sub1".into() };
    assert_eq!(steps(&mut r), [call, wait(4)]);
}

#[test]
fn a_step_put_before_a_group_does_not_leave_its_window_on_another_step() {
    let mut r = rig(vec![wait(1), group("a", vec![]), group("b", vec![])]);
    select(&mut r, "Wait 1 ms", Modifiers::NONE);
    press_on_row(&mut r, true, "◆ b", "▶");
    press_in_panel(&mut r, "➕ Add step");
    fill(&mut r, "X:", "5");
    fill(&mut r, "Y:", "6");
    press(&mut r, "Add");
    assert!(!shown(&r, "child steps"));
    assert_eq!(steps(&mut r)[1], MacroStep::Click { x: 5, y: 6 });
    assert_eq!(r.state(|s| s.mac.selected_step), Some(1));
}

#[test]
fn moving_a_step_closes_the_window_and_keeps_the_step_selected() {
    let mut r = rig(vec![group("a", vec![]), group("b", vec![])]);
    select(&mut r, "◆ b", Modifiers::NONE);
    press_on_row(&mut r, true, "◆ b", "▶");
    press_in_panel(&mut r, "↑");
    assert!(!shown(&r, "child steps"));
    assert_eq!(steps(&mut r), [group("b", vec![]), group("a", vec![])]);
    assert_eq!(r.state(|s| s.mac.selected_step), Some(0));
}

#[test]
fn deleting_a_subroutine_closes_the_window_of_another() {
    let mut r = rig(vec![]);
    let sub = |name: &str| Sub { name: name.into(), steps: vec![] };
    r.state(|s| s.mac.subs = vec![sub("first"), sub("second")]);
    settle(&mut r);
    press_on_row(&mut r, true, "second", "▶");
    assert!(shown(&r, "Sub «second»"));
    press_on_row(&mut r, true, "first", "✕");
    assert!(!shown(&r, "Sub «"), "{:?}", r.texts);
}

#[test]
fn deleting_in_a_group_closes_the_dialog_for_a_step_in_it() {
    let mut r = rig(vec![group("g", vec![wait(1), wait(2), wait(3)])]);
    press_on_row(&mut r, true, "◆ g", "▶");
    press_in_window(&mut r, " 3.   Wait 3 ms");
    press_on_row(&mut r, false, "Wait 3 ms", "✎");
    press_on_row(&mut r, false, "Wait 1 ms", "×");
    assert!(!shown(&r, "Apply"));
    assert_eq!(steps(&mut r), [group("g", vec![wait(2), wait(3)])]);
    assert_eq!(r.state(|s| s.mac.branch_sel), Some(1), "still on the same step");
}

#[test]
fn a_step_added_in_the_flow_does_not_change_which_step_is_selected() {
    let mut r = rig(vec![
        group("g", vec![wait(1), wait(2), wait(3)]),
        MacroStep::Label { name: "top".into() },
    ]);
    let jump = || MacroStep::JumpTo { label: "top".into() };
    press_on_row(&mut r, true, "◆ g", "▶");
    press_in_window(&mut r, " 2.   Wait 2 ms");
    r.state(|s| {
        s.mac.flow_sub_view = Some(FlowSubView::Group(0));
        s.mac.insert_in_flow(1, jump());
        s.mac.insert_in_flow(3, jump());
    });
    settle(&mut r);
    press_in_window(&mut r, "↑");
    let moved = group("g", vec![wait(1), wait(2), jump(), jump(), wait(3)]);
    assert_eq!(steps(&mut r)[0], moved);
}

#[test]
fn a_change_in_another_list_leaves_the_selected_step_alone() {
    let mut r = rig(vec![group("a", vec![wait(1), wait(2)]), group("b", vec![])]);
    press_on_row(&mut r, true, "◆ a", "▶");
    press_in_window(&mut r, " 2.   Wait 2 ms");
    r.state(|s| {
        s.mac.flow_sub_view = Some(FlowSubView::Group(1));
        s.mac.insert_in_flow(0, wait(3));
        assert_eq!(s.mac.branch_sel, Some(1));
    });
}

#[test]
fn a_dialog_for_a_step_in_a_group_does_not_follow_to_another_group() {
    let mut r = rig(vec![group("a", vec![]), group("b", vec![])]);
    press_on_row(&mut r, true, "◆ a", "▶");
    press_in_window(&mut r, "➕ Add step");
    press_on_row(&mut r, true, "◆ b", "▶");
    assert!(!shown(&r, "Add Step"));
}

#[test]
fn changing_a_group_into_another_step_closes_its_window() {
    let mut r = rig(vec![group("a", vec![])]);
    press_on_row(&mut r, true, "◆ a", "▶");
    press_on_row(&mut r, true, "◆ a", "✎");
    press(&mut r, "Group");
    press(&mut r, "Type text");
    press(&mut r, "Apply");
    assert!(matches!(steps(&mut r)[0], MacroStep::TypeText { .. }));
    assert!(!shown(&r, "child steps"));
}

#[test]
fn a_step_in_a_branch_that_the_flow_panel_takes_away_is_no_longer_edited() {
    let label = MacroStep::Label { name: "top".into() };
    let mut check = compound_steps().remove(2);
    let jump = MacroStep::JumpTo { label: "top".into() };
    BranchCtx::IfPass(0).set_steps(std::slice::from_mut(&mut check), &mut [], vec![wait(1), jump]);
    let mut r = rig(vec![label, check]);
    press(&mut r, "⬡ Flow");
    press_in_panel(&mut r, "? Pixel (1,2)");
    let pass = places(&r, "✎ Edit", |_| true)[0];
    r.click(pass, 0.0);
    settle(&mut r);
    press_in_window(&mut r, " 2.   → :top");
    press_on_row(&mut r, false, "→ :top", "✎");
    // Pass goes to the next step now, not to the label.
    press_in_panel(&mut r, "top");
    press_in_panel(&mut r, "— next step —");
    assert!(!shown(&r, "Apply"));
    assert_eq!(r.state(|s| s.mac.branch_sel), None);
    assert_eq!(BranchCtx::IfPass(1).get_steps(&steps(&mut r), &[]), [wait(1)]);
}

#[test]
fn loading_a_macro_closes_the_windows_of_the_last_one() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("short.json");
    std::fs::write(&file, r#"{"name": "short", "steps": []}"#).unwrap();
    let mut r = rig(vec![wait(1), group("g", vec![])]);
    choose(&mut r, "💾 Save", &folder.path().join("long.json"));
    select(&mut r, "Wait 1 ms", Modifiers::NONE);
    press_on_row(&mut r, true, "◆ g", "▶");
    choose(&mut r, "📂 Load", &file);
    assert_eq!(steps(&mut r), []);
    assert!(!shown(&r, "child steps"));
    assert_eq!(r.state(|s| s.mac.selected_step), None);
}

// ── Recording ────────────────────────────────────────────────────────────────

fn click_twice(r: &mut Rig, x: f32, y: f32) {
    let at = r.at(x, y);
    r.click(at, 0.0);
    // Longer than the shortest pause that is recorded.
    std::thread::sleep(std::time::Duration::from_millis(60));
    r.click(at, 0.0);
    settle(r);
}

#[test]
fn a_drag_is_recorded_as_one_step() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    let (from, to) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![button(from, true)]);
    r.frame(vec![Event::PointerMoved(to)]);
    r.frame(vec![button(to, false)]);
    settle(&mut r);
    let steps = steps(&mut r);
    assert!(
        matches!(
            steps[..],
            [MacroStep::Drag { from_x: 200, from_y: 150, to_x: 400, to_y: 300 }]
        ),
        "{steps:?}"
    );
}

#[test]
fn no_drag_starts_while_a_macro_plays() {
    let mut r = rig(vec![]);
    r.state(|s| s.mac.play_ending = true);
    let (from, to) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let all = r.frame(vec![Event::PointerMoved(to)]);
    assert!(!all.iter().any(|c| c.ends_with(" 1")), "{all:?}");
}

#[test]
fn a_double_click_is_recorded_as_one_step() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    click_twice(&mut r, 0.25, 0.25);
    std::thread::sleep(std::time::Duration::from_millis(60));
    click_twice(&mut r, 0.5, 0.5);
    let steps = steps(&mut r);
    assert!(
        matches!(
            steps[..],
            [
                MacroStep::DoubleClick { x: 200, y: 150 },
                MacroStep::WaitMs { .. },
                MacroStep::DoubleClick { x: 400, y: 300 }
            ]
        ),
        "{steps:?}"
    );
}

#[test]
fn a_dialog_for_a_recorded_click_closes_when_it_becomes_a_double_click() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    let at = r.at(0.1, 0.1);
    r.click(at, 0.0);
    let click = steps(&mut r)[0].clone();
    let state = r.state(|s| s.mac.steps.len());
    assert_eq!(state, 1);
    r.state(|s| {
        s.mac.step_draft = step_to_draft(&click);
        s.mac.edit_target = Some(0);
        s.mac.step_editor_open = true;
    });
    r.click(at, 0.0);
    settle(&mut r);
    assert!(!shown(&r, "Apply"));
}

#[test]
fn text_typed_while_the_last_text_is_edited_is_a_step_of_its_own() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    r.frame(vec![Event::Text("one".into())]);
    settle(&mut r);
    press_on_row(&mut r, true, "Type \"one\"", "✎");
    r.frame(vec![Event::Text("two".into())]);
    press(&mut r, "Apply");
    let typed = |text: &str| MacroStep::TypeText { text: text.into() };
    let mut steps = steps(&mut r);
    steps.retain(|step| !matches!(step, MacroStep::WaitMs { .. }));
    assert_eq!(steps, [typed("one"), typed("two")]);
}

#[test]
fn two_quick_clicks_on_different_places_stay_two_clicks() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    let (first, second) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    r.click(first, 0.0);
    r.click(second, 0.0);
    let clicks = [MacroStep::Click { x: 200, y: 150 }, MacroStep::Click { x: 400, y: 300 }];
    assert_eq!(steps(&mut r), clicks);
}

#[test]
fn keys_are_recorded_with_the_shift_that_was_sent() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    let shift = Modifiers::SHIFT;
    r.mods = shift;
    r.frame(vec![key(Key::Tab, true, shift), key(Key::Tab, false, shift)]);
    r.frame(vec![key(Key::ArrowLeft, true, shift), key(Key::ArrowLeft, false, shift)]);
    r.frame(vec![Event::Text("A+".into())]);
    r.mods = Modifiers::NONE;
    r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    r.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
    let combo = |key| MacroStep::KeyCombo { modifiers: vec![keysym::SHIFT_L], key };
    let expected = [
        combo(0xff09),
        combo(0xff51),
        MacroStep::TypeText { text: "A+".into() },
        MacroStep::KeyPress { keysym: 0xff0d },
    ];
    assert_eq!(steps(&mut r), expected);
}

#[test]
fn copy_cut_and_paste_are_recorded_as_the_keys_that_were_sent() {
    let mut r = rig(vec![]);
    press(&mut r, "● Record");
    r.frame(vec![Event::Copy]);
    r.frame(vec![Event::Cut]);
    let sent = r.frame(vec![Event::Paste("text on this computer".into())]);
    assert_eq!(sent, ["+0xffe3", "+0x76", "-0x76", "-0xffe3"]);
    let ctrl = |key: char| MacroStep::KeyCombo {
        modifiers: vec![keysym::CTRL_L],
        key: key as u32,
    };
    assert_eq!(steps(&mut r), [ctrl('c'), ctrl('x'), ctrl('v')]);
}

#[test]
fn recording_at_another_screen_size_moves_the_steps_there_are() {
    let mut r = rig(vec![MacroStep::Click { x: 1000, y: 600 }]);
    r.state(|s| {
        (s.mac.record_w, s.mac.record_h) = (1600, 1200);
        let steps = vec![MacroStep::Click { x: 1600 / 4, y: 1200 / 4 }];
        s.mac.subs = vec![Sub { name: "s".into(), steps }];
    });
    press(&mut r, "● Record");
    assert_eq!(steps(&mut r), [MacroStep::Click { x: 500, y: 300 }]);
    r.state(|s| {
        assert_eq!((s.mac.record_w, s.mac.record_h), (800, 600));
        assert_eq!(s.mac.subs[0].steps, [MacroStep::Click { x: 200, y: 150 }]);
    });

    // The remote screen changes size while recording.
    r.a.1.send(picture(400, 300)).unwrap();
    settle(&mut r);
    let at = r.at(0.5, 0.5);
    r.click(at, 0.0);
    let steps = steps(&mut r);
    assert_eq!(steps[0], MacroStep::Click { x: 250, y: 150 });
    assert_eq!(steps.last(), Some(&MacroStep::Click { x: 200, y: 150 }));
}

/// A remote screen that is red in the area `draw_area` draws, else blue.
fn screen_with_red_area(width: u16, height: u16) -> crate::bridge::BridgeEvent {
    let inside = |at: u16, side: u16| (0.24..0.51).contains(&(at as f32 / side as f32));
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let red = inside(x, width) && inside(y, height);
            data.extend(if red { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
        }
    }
    crate::bridge::BridgeEvent::Frame { data, width, height }
}

/// Draw an area to check from a quarter to half of the screen.
fn draw_area(r: &mut Rig) {
    r.state(|s| s.mac.mode = Mode::DrawVerify);
    let (from, to) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    // A press only becomes a drag, starting there, after some pixels.
    let before = from - vec2(10.0, 10.0);
    r.frame(vec![Event::PointerMoved(before)]);
    r.frame(vec![button(before, true)]);
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![Event::PointerMoved(to)]);
    r.frame(vec![button(to, false)]);
    settle(r);
}

#[test]
fn an_area_to_check_stays_in_place_when_the_remote_screen_is_resized() {
    // What the macro was recorded at before, whether the area is drawn before
    // the change, and whether a key is recorded between that and Add.
    for (recorded_at, drawn_first, record) in [
        ((800, 600), true, true),
        ((800, 600), true, false),
        ((800, 600), false, true),
        ((800, 600), false, false),
        ((0, 0), true, true),
        ((0, 0), true, false),
        ((1600, 1200), true, false),
    ] {
        let case = format!("{recorded_at:?} drawn first: {drawn_first}, key: {record}");
        let mut r = rig(vec![]);
        r.a.1.send(screen_with_red_area(800, 600)).unwrap();
        settle(&mut r);
        r.state(|s| (s.mac.record_w, s.mac.record_h) = recorded_at);
        if drawn_first {
            draw_area(&mut r);
        }
        r.a.1.send(screen_with_red_area(400, 300)).unwrap();
        settle(&mut r);
        if !drawn_first {
            draw_area(&mut r);
        }
        if record {
            r.app.with_focused(|a| {
                a.s.mac.recording = true;
                a.record_key(Modifiers::NONE, 97);
                a.s.mac.recording = false;
            });
        }
        press(&mut r, "Add");
        let steps = steps(&mut r);
        let Some(MacroStep::VerifyRegion { x, y, w, h, expected_r, expected_b, .. }) = steps.last()
        else {
            panic!("{case}: {steps:?}");
        };
        assert_eq!((*expected_r, *expected_b), (255, 0), "{case}: the colour of another place");
        let across = r.state(|s| s.mac.record_w) as f32;
        let down = r.state(|s| s.mac.record_h) as f32;
        let part = [*x as f32 / across, *y as f32 / down, *w as f32 / across, *h as f32 / down];
        assert!(part.iter().all(|part| (part - 0.25).abs() < 0.01), "{case}: {part:?}");
    }
}

// ── Extract to subroutine ────────────────────────────────────────────────────

fn extract(r: &mut Rig, first: &str, last: &str) {
    select(r, first, Modifiers::NONE);
    select(r, last, Modifiers::SHIFT);
    press(r, "⊞ Extract to subroutine");
}

#[test]
fn a_new_subroutine_gets_a_name_of_its_own() {
    let mut r = rig(vec![wait(1), wait(2), wait(3)]);
    r.state(|s| s.mac.subs = vec![Sub { name: "Sub2".into(), steps: vec![] }]);
    extract(&mut r, "Wait 1 ms", "Wait 2 ms");
    press(&mut r, "Create");
    let names = r.state(|s| s.mac.subs.iter().map(|s| s.name.clone()).collect::<Vec<_>>());
    assert_eq!(names, ["Sub2", "Sub3"]);
    assert_eq!(steps(&mut r), [MacroStep::CallSub { name: "Sub3".into() }, wait(3)]);
}

#[test]
fn a_new_subroutine_cannot_take_the_name_of_another() {
    let mut r = rig(vec![wait(1), wait(2)]);
    extract(&mut r, "Wait 1 ms", "Wait 2 ms");
    r.state(|s| {
        s.mac.subs = vec![Sub { name: "login".into(), steps: vec![] }];
        s.mac.pending_sub_name = " login ".into();
    });
    settle(&mut r);
    press(&mut r, "Create");
    fill(&mut r, "Name:", "");
    r.frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
    settle(&mut r);
    assert_eq!(steps(&mut r), [wait(1), wait(2)]);
    assert!(shown(&r, "already a subroutine called login"));
}

#[test]
fn a_label_that_is_jumped_to_stays_in_the_main_steps() {
    let label = MacroStep::Label { name: "again".into() };
    let jump = MacroStep::JumpTo { label: "again".into() };
    let retry = MacroStep::IfPixelMatch {
        x: 1,
        y: 1,
        r: 1,
        g: 1,
        b: 1,
        tolerance: 1,
        on_pass: vec![],
        on_fail: vec![jump],
    };
    let all = vec![label, wait(1), retry];
    let mut r = rig(all.clone());
    extract(&mut r, ":again", "Wait 1 ms");
    press(&mut r, "Create");
    assert_eq!(steps(&mut r), all);
    assert!(shown(&r, "label again"), "{:?}", r.texts);
}

// ── The dialogs for a step ───────────────────────────────────────────────────

#[test]
fn a_text_check_needs_a_text() {
    let mut r = rig(vec![]);
    r.state(|s| {
        s.mac.pending_region = Some((1, 2, 30, 40));
        s.mac.pending_verify_mode = VerifyMode::Ocr;
        s.mac.pending_ocr_text = " \n".into();
    });
    settle(&mut r);
    press(&mut r, "Add");
    assert_eq!(steps(&mut r), []);
    r.state(|s| s.mac.pending_ocr_text = "Ready".into());
    settle(&mut r);
    press(&mut r, "Add");
    assert!(matches!(&steps(&mut r)[..],
        [MacroStep::VerifyRegionOcr { expected_text, .. }] if expected_text == "Ready"));
}

#[test]
fn a_text_check_from_the_step_dialog_needs_a_text_too() {
    for type_idx in [10, 16] {
        let mut r = rig(vec![]);
        press(&mut r, "➕ Add step");
        r.state(|s| {
            let d = &mut s.mac.step_draft;
            *d = StepDraft::for_type(type_idx);
            for field in [&mut d.x, &mut d.y, &mut d.w, &mut d.h] {
                *field = "9".into();
            }
            d.expected_text = "  ".into();
        });
        settle(&mut r);
        press(&mut r, "Add");
        assert_eq!(steps(&mut r), []);
        r.state(|s| s.mac.step_draft.expected_text = "Ready".into());
        settle(&mut r);
        press(&mut r, "Add");
        assert_eq!(steps(&mut r).len(), 1);
    }
}

#[test]
fn choosing_a_type_of_step_fills_in_its_usual_values() {
    let mut r = rig(vec![]);
    press(&mut r, "➕ Add step");
    fill(&mut r, "X:", "5");
    fill(&mut r, "Y:", "6");
    press(&mut r, "Click");
    press(&mut r, "Wait for pixel");
    press(&mut r, "Add");
    let steps = steps(&mut r);
    let expected = (5, 6, 10, 5000);
    assert!(
        matches!(steps[..], [MacroStep::WaitForPixel { x, y, tolerance, timeout_ms, .. }]
            if (x, y, tolerance, timeout_ms) == expected),
        "{steps:?}"
    );
}

#[test]
fn an_image_check_has_usual_values_as_well() {
    let mut draft = StepDraft::for_type(20);
    for field in [&mut draft.x, &mut draft.y, &mut draft.w, &mut draft.h] {
        *field = "9".into();
    }
    let step = draft_to_step(&draft);
    assert!(
        matches!(step, Some(MacroStep::VerifyRegionImage { tolerance: 10, timeout_ms: 3000, .. })),
        "{step:?}"
    );
}

#[test]
fn an_image_check_keeps_the_picture_of_its_area() {
    let mut r = rig(vec![]);
    r.state(|s| {
        s.mac.pending_region = Some((1, 2, 30, 40));
        s.mac.pending_verify_mode = VerifyMode::Image;
    });
    settle(&mut r);
    press(&mut r, "Add");
    let steps = steps(&mut r);
    let [MacroStep::VerifyRegionImage { reference_png, .. }] = &steps[..] else {
        panic!("{steps:?}");
    };
    let png = base64::engine::general_purpose::STANDARD.decode(reference_png).unwrap();
    let picture = image::load_from_memory(&png).unwrap();
    assert_eq!((picture.width(), picture.height()), (30, 40));
}

// ── Save and load ────────────────────────────────────────────────────────────

#[test]
fn saving_typed_text_says_that_it_can_be_read_in_the_file() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("m.json");
    let mut r = rig(vec![wait(1)]);
    choose(&mut r, "💾 Save", &file);
    let status = r.state(|s| s.status.clone());
    assert!(status.starts_with("Saved") && !status.contains("password"), "{status}");

    let typed = MacroStep::TypeText { text: "secret".into() };
    r.state(|s| s.mac.steps = vec![group("sign in", vec![typed])]);
    choose(&mut r, "💾 Save", &file);
    let status = r.state(|s| s.status.clone());
    assert!(status.starts_with("Saved") && status.contains("password"), "{status}");
}

#[test]
fn loading_asks_before_it_replaces_steps_that_were_not_saved() {
    let folder = tempfile::tempdir().unwrap();
    let other = folder.path().join("other.json");
    std::fs::write(&other, r#"{"name": "other", "steps": [{"type": "wait_ms", "ms": 9}]}"#).unwrap();
    let mut r = rig(vec![wait(1)]);
    choose(&mut r, "📂 Load", &other);
    assert_eq!(steps(&mut r), [wait(1)]);
    press(&mut r, "Cancel");
    assert_eq!(steps(&mut r), [wait(1)]);
    choose(&mut r, "📂 Load", &other);
    press(&mut r, "Load another");
    assert_eq!(steps(&mut r), [wait(9)]);

    // What was just loaded or saved can be loaded again.
    r.state(|s| s.mac.steps.push(wait(2)));
    choose(&mut r, "💾 Save", &folder.path().join("mine.json"));
    choose(&mut r, "📂 Load", &other);
    assert_eq!(steps(&mut r), [wait(9)]);
    choose(&mut r, "📂 Load", &folder.path().join("mine.json"));
    assert_eq!(steps(&mut r), [wait(9), wait(2)]);
}

/// A second name of the old file still has the old macro: the file was
/// replaced, not emptied and written again.
#[test]
fn saving_never_leaves_half_a_macro() {
    let folder = tempfile::tempdir().unwrap();
    let (file, second) = (folder.path().join("m.json"), folder.path().join("second"));
    let path = file.to_str().unwrap();
    Macro::new("old").save(path).unwrap();
    std::fs::hard_link(&file, &second).unwrap();
    Macro::new("new").save(path).unwrap();
    assert_eq!(Macro::load(path).unwrap().name, "new");
    assert_eq!(Macro::load(second.to_str().unwrap()).unwrap().name, "old");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
}
