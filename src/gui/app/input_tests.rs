//! Mouse, keyboard and form input, from made-up egui events to what the
//! bridge is told to send.

use super::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Shape};
use crate::test_passwords::{self, saved};
use std::sync::mpsc::{Receiver, Sender, channel, sync_channel};

// ── The app on an egui context, with the bridge's far ends in hand ───────────
pub(super) type Ends = (Receiver<VncCommand>, Sender<BridgeEvent>);
fn session(host: &str, connected: bool) -> (VncSession, Ends) {
    let (cmd_tx, cmd_rx) = sync_channel(128);
    let (ev_tx, event_rx) = channel();
    let mut s = VncSession::placeholder();
    s.host = host.into();
    s.port_str = "5900".into();
    s.bridge = Some(Bridge {
        cmd_tx,
        event_rx,
        queue: Default::default(),
    });
    if connected {
        s.conn = ConnState::Connected;
        s.confirmed_target = Some((host.into(), 5900));
        (s.vnc_w, s.vnc_h) = (800, 600);
        ev_tx.send(picture(800, 600)).unwrap();
    }
    (s, (cmd_rx, ev_tx))
}
pub(super) fn picture(width: u16, height: u16) -> BridgeEvent {
    BridgeEvent::Frame {
        data: vec![255; width as usize * height as usize * 4],
        width,
        height,
    }
}
pub(super) struct Rig {
    ctx: egui::Context,
    pub(super) app: OptiVncApp,
    pub(super) a: Ends,
    pub(super) time: f64,
    img: Rect,
    pub(super) texts: Vec<(String, Pos2)>,
    pub(super) mods: Modifiers,
}
fn walk(shape: &Shape, rig: &mut (Rect, Vec<(String, Pos2)>)) {
    match shape {
        Shape::Vec(all) => all.iter().for_each(|s| walk(s, rig)),
        Shape::Text(t) => rig
            .1
            .push((t.galley.text().into(), t.pos + t.galley.size() / 2.0)),
        Shape::Rect(r) if r.stroke.color == Color32::from_gray(110) && r.stroke.width == 1.5 => {
            rig.0 = r.rect
        }
        _ => {}
    }
}
impl Rig {
    pub(super) fn new(connected: bool) -> Self {
        test_passwords::install();
        let (s, a) = session("a.example", connected);
        let app = OptiVncApp::assemble(s, HostList::default(), TlsPolicy::default(), false, false);
        let mut rig = Rig {
            ctx: egui::Context::default(),
            app,
            a,
            time: 1.0,
            img: Rect::NOTHING,
            texts: vec![],
            mods: Modifiers::NONE,
        };
        for _ in 0..3 {
            rig.frame(vec![]);
        }
        rig
    }
    pub(super) fn frame(&mut self, mut events: Vec<Event>) -> Vec<String> {
        if self.mods.any() {
            events.insert(0, Event::ModifiersChanged(self.mods));
        }
        self.time += 0.016;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(true);
        let app = &mut self.app;
        let mut out = self.ctx.clone().run_ui(input, |ui| app.ui(ui));
        let mut found = (self.img, vec![]);
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
        (self.img, self.texts) = found;
        out.textures_delta.clear();
        sent(&self.a.0)
    }
    pub(super) fn at(&self, fx: f32, fy: f32) -> Pos2 {
        self.img.min + self.img.size() * vec2(fx, fy)
    }
    pub(super) fn click(&mut self, pos: Pos2, hold: f64) -> Vec<String> {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut all = self.frame(vec![Event::PointerMoved(pos)]);
        all.extend(self.frame(vec![button(true)]));
        self.time += hold;
        all.extend(self.frame(vec![]));
        all.extend(self.frame(vec![button(false)]));
        all.extend(self.frame(vec![]));
        all
    }
    pub(super) fn state<R>(&mut self, f: impl FnOnce(&mut VncSession) -> R) -> R {
        self.app.with_focused(|a| f(&mut a.s)).unwrap()
    }
}
fn sent(rx: &Receiver<VncCommand>) -> Vec<String> {
    rx.try_iter()
        .map(|c| match c {
            VncCommand::Pointer { x, y, buttons } => format!("mouse {x},{y} {buttons}"),
            VncCommand::Key { keysym, down } => {
                format!("{}{keysym:#x}", if down { "+" } else { "-" })
            }
            VncCommand::Connect {
                host,
                port,
                password,
                ..
            } => format!("connect {host}:{port} {password:?}"),
            other => format!("{other:?}"),
        })
        .collect()
}
pub(super) fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}
/// Keys pressed and never released.
fn stuck(all: &[String]) -> Vec<String> {
    let mut down: Vec<String> = vec![];
    for c in all {
        if let Some(k) = c.strip_prefix('+') {
            down.push(k.into())
        }
        if let Some(k) = c.strip_prefix('-') {
            down.retain(|d| d != k)
        }
    }
    down
}

