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

#[test]
fn a_label_added_in_the_flow_of_a_group_goes_into_that_group() {
    let mut r = rig(vec![group("b", vec![wait(2)])]);
    press(&mut r, "⬡ Flow");
    let node = places(&r, "◆ b (1)", |_| true)[0];
    r.click(node, 0.0);
    r.click(node, 0.0);
    settle(&mut r);
    press_in_panel(&mut r, "⚓ Label");
    let label = MacroStep::Label { name: "label_1".into() };
    assert_eq!(steps(&mut r), [group("b", vec![wait(2), label])]);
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
        assert_eq!(steps(&mut r), [step.clone()]);

        let outer = group("outer", vec![step.clone()]);
        let mut r = rig(vec![outer.clone()]);
        press_on_row(&mut r, true, "◆ outer", "▶");
        press_on_row(&mut r, false, &fmt_step(&step), "✎");
        press(&mut r, "Apply");
        assert_eq!(steps(&mut r), [outer], "inside a group");
    }
}
