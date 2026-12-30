//! Playback against a small VNC server, through the bridge as the UI uses it.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::Instant;

use super::*;
use crate::bridge::Bridge;
use crate::vnc::client::TlsPolicy;

const RED: [u8; 3] = [255, 0, 0];

/// What the server shows, and what it was sent.
#[derive(Default)]
struct Server {
    port: u16,
    size: u16,
    screen: Mutex<Vec<[u8; 3]>>,
    /// Raised with every change of the screen.
    version: std::sync::atomic::AtomicU64,
    /// `key x` for a pressed key, `click x,y` for a pressed left button.
    input: Mutex<Vec<String>>,
    requests: std::sync::atomic::AtomicUsize,
    /// Turns the screen white when this key arrives.
    white_on: Option<char>,
    hang_up: AtomicBool,
    closed: AtomicBool,
}

impl Server {
    /// A black square screen of `size` pixels; `setup` changes the rest.
    fn start(size: u16, setup: impl FnOnce(&mut Server)) -> Arc<Server> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut server = Server {
            port: listener.local_addr().unwrap().port(),
            size,
            screen: Mutex::new(vec![[0; 3]; size as usize * size as usize]),
            ..Default::default()
        };
        setup(&mut server);
        let server = Arc::new(server);
        let serving = server.clone();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            // Ends with an error once the client hangs up.
            let _ = serving.serve(stream);
            serving.closed.store(true, Ordering::SeqCst);
        });
        server
    }

    fn set_pixel(&mut self, x: u16, y: u16, color: [u8; 3]) {
        self.screen.get_mut().unwrap()[y as usize * self.size as usize + x as usize] = color;
    }

    fn serve(&self, mut s: TcpStream) -> std::io::Result<()> {
        let size = self.size.to_be_bytes();
        s.write_all(b"RFB 003.008\n")?;
        s.read_exact(&mut [0; 12])?;
        s.write_all(&[1, 1])?; // one login type: none
        s.read_exact(&mut [0])?;
        s.write_all(&[0; 4])?;
        s.read_exact(&mut [0])?;
        s.write_all(&[size, size].concat())?;
        s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])?;
        s.write_all(&[0; 4])?; // no name
        s.set_read_timeout(Some(Duration::from_millis(2)))?;
        let mut shifts = [16, 8, 0];
        let mut waiting = false; // a request without an answer
        let mut shown = u64::MAX;
        loop {
            if self.hang_up.load(Ordering::SeqCst) {
                return Ok(());
            }
            let version = self.version.load(Ordering::SeqCst);
            if waiting && version != shown {
                let mut update = vec![0, 0, 0, 1, 0, 0, 0, 0];
                update.extend([size, size].concat());
                update.extend([0; 4]); // raw
                for [r, g, b] in self.screen.lock().unwrap().iter() {
                    let pixel = (*r as u32) << shifts[0]
                        | (*g as u32) << shifts[1]
                        | (*b as u32) << shifts[2];
                    update.extend(pixel.to_le_bytes());
                }
                s.write_all(&update)?;
                (waiting, shown) = (false, version);
            }
            let mut kind = [0];
            match s.read(&mut kind) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
            s.set_read_timeout(None)?;
            let mut take = |n: usize| {
                let mut b = vec![0; n];
                s.read_exact(&mut b).map(|()| b)
            };
            match kind[0] {
                0 => shifts.copy_from_slice(&take(19)?[13..16]),
                2 => {
                    let head = take(3)?;
                    take(4 * u16::from_be_bytes([head[1], head[2]]) as usize)?;
                }
                3 => {
                    self.requests.fetch_add(1, Ordering::SeqCst);
                    if take(9)?[0] == 0 {
                        shown = u64::MAX;
                    }
                    waiting = true;
                }
                4 => {
                    let b = take(7)?;
                    let key = char::from(b[6]);
                    if b[0] == 1 {
                        if self.white_on == Some(key) {
                            self.screen.lock().unwrap().fill([255; 3]);
                            self.version.fetch_add(1, Ordering::SeqCst);
                        }
                        self.input.lock().unwrap().push(format!("key {key}"));
                    }
                }
                5 => {
                    let b = take(5)?;
                    if b[0] == 1 {
                        let (x, y) = (
                            u16::from_be_bytes([b[1], b[2]]),
                            u16::from_be_bytes([b[3], b[4]]),
                        );
                        self.input.lock().unwrap().push(format!("click {x},{y}"));
                    }
                }
                other => panic!("unexpected message {other}"),
            }
            s.set_read_timeout(Some(Duration::from_millis(2)))?;
        }
    }

    fn input(&self) -> Vec<String> {
        self.input.lock().unwrap().clone()
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

/// Wait up to five seconds for something to become true.
fn eventually(what: &str, check: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < limit, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Connect to `server` and play `steps`, recorded at 1/`scale` of its size.
fn play(server: &Server, steps: Vec<MacroStep>, scale: f32) -> Bridge {
    let bridge = Bridge::spawn();
    let send = |command| bridge.cmd_tx.send(command).unwrap();
    send(VncCommand::Connect {
        attempt: 1,
        host: "127.0.0.1".into(),
        port: server.port,
        password: None,
        tls: TlsPolicy::Off,
    });
    send(VncCommand::PlayMacro {
        steps,
        subs: vec![],
        scale_x: scale,
        scale_y: scale,
        stopped: Default::default(),
    });
    wait_for(&bridge, "PlaybackStep");
    bridge
}

/// The next event whose name starts with `kind`.
fn wait_for(bridge: &Bridge, kind: &str) -> String {
    let limit = Instant::now() + Duration::from_secs(8);
    while Instant::now() < limit {
        match bridge.try_event() {
            Some(BridgeEvent::Frame { .. }) => {}
            Some(event) => {
                let event = format!("{event:?}");
                if event.starts_with(kind) {
                    return event;
                }
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
    panic!("no {kind}");
}

/// How the playback ended, or that it paused.
fn outcome(bridge: &Bridge) -> String {
    loop {
        let event = wait_for(bridge, "Playback");
        if !event.starts_with("PlaybackStep") {
            return event;
        }
    }
}

fn text(text: &str) -> MacroStep {
    MacroStep::TypeText { text: text.into() }
}

fn wait(ms: u64) -> MacroStep {
    MacroStep::WaitMs { ms }
}

fn group(steps: Vec<MacroStep>) -> MacroStep {
    MacroStep::Group {
        name: "group".into(),
        steps,
    }
}

fn wait_for_red(x: u16, y: u16, timeout_ms: u64, on_timeout: Vec<MacroStep>) -> MacroStep {
    MacroStep::WaitForPixel {
        x,
        y,
        r: 255,
        g: 0,
        b: 0,
        tolerance: 0,
        timeout_ms,
        on_timeout,
    }
}

fn if_red(x: u16, y: u16, on_pass: Vec<MacroStep>, on_fail: Vec<MacroStep>) -> MacroStep {
    MacroStep::IfPixelMatch {
        x,
        y,
        r: 255,
        g: 0,
        b: 0,
        tolerance: 0,
        on_pass,
        on_fail,
    }
}

/// Try again until a pixel is red, which it never is.
fn endless_loop() -> Vec<MacroStep> {
    let again = MacroStep::JumpTo {
        label: "again".into(),
    };
    vec![
        MacroStep::Label {
            name: "again".into(),
        },
        if_red(0, 0, vec![], vec![again]),
    ]
}

#[test]
fn stop_during_a_wait_ends_the_macro_and_input_works_again() {
    let server = Server::start(4, |_| {});
    let bridge = play(&server, vec![wait(30_000), text("x")], 1.0);
    bridge.cmd_tx.send(VncCommand::PlayStop).unwrap();
    assert_eq!(outcome(&bridge), "PlaybackStopped");
    bridge
        .cmd_tx
        .send(VncCommand::Pointer {
            x: 3,
            y: 2,
            buttons: 1,
        })
        .unwrap();
    eventually("the user's click", || server.input() == ["click 3,2"]);
}

#[test]
fn stop_during_a_verify_step_skips_its_recovery_steps() {
    let server = Server::start(4, |_| {});
    let bridge = play(
        &server,
        vec![wait_for_red(0, 0, 30_000, vec![text("r")])],
        1.0,
    );
    bridge.cmd_tx.send(VncCommand::PlayStop).unwrap();
    assert_eq!(outcome(&bridge), "PlaybackStopped");
    assert!(server.input().is_empty());
}

#[test]
fn stop_ends_a_repeat() {
    let server = Server::start(4, |_| {});
    let click = MacroStep::Click { x: 1, y: 1 };
    let bridge = play(
        &server,
        vec![MacroStep::Repeat {
            count: 200,
            steps: vec![click],
        }],
        1.0,
    );
    eventually("a click", || !server.input().is_empty());
    bridge.cmd_tx.send(VncCommand::PlayStop).unwrap();
    assert_eq!(outcome(&bridge), "PlaybackStopped");
    assert!(server.input().len() < 100);
}

#[test]
fn a_loop_of_jumps_can_be_paused_and_stopped() {
    let server = Server::start(4, |_| {});
    let bridge = play(&server, endless_loop(), 1.0);
    bridge.cmd_tx.send(VncCommand::PlayPause).unwrap();
    assert!(outcome(&bridge).contains("Paused by user"));
    bridge.cmd_tx.send(VncCommand::PlayResume).unwrap();
    wait_for(&bridge, "PlaybackStep");
    bridge.cmd_tx.send(VncCommand::PlayStop).unwrap();
    assert_eq!(outcome(&bridge), "PlaybackStopped");
}

#[test]
fn disconnect_ends_the_macro_and_the_connection() {
    for paused in [false, true] {
        let server = Server::start(4, |_| {});
        let typing = MacroStep::Repeat {
            count: 1000,
            steps: vec![text("x")],
        };
        let bridge = play(
            &server,
            vec![if paused {
                wait_for_red(0, 0, 1, vec![])
            } else {
                typing
            }],
            1.0,
        );
        if paused {
            assert!(outcome(&bridge).starts_with("PlaybackPaused"));
        }
        bridge.cmd_tx.send(VncCommand::Disconnect).unwrap();
        assert_eq!(outcome(&bridge), "PlaybackStopped");
        wait_for(&bridge, "Disconnected");
        eventually("the connection closes", || {
            server.closed.load(Ordering::SeqCst)
        });
    }
}

#[test]
fn closing_the_session_ends_a_paused_macro() {
    let server = Server::start(4, |_| {});
    let bridge = play(&server, vec![wait_for_red(0, 0, 1, vec![])], 1.0);
    assert!(outcome(&bridge).starts_with("PlaybackPaused"));
    drop(bridge);
    eventually("the connection closes", || {
        server.closed.load(Ordering::SeqCst)
    });
}

#[test]
fn a_pause_asked_for_during_a_wait_is_kept_and_happens_once() {
    let server = Server::start(4, |_| {});
    let bridge = play(&server, vec![wait(300), text("a"), text("b")], 1.0);
    bridge.cmd_tx.send(VncCommand::PlayPause).unwrap();
    assert!(outcome(&bridge).contains("Paused by user"));
    assert!(server.input().is_empty());
    bridge.cmd_tx.send(VncCommand::PlayResume).unwrap();
    assert_eq!(outcome(&bridge), "PlaybackDone");
    eventually("both keys", || server.input() == ["key a", "key b"]);
}

#[test]
fn a_step_that_fails_after_a_pause_was_asked_for_pauses_once() {
    let server = Server::start(4, |_| {});
    let bridge = play(
        &server,
        vec![wait_for_red(0, 0, 300, vec![]), text("a")],
        1.0,
    );
    bridge.cmd_tx.send(VncCommand::PlayPause).unwrap();
    assert!(outcome(&bridge).contains("timed out"));
    bridge.cmd_tx.send(VncCommand::PlaySkip).unwrap();
    assert_eq!(outcome(&bridge), "PlaybackDone");
}

#[test]
fn a_paused_connection_is_kept_alive() {
    let server = Server::start(4, |_| {});
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let client = VncClient::connect_with_policy("127.0.0.1", server.port, None, TlsPolicy::Off)
            .await
            .unwrap();
        let (_commands, mut cmd_rx) = mpsc::sync_channel(1);
        let client = Some(client);
        let before = server.requests();
        let paused = wait_for_resume(&client, &mut cmd_rx, Duration::from_millis(100));
        assert!(
            tokio::time::timeout(Duration::from_millis(1000), paused)
                .await
                .is_err()
        );
        assert!(
            server.requests() >= before + 3,
            "{} requests",
            server.requests() - before
        );
    });
}

#[test]
fn an_if_pixel_step_is_scaled() {
    for nested in [false, true] {
        let server = Server::start(20, |s| s.set_pixel(10, 10, RED));
        let step = if_red(5, 5, vec![text("y")], vec![text("n")]);
        let bridge = play(
            &server,
            vec![if nested { group(vec![step]) } else { step }],
            2.0,
        );
        assert_eq!(outcome(&bridge), "PlaybackDone");
        eventually("the right branch", || server.input() == ["key y"]);
    }
}

/// Text that cannot be read, for want of the models or of an area, is not
/// text that is absent: the user decides, at every level alike.
#[test]
fn an_if_text_step_that_cannot_read_pauses() {
    for nested in [false, true] {
        let server = Server::start(4, |_| {});
        let step = MacroStep::IfOcrContains {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            expected_text: "ok".into(),
            on_pass: vec![text("y")],
            on_fail: vec![text("n")],
        };
        let step = if nested { group(vec![step]) } else { step };
        let bridge = play(&server, vec![step, text("z")], 1.0);
        let end = outcome(&bridge);
        assert!(end.starts_with("PlaybackPaused"), "nested {nested}: {end}");
        assert!(server.input().is_empty());
        bridge.cmd_tx.send(VncCommand::PlaySkip).unwrap();
        assert_eq!(outcome(&bridge), "PlaybackDone");
    }
}

#[test]
fn a_jump_out_of_nested_steps_lands_on_the_label() {
    let jump = MacroStep::JumpTo {
        label: "end".into(),
    };
    let repeat = MacroStep::Repeat {
        count: 3,
        steps: vec![text("a"), if_red(0, 0, vec![], vec![jump])],
    };
    let label = MacroStep::Label { name: "end".into() };
    let server = Server::start(4, |_| {});
    let bridge = play(&server, vec![repeat, text("x"), label, text("z")], 1.0);
    assert_eq!(outcome(&bridge), "PlaybackDone");
    eventually("the step after the label", || {
        server.input() == ["key a", "key z"]
    });
}

#[test]
fn the_last_pixel_stays_on_a_smaller_screen() {
    let server = Server::start(512, |s| s.set_pixel(511, 511, RED));
    let bridge = play(&server, vec![wait_for_red(1023, 1023, 1000, vec![])], 0.5);
    assert_eq!(outcome(&bridge), "PlaybackDone");
}

#[test]
fn an_area_at_the_edge_still_matches_on_a_smaller_screen() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(523, 523, image::Rgba([0, 0, 0, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let step = MacroStep::VerifyRegionImage {
        x: 501,
        y: 501,
        w: 523,
        h: 523,
        reference_png: base64::engine::general_purpose::STANDARD.encode(png.into_inner()),
        tolerance: 0,
        match_pct: 1.0,
        timeout_ms: 1000,
        label: "corner".into(),
        on_timeout: vec![],
    };
    let bridge = play(&Server::start(512, |_| {}), vec![step], 0.5);
    assert_eq!(outcome(&bridge), "PlaybackDone");
}

#[test]
fn scaling_keeps_whole_results_and_the_edges() {
    // At every pair of sizes, a point goes to the pixel that shows it, and
    // an area up to the edge ends at the edge.
    for (from, to) in [
        (1000, 900),
        (1920, 1280),
        (1280, 1920),
        (1366, 1024),
        (3, 65535),
    ] {
        let scale = to as f32 / from as f32;
        for v in (0..from).step_by(1 + from as usize / 700) {
            let exact = (v as u64 * to as u64 / from as u64) as u16;
            assert_eq!(sc(v, scale), exact, "{v} of {from} on {to}");
            assert_eq!(
                sc(v, scale) + sc_len(v, from - v, scale),
                to,
                "{v} of {from} on {to}"
            );
        }
    }
    assert_eq!(
        (sc(700, 1.0), sc_len(700, 80, 1.0), sc_len(5, 0, 2.0)),
        (700, 80, 0)
    );
}

#[test]
fn text_with_accents_is_typed() {
    let server = Server::start(4, |_| {});
    let long = "aaaaaaaaaaaaaaaaaaaé";
    let bridge = play(&server, vec![text(long)], 1.0);
    assert_eq!(outcome(&bridge), "PlaybackDone");
    eventually("all keys", || server.input().len() == 20);
    assert_eq!(server.input()[19], "key é");
}

#[test]
fn recovery_steps_run_in_a_group() {
    let server = Server::start(4, |_| {});
    let steps = vec![group(vec![
        wait_for_red(0, 0, 50, vec![text("r")]),
        text("z"),
    ])];
    let bridge = play(&server, steps, 1.0);
    assert_eq!(outcome(&bridge), "PlaybackDone");
    eventually("recovery, then the rest", || {
        server.input() == ["key r", "key z"]
    });
}

#[test]
fn a_lost_connection_is_a_failure() {
    for nested in [false, true] {
        let server = Server::start(4, |_| {});
        let steps = vec![wait(300), text("abc")];
        let bridge = play(
            &server,
            if nested { vec![group(steps)] } else { steps },
            1.0,
        );
        server.hang_up.store(true, Ordering::SeqCst);
        let end = outcome(&bridge);
        assert!(
            end.starts_with("PlaybackFailed") && end.contains("Connection lost"),
            "{end}"
        );
    }
}

#[test]
fn a_connection_lost_while_idle_is_noticed_at_once() {
    // Paused by the user, paused by a failed step, and in a long wait.
    for (steps, pause) in [
        (vec![wait(100), wait(1)], true),
        (vec![wait_for_red(0, 0, 1, vec![])], false),
        (vec![wait(60_000)], false),
    ] {
        let server = Server::start(4, |_| {});
        let waits = steps.len() == 1 && matches!(steps[0], MacroStep::WaitMs { .. });
        let bridge = play(&server, steps, 1.0);
        if pause {
            bridge.cmd_tx.send(VncCommand::PlayPause).unwrap();
        }
        if !waits {
            assert!(outcome(&bridge).starts_with("PlaybackPaused"));
        }
        server.hang_up.store(true, Ordering::SeqCst);
        let end = outcome(&bridge);
        assert!(
            end.starts_with("PlaybackFailed") && end.contains("Connection lost"),
            "{end}"
        );
    }
}

#[test]
fn a_jump_to_a_missing_label_fails() {
    let jump = MacroStep::JumpTo {
        label: "nowhere".into(),
    };
    for first in [jump.clone(), wait_for_red(0, 0, 1, vec![jump])] {
        let server = Server::start(4, |_| {});
        let bridge = play(&server, vec![first, text("z")], 1.0);
        let end = outcome(&bridge);
        assert!(
            end.starts_with("PlaybackFailed") && end.contains("nowhere"),
            "{end}"
        );
        assert!(server.input().is_empty());
    }
}

#[test]
fn a_screenshot_in_a_group_shows_the_screen_now() {
    let path = std::env::temp_dir().join(format!("optivnc-shot-{}.png", std::process::id()));
    let server = Server::start(4, |s| s.white_on = Some('w'));
    let shot = MacroStep::Screenshot {
        path: path.display().to_string(),
    };
    let bridge = play(&server, vec![group(vec![text("w"), shot])], 1.0);
    assert_eq!(outcome(&bridge), "PlaybackDone");
    let pixel = image::open(&path).unwrap().to_rgb8().get_pixel(0, 0).0;
    std::fs::remove_file(&path).unwrap();
    assert_eq!(pixel, [255; 3]);
}

#[test]
fn a_server_that_goes_away_is_given_as_the_reason() {
    let server = Server::start(4, |_| {});
    let bridge = play(&server, vec![wait(1)], 1.0);
    assert_eq!(outcome(&bridge), "PlaybackDone");
    server.hang_up.store(true, Ordering::SeqCst);
    let end = std::time::Instant::now() + Duration::from_secs(5);
    let mut events = vec![];
    while !events.iter().any(|e| e == "Disconnected") {
        assert!(std::time::Instant::now() < end, "{events:?}");
        match bridge.try_event() {
            Some(BridgeEvent::Frame { .. }) => {}
            Some(event) => events.push(format!("{event:?}")),
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(events, [r#"Error("Connection lost: the server closed it")"#, "Disconnected"]);
}