#[test]
fn moving_the_mouse_moves_the_remote_pointer() {
    let mut r = Rig::new(true);
    let p = r.at(0.5, 0.5);
    let mut all = r.frame(vec![Event::PointerMoved(p)]);
    all.extend(r.frame(vec![]));
    assert_eq!(all, ["mouse 400,300 0"]);
}
#[test]
fn a_click_lands_right_after_the_remote_screen_was_resized() {
    let mut r = Rig::new(true);
    r.a.1.send(picture(400, 300)).unwrap();
    r.frame(vec![]);
    r.frame(vec![]);
    let p = r.at(0.75, 0.75);
    let all = r.click(p, 0.0);
    assert!(all.contains(&"mouse 300,225 1".to_string()), "{all:?}");
}
#[test]
fn ctrl_let_go_before_the_letter_leaves_nothing_pressed() {
    let mut r = Rig::new(true);
    let mut all = r.frame(vec![key(Key::A, true, Modifiers::CTRL)]);
    all.extend(r.frame(vec![
        Event::ModifiersChanged(Modifiers::NONE),
        key(Key::A, false, Modifiers::NONE),
    ]));
    all.extend(r.frame(vec![]));
    assert!(all.contains(&"+0x61".into()));
    assert_eq!(stuck(&all), Vec::<String>::new(), "{all:?}");
}
#[test]
fn tab_does_not_take_the_keyboard_away_from_the_remote() {
    let mut r = Rig::new(true);
    let mut all = r.frame(vec![key(Key::Tab, true, Modifiers::NONE)]);
    all.extend(r.frame(vec![key(Key::Tab, false, Modifiers::NONE)]));
    all.extend(r.frame(vec![Event::Text("x".into())]));
    assert_eq!(all, ["+0xff09", "-0xff09", "+0x78", "-0x78"]);
}
#[test]
fn the_password_is_saved_for_the_server_it_was_used_on() {
    let mut r = Rig::new(false);
    r.state(|s| {
        s.host = "one.example".into();
        s.password = "secret-one".into();
    });
    keyring::Entry::new("optivnc", "two.example:5900")
        .unwrap()
        .set_password("secret-two")
        .unwrap();
    r.app.with_focused(|a| a.do_connect());
    // While it connects the form stays editable: the user types another host.
    r.state(|s| {
        s.host = "two.example".into();
        s.fill_password("secret-two".into());
        s.current_vnc_path = Some("two.vnc".into());
    });
    let attempt = r.state(|s| s.attempt_seq);
    r.a.1
        .send(BridgeEvent::Connected {
            width: 8,
            height: 6,
            name: "one".into(),
            encrypted: false,
            attempt,
        })
        .unwrap();
    r.frame(vec![]);
    assert_eq!(saved("two.example:5900").as_deref(), Some("secret-two"));
    assert_eq!(saved("one.example:5900").as_deref(), Some("secret-one"));
    assert_eq!(
        r.state(|s| (s.host.clone(), s.current_vnc_path.clone())),
        ("one.example".into(), None)
    );
}
/// Click a text field that shows `text`.
fn click_text(r: &mut Rig, text: &str) {
    let found = r
        .texts
        .iter()
        .find(|(shown, _)| shown == text)
        .map(|(_, pos)| *pos);
    let pos = found.unwrap_or_else(|| panic!("{text} is not shown: {:?}", r.texts));
    r.click(pos, 0.0);
}
#[test]
fn a_filled_in_password_does_not_go_to_a_host_typed_over_its_own() {
    let mut r = Rig::new(false);
    let store = |host: &str, password| {
        keyring::Entry::new("optivnc", &format!("{host}:5900"))
            .unwrap()
            .set_password(password)
            .unwrap()
    };
    store("xa.example", "password of xa");
    r.state(|s| s.fill_password("password of a".into()));
    r.frame(vec![]);
    click_text(&mut r, "a.example");
    let home = Modifiers::NONE;
    r.frame(vec![key(Key::Home, true, home), Event::Text("x".into())]);
    assert_eq!(
        r.state(|s| (s.host.clone(), s.password.clone())),
        ("xa.example".into(), "".into())
    );
    // Leaving the field finds the password of the new host.
    r.frame(vec![]);
    click_text(&mut r, "5900");
    assert_eq!(r.state(|s| s.password.clone()), "password of xa");
    // A typed password stays while the host is corrected.
    r.state(|s| (s.password, s.password_typed) = ("typed".into(), true));
    r.frame(vec![]);
    click_text(&mut r, "xa.example");
    r.frame(vec![key(Key::Home, true, home), Event::Text("y".into())]);
    r.frame(vec![key(Key::Enter, true, home)]);
    r.frame(vec![]);
    assert_eq!(
        r.state(|s| s.connect_target.clone()),
        Some(("yxa.example".into(), 5900))
    );
    assert_eq!(r.state(|s| s.connect_password.clone()), "typed");
}
#[test]
fn a_space_in_the_port_does_not_connect_to_another_server() {
    let mut r = Rig::new(false);
    r.state(|s| s.port_str = "5901 ".into());
    r.app.with_focused(|a| a.do_connect());
    assert_eq!(sent(&r.a.0), ["connect a.example:5901 None"]);
    r.state(|s| {
        s.conn = ConnState::Disconnected;
        s.port_str = "59011x".into()
    });
    r.app.with_focused(|a| a.do_connect());
    assert_eq!(sent(&r.a.0), Vec::<String>::new());
}
#[test]
fn shift_tab_does_not_take_the_keyboard_away_either() {
    let mut r = Rig::new(true);
    r.mods = Modifiers::SHIFT;
    r.frame(vec![key(Key::Tab, true, Modifiers::SHIFT)]);
    r.frame(vec![key(Key::Tab, false, Modifiers::SHIFT)]);
    r.mods = Modifiers::NONE;
    r.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(r.frame(vec![Event::Text("x".into())]), ["+0x78", "-0x78"]);
}
/// Ctrl++ on a US keyboard: without Shift, the key let go is "=".
#[test]
fn a_key_that_changes_when_shift_is_let_go_does_not_stay_pressed() {
    let mut r = Rig::new(true);
    let both = Modifiers::CTRL | Modifiers::SHIFT;
    let mut all = r.frame(vec![key(Key::Plus, true, both)]);
    all.extend(r.frame(vec![key(Key::Equals, false, Modifiers::CTRL)]));
    assert!(all.contains(&"+0x2b".into()), "{all:?}");
    assert_eq!(stuck(&all), Vec::<String>::new(), "{all:?}");
}
#[test]
fn shift_let_go_before_an_arrow_key_leaves_nothing_pressed() {
    let mut r = Rig::new(true);
    let mut all = r.frame(vec![key(Key::ArrowDown, true, Modifiers::SHIFT)]);
    assert_eq!(stuck(&all).len(), 2, "held as long as the key is");
    all.extend(r.frame(vec![key(Key::ArrowDown, false, Modifiers::NONE)]));
    assert_eq!(stuck(&all), Vec::<String>::new(), "{all:?}");
}
#[cfg(not(target_os = "macos"))]
#[test]
fn alt_goes_with_the_character_the_key_gives() {
    let mut r = Rig::new(true);
    let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
    let all = r.frame(vec![
        key(Key::Num2, true, alt_shift),
        Event::Text("@".into()),
    ]);
    assert_eq!(
        all,
        ["+0xffe1", "+0xffe9", "+0x40", "-0x40", "-0xffe9", "-0xffe1"]
    );
}
#[test]
fn letters_outside_latin_1_have_the_right_keysym() {
    let mut r = Rig::new(true);
    assert_eq!(
        r.frame(vec![Event::Text("ł".into())]),
        ["+0x1000142", "-0x1000142"]
    );
}
#[test]
fn alt_f_is_typed_once() {
    let mut r = Rig::new(true);
    r.mods = Modifiers::ALT;
    // What egui-winit makes of Alt+F on Linux and Windows.
    let mut all = r.frame(vec![
        key(Key::F, true, Modifiers::ALT),
        Event::Text("f".into()),
    ]);
    all.extend(r.frame(vec![key(Key::F, false, Modifiers::ALT)]));
    assert_eq!(all, ["+0xffe9", "+0x66", "-0x66", "-0xffe9"]);
}
#[test]
fn ctrl_and_alt_with_space_or_punctuation_reach_the_remote() {
    let mut r = Rig::new(true);
    r.mods = Modifiers::CTRL;
    let mut all = r.frame(vec![key(Key::Space, true, Modifiers::CTRL)]);
    all.extend(r.frame(vec![key(Key::Space, false, Modifiers::CTRL)]));
    r.mods = Modifiers::ALT;
    all.extend(r.frame(vec![
        key(Key::Period, true, Modifiers::ALT),
        Event::Text(".".into()),
    ]));
    all.extend(r.frame(vec![key(Key::Period, false, Modifiers::ALT)]));
    assert_eq!(
        all,
        [
            "+0xffe3", "+0x20", "-0x20", "-0xffe3", "+0xffe9", "+0x2e", "-0x2e", "-0xffe9"
        ]
    );
}
#[test]
fn cmd_a_does_not_type_an_a() {
    let mut r = Rig::new(true);
    let cmd = Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::NONE
    };
    let mut all = r.frame(vec![key(Key::A, true, cmd)]);
    all.extend(r.frame(vec![key(Key::A, false, cmd)]));
    assert_eq!(all, ["+0xffe3", "+0x61", "-0x61", "-0xffe3"]);
}
#[test]
fn a_held_key_is_released_when_the_window_loses_the_focus() {
    let mut r = Rig::new(true);
    let mut all = r.frame(vec![key(Key::ArrowDown, true, Modifiers::NONE)]);
    // egui-winit forgets its held keys here: no release event follows.
    all.extend(r.frame(vec![Event::WindowFocused(false)]));
    all.extend(r.frame(vec![]));
    assert_eq!(stuck(&all), Vec::<String>::new(), "{all:?}");
}
#[test]
fn a_held_key_is_released_when_another_tab_is_shown() {
    let mut r = Rig::new(true);
    let mut all = r.frame(vec![key(Key::ArrowDown, true, Modifiers::NONE)]);
    let (other, _ends) = session("b.example", true);
    r.app.sessions.open("b", "b", other);
    all.extend(r.frame(vec![]));
    all.extend(r.frame(vec![key(Key::ArrowDown, false, Modifiers::NONE)]));
    all.extend(r.frame(vec![]));
    assert_eq!(stuck(&all), Vec::<String>::new(), "{all:?}");
}
#[test]
fn text_goes_to_the_session_in_the_focused_window() {
    let mut r = Rig::new(true);
    let (other, ends) = session("b.example", true);
    let b = r.app.sessions.open("b", "b", other);
    // "⧉" on tab b, then back to work in the main window, which shows a.
    r.app.sessions.detach(b);
    r.app.sessions.focus(b);
    r.ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(|ctx, mut window| {
        let mut input = egui::RawInput {
            viewport_id: window.ids.this,
            ..Default::default()
        };
        input.viewports.entry(window.ids.this).or_default().parent = Some(window.ids.parent);
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0)));
        ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui))
            .textures_delta
            .clear();
    });
    r.frame(vec![]);
    let p = r.at(0.5, 0.5);
    r.click(p, 0.0);
    assert_eq!(r.app.connected_endpoint(), Some(("a.example", 5900)));
    r.app.type_text("secret");
    assert_eq!(sent(&ends.0), Vec::<String>::new());
}
#[test]
fn a_slow_click_is_a_click() {
    let mut r = Rig::new(true);
    let p = r.at(0.5, 0.5);
    let all = r.click(p, 1.0);
    assert!(all.contains(&"mouse 400,300 1".to_string()), "{all:?}");
}
/// Hold the left button at (0.25, 0.25) of the screen and move by 0.25.
fn start_drag(r: &mut Rig) -> Vec<String> {
    let (from, to) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    let mut all = r.frame(vec![Event::PointerMoved(from)]);
    all.extend(r.frame(vec![left(from, true)]));
    all.extend(r.frame(vec![Event::PointerMoved(to)]));
    all
}
fn left(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn a_drag_holds_the_left_button_where_it_was_pressed_until_it_is_let_go() {
    let mut r = Rig::new(true);
    let mut all = start_drag(&mut r);
    // Past the edge of the screen it goes on along that edge.
    let outside = r.at(1.0, 0.5) + vec2(5.0, 0.0);
    all.extend(r.frame(vec![Event::PointerMoved(outside)]));
    all.extend(r.frame(vec![left(outside, false)]));
    all.extend(r.frame(vec![]));
    assert_eq!(
        all,
        [
            "mouse 200,150 0",
            "mouse 200,150 1",
            "mouse 400,300 1",
            "mouse 799,300 1",
            "mouse 799,300 0"
        ]
    );
}
#[test]
fn a_held_button_that_moves_later_still_drags() {
    let mut r = Rig::new(true);
    let (from, to) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![left(from, true)]);
    r.time += 1.0;
    assert_eq!(r.frame(vec![]), Vec::<String>::new());
    let mut all = r.frame(vec![Event::PointerMoved(to)]);
    all.extend(r.frame(vec![left(to, false)]));
    all.extend(r.frame(vec![]));
    assert_eq!(all, ["mouse 200,150 1", "mouse 400,300 1", "mouse 400,300 0"]);
}
#[test]
fn read_only_lets_go_of_a_drag_and_starts_none() {
    let mut r = Rig::new(true);
    start_drag(&mut r);
    r.state(|s| s.set_read_only(true));
    let mut all = r.frame(vec![]);
    let to = r.at(0.7, 0.7);
    all.extend(r.frame(vec![Event::PointerMoved(to)]));
    all.extend(r.frame(vec![left(to, false)]));
    assert_eq!(all, ["mouse 400,300 0"]);
    assert_eq!(start_drag(&mut r), Vec::<String>::new());
}
#[test]
fn escape_and_other_buttons_do_not_let_go_of_a_drag() {
    let mut r = Rig::new(true);
    start_drag(&mut r);
    let at = r.at(0.5, 0.5);
    let right = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let mut all = r.frame(vec![key(Key::Escape, true, Modifiers::NONE)]);
    all.extend(r.frame(vec![key(Key::Escape, false, Modifiers::NONE)]));
    all.extend(r.frame(vec![right(true)]));
    all.extend(r.frame(vec![right(false)]));
    all.extend(r.frame(vec![]));
    assert_eq!(all, ["+0xff1b", "-0xff1b"]);
    let mut all = r.frame(vec![left(at, false)]);
    all.extend(r.frame(vec![]));
    assert_eq!(all, ["mouse 400,300 0"]);
}
#[test]
fn a_drag_can_start_at_the_edge_and_be_over_in_one_frame() {
    let mut r = Rig::new(true);
    let from = r.at(1.0, 0.5) - vec2(3.0, 0.0);
    let outside = from + vec2(12.0, 0.0);
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![left(from, true)]);
    let all = r.frame(vec![Event::PointerMoved(outside)]);
    assert!(all[0].ends_with(",300 1"), "{all:?}");
    assert_eq!(r.frame(vec![left(outside, false)]), ["mouse 799,300 0"]);

    let (from, to) = (r.at(0.25, 0.25), r.at(0.5, 0.5));
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![left(from, true)]);
    let mut all = r.frame(vec![Event::PointerMoved(to), left(to, false)]);
    all.extend(r.frame(vec![]));
    assert_eq!(all, ["mouse 200,150 1", "mouse 400,300 0"]);
}
#[test]
fn a_drag_that_starts_next_to_the_screen_is_not_sent() {
    let mut r = Rig::new(true);
    let p = r.at(0.25, 0.25);
    r.click(p, 0.0);
    let beside = r.at(0.5, 0.0) - vec2(0.0, 14.0);
    let to = r.at(0.5, 0.5);
    let mut all = r.frame(vec![Event::PointerMoved(beside)]);
    all.extend(r.frame(vec![left(beside, true)]));
    all.extend(r.frame(vec![Event::PointerMoved(to)]));
    all.extend(r.frame(vec![left(to, false)]));
    assert!(!all.iter().any(|c| c.ends_with(" 1")), "{all:?}");
}
fn wheel(unit: egui::MouseWheelUnit, y: f32) -> Event {
    Event::MouseWheel {
        unit,
        delta: vec2(0.0, y),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn the_wheel_scrolls_the_remote() {
    use egui::MouseWheelUnit::{Line, Point};
    let mut r = Rig::new(true);
    let p = r.at(0.5, 0.5);
    r.frame(vec![Event::PointerMoved(p)]);
    r.frame(vec![]);
    let (up, down, off) = ("mouse 400,300 8", "mouse 400,300 16", "mouse 400,300 0");
    assert_eq!(r.frame(vec![wheel(Line, 1.0)]), [up, off]);
    assert_eq!(r.frame(vec![wheel(Line, -2.0)]), [down, off, down, off]);
    // The small steps of a touchpad add up.
    assert_eq!(r.frame(vec![wheel(Point, -25.0)]), Vec::<String>::new());
    assert_eq!(r.frame(vec![wheel(Point, -25.0)]), [down, off]);
    r.state(|s| s.set_read_only(true));
    assert_eq!(r.frame(vec![wheel(Line, 1.0)]), Vec::<String>::new());
}
#[test]
fn the_wheel_keeps_a_drag_held_and_stays_here_next_to_the_screen() {
    let mut r = Rig::new(true);
    start_drag(&mut r);
    let turn = wheel(egui::MouseWheelUnit::Line, -1.0);
    assert_eq!(
        r.frame(vec![turn.clone()]),
        ["mouse 400,300 17", "mouse 400,300 1"]
    );
    let beside = r.at(0.5, 0.0) - vec2(0.0, 14.0);
    r.frame(vec![left(r.at(0.5, 0.5), false)]);
    r.frame(vec![Event::PointerMoved(beside)]);
    assert_eq!(r.frame(vec![turn]), Vec::<String>::new());
}
#[test]
fn a_drag_goes_on_when_the_mouse_leaves_the_window() {
    let mut r = Rig::new(true);
    start_drag(&mut r);
    let outside = r.at(0.5, 0.5) - vec2(0.0, 900.0);
    let mut all = r.frame(vec![Event::PointerGone]);
    all.extend(r.frame(vec![Event::PointerMoved(outside)]));
    all.extend(r.frame(vec![left(outside, false)]));
    all.extend(r.frame(vec![]));
    assert_eq!(all, ["mouse 400,0 1", "mouse 400,0 0"]);
}
#[test]
fn another_host_does_not_keep_the_vnc_file_of_the_last_one() {
    let mut r = Rig::new(true);
    r.state(|s| {
        s.current_vnc_path = Some("a.vnc".into());
        s.selected_connection = Some("A".into());
    });
    r.app.set_host_port("b.example", 5900);
    assert_eq!(r.state(|s| s.current_vnc_path.clone()), None);
}
#[test]
fn why_the_connection_was_lost_stays_on_the_screen() {
    let mut r = Rig::new(true);
    r.a.1
        .send(BridgeEvent::Error("Connection lost: timed out".into()))
        .unwrap();
    r.a.1.send(BridgeEvent::Disconnected).unwrap();
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(
        r.texts.iter().any(|(t, _)| t.contains("timed out")),
        "{:?}",
        r.texts
    );
}
#[test]
fn the_save_question_goes_when_the_connection_ends() {
    let mut r = Rig::new(true);
    r.state(|s| s.pending_save_connection = Some(SaveConnectionPrompt::New));
    r.a.1.send(BridgeEvent::Disconnected).unwrap();
    r.frame(vec![]);
    // The next host is typed into the form; the question must not take it.
    r.state(|s| s.host = "b.example".into());
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(
        !r.texts
            .iter()
            .any(|(t, _)| t.contains("isn't in your saved")),
        "{:?}",
        r.texts
    );
}
#[test]
fn moving_the_mouse_does_not_wait_for_a_stalled_connection() {
    let mut r = Rig::new(true);
    r.state(|s| {
        let tx = &s.bridge.as_ref().unwrap().cmd_tx;
        while tx.try_send(VncCommand::Disconnect).is_ok() {}
    });
    let p = r.at(0.5, 0.5);
    // Without room for it the move is dropped, not waited for.
    assert!(
        !r.frame(vec![Event::PointerMoved(p)])
            .iter()
            .any(|c| c.starts_with("mouse"))
    );
    // It is sent once there is room.
    assert_eq!(r.frame(vec![]), ["mouse 400,300 0"]);
}
#[test]
fn trusting_a_certificate_connects_to_the_server_it_belongs_to() {
    let mut r = Rig::new(false);
    r.state(|s| {
        s.host = "cert.example".into();
        s.password = "for cert".into();
    });
    r.app.with_focused(|a| a.do_connect());
    let changed = BridgeEvent::CertificateChanged {
        host: "cert.example".into(),
        port: 5900,
        stored: "aa".into(),
        presented: "bb".into(),
    };
    r.a.1.send(changed).unwrap();
    // The form is edited while the question is open.
    r.state(|s| {
        s.host = "other.example".into();
        s.fill_password("for other".into());
    });
    for _ in 0..3 {
        r.frame(vec![]);
    }
    let button = r
        .texts
        .iter()
        .find(|(text, _)| text == "Trust new certificate")
        .unwrap()
        .1;
    assert_eq!(
        r.click(button, 0.0),
        ["connect cert.example:5900 Some(\"for cert\")"]
    );
}
#[test]
fn an_empty_picture_is_not_shown() {
    let mut r = Rig::new(true);
    r.a.1.send(picture(0, 0)).unwrap();
    r.frame(vec![]);
    assert_eq!(r.state(|s| (s.vnc_w, s.vnc_h)), (800, 600));
}
#[test]
fn the_status_shows_the_size_the_remote_screen_has_now() {
    let mut r = Rig::new(true);
    r.state(|s| s.status = s.connected_status());
    r.a.1.send(picture(400, 300)).unwrap();
    r.frame(vec![]);
    assert!(r.state(|s| s.status.clone()).contains("(400×300)"));
    // Another message is left alone.
    r.state(|s| s.status = "Saved".into());
    r.a.1.send(picture(800, 600)).unwrap();
    r.frame(vec![]);
    assert_eq!(r.state(|s| s.status.clone()), "Saved");
}
/// What `clipboard_keys` makes of it, and what eframe does with a picture on
/// the clipboard.
#[test]
fn a_paste_without_text_reaches_the_remote() {
    let picture = std::sync::Arc::new(egui::ColorImage::filled([1, 1], Color32::RED));
    for paste in [Event::Paste(String::new()), Event::PasteImage(picture)] {
        let mut r = Rig::new(true);
        assert_eq!(
            r.frame(vec![paste]),
            ["+0xffe3", "+0x76", "-0x76", "-0xffe3"]
        );
    }
}
/// The bridge is busy, for example typing a long text.
#[test]
fn releasing_held_keys_does_not_wait_for_a_busy_session() {
    let mut r = Rig::new(true);
    r.frame(vec![key(Key::ArrowDown, true, Modifiers::SHIFT)]);
    let fill = |s: &mut VncSession| {
        let tx = &s.bridge.as_ref().unwrap().cmd_tx;
        while tx.try_send(VncCommand::FullRefresh).is_ok() {}
    };
    r.state(fill);
    let (done, watch) = channel();
    std::thread::spawn(move || {
        if watch.recv_timeout(Duration::from_secs(20)).is_err() {
            eprintln!("the window is frozen");
            std::process::exit(1);
        }
    });
    let releases = |all: Vec<String>| -> Vec<String> {
        all.into_iter().filter(|c| c.starts_with('-')).collect()
    };
    let both = ["-0xff54", "-0xffe1"];
    // The focus goes elsewhere; the keys are released once there is room.
    assert_eq!(releases(r.frame(vec![Event::WindowFocused(false)])), [""; 0]);
    assert_eq!(releases(r.frame(vec![])), both);
    assert_eq!(releases(r.frame(vec![])), [""; 0]);
    // The same when read-only is switched on.
    r.frame(vec![key(Key::ArrowDown, true, Modifiers::SHIFT)]);
    r.state(fill);
    r.state(|s| s.set_read_only(true));
    sent(&r.a.0);
    assert_eq!(releases(r.frame(vec![])), both);
    done.send(()).unwrap();
}
/// What Windows gives for an accent key and then Alt+F: "´f".
#[cfg(not(target_os = "macos"))]
#[test]
fn an_accent_before_an_alt_key_is_typed() {
    let mut r = Rig::new(true);
    let all = r.frame(vec![
        key(Key::F, true, Modifiers::ALT),
        Event::Text("´f".into()),
    ]);
    assert_eq!(
        all,
        ["+0xb4", "-0xb4", "+0xffe9", "+0x66", "-0x66", "-0xffe9"]
    );
}
/// Without windows of their own, all sessions see the same clicks.
#[test]
fn a_click_does_not_focus_a_session_embedded_in_the_main_window() {
    let mut r = Rig::new(true);
    let a = r.app.sessions.focused().unwrap();
    let (other, _ends) = session("b.example", true);
    let b = r.app.sessions.open("b", "b", other);
    r.app.sessions.detach(b);
    r.app.sessions.focus(a);
    assert!(r.ctx.embed_viewports());
    r.frame(vec![]);
    let p = r.at(0.5, 0.5);
    r.click(p, 0.0);
    assert_eq!(r.app.sessions.focused(), Some(a));
}
/// The program started on `initial`, with these settings from the last run.
fn started(
    settings: &crate::settings_file::tests::Memory,
    initial: Option<crate::gui::InitialSettings>,
) -> OptiVncApp {
    test_passwords::install();
    let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    cc.storage = Some(settings);
    OptiVncApp::with_rules(&cc, initial, &Rules::default())
}
#[test]
fn opening_a_link_does_not_turn_on_auto_connect() {
    for stored in [false, true] {
        let mut settings = Default::default();
        eframe::set_value(&mut settings, "auto_connect", &stored);
        let link = crate::gui::InitialSettings {
            host: "link.example".into(),
            port: 5900,
            password: None,
            auto_connect: true,
            vnc_file: None,
        };
        let mut app = started(&settings, Some(link));
        assert!(app.connect_on_first_frame, "the link itself connects");
        eframe::App::save(&mut app, &mut settings);
        assert_eq!(eframe::get_value(&settings, "auto_connect"), Some(stored));
    }
}
#[test]
fn ticking_auto_connect_does_not_replace_a_password_that_works() {
    let mut r = Rig::new(false);
    let store = |password| {
        keyring::Entry::new("optivnc", "tick.example:5900").unwrap().set_password(password).unwrap()
    };
    store("works");
    r.state(|s| {
        s.host = "tick.example".into();
        s.password = "untested".into();
    });
    r.frame(vec![]);
    click_text(&mut r, "Auto-connect on launch");
    assert!(r.app.auto_connect);
    assert_eq!(saved("tick.example:5900").as_deref(), Some("works"));
}
#[test]
fn a_ticked_auto_connect_works_once_a_connection_has() {
    let mut r = Rig::new(false);
    r.state(|s| {
        s.host = "auto.example".into();
        s.password = "typed".into();
    });
    r.frame(vec![]);
    click_text(&mut r, "Auto-connect on launch");
    let mut settings = Default::default();
    eframe::App::save(&mut r.app, &mut settings);
    // No password is known yet: the next start does not try without one.
    let next = started(&settings, None);
    assert!(next.auto_connect && !next.connect_on_first_frame);

    r.app.with_focused(|a| a.do_connect());
    let attempt = r.state(|s| s.attempt_seq);
    r.a.1
        .send(BridgeEvent::Connected {
            width: 8,
            height: 6,
            name: "auto".into(),
            encrypted: false,
            attempt,
        })
        .unwrap();
    r.frame(vec![]);
    eframe::App::save(&mut r.app, &mut settings);
    let next = started(&settings, None);
    assert!(next.auto_connect && next.connect_on_first_frame);
    assert_eq!(next.focused_state().unwrap().password, "typed");
}
#[test]
fn a_vnc_file_that_cannot_be_opened_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut r = Rig::new(false);
    let mut open = |name: &str| {
        r.app.with_focused(|a| a.open_vnc_file(dir.path().join(name)));
        r.frame(vec![]);
        r.frame(vec![]);
        r.texts.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>().join("\n")
    };
    let shown = open("missing.vnc");
    assert!(shown.contains("Cannot read") && shown.contains("missing.vnc"), "{shown}");
    std::fs::write(dir.path().join("list.vnc"), "a shopping list").unwrap();
    assert!(open("list.vnc").contains("is not a .vnc file"));
    std::fs::write(dir.path().join("old.vnc"), b"Host=old.example\ntitle=caf\xe9\n").unwrap();
    assert!(open("old.vnc").contains("old.example"));
}
#[test]
fn updating_the_opened_vnc_file_keeps_its_other_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.vnc");
    std::fs::write(&path, "[connection]\nHost=a.example\n[options]\nview_only=1\n").unwrap();
    let mut r = Rig::new(false);
    r.state(|s| {
        s.password = "pw".into();
        s.port_str = "5901".into();
        s.current_vnc_path = Some(path.clone());
        s.pending_save_connection = Some(SaveConnectionPrompt::New);
    });
    r.app.vnc_file_password = false;
    r.frame(vec![]);
    r.frame(vec![]);
    click_text(&mut r, "📄 Update x.vnc");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[connection]\nHost=a.example\nPort=5901\n[options]\nview_only=1\n"
    );
}
