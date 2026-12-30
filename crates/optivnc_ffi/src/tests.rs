//! Native tests for the FFI layer against a scripted in-memory VNC peer.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{Notify, mpsc};
use optivnc_core::Session;
use optivnc_core::input::{button, keysym};
use optivnc_core::vnc::protocol::{PixelFormat, ServerInfo};
use russh::server::{Auth, Server as _};

use crate::api::{PointerButton, SessionEvent, VncFfiError, VncSession};
use crate::pump;

fn session_with_peer() -> (Session, DuplexStream) {
    session_with_buffer(1 << 16)
}

fn session_with_buffer(buf: usize) -> (Session, DuplexStream) {
    let (client_side, peer) = tokio::io::duplex(buf);
    let info = ServerInfo {
        width: 4,
        height: 3,
        pixel_format: PixelFormat::rgba32(),
        name: "scripted".into(),
    };
    (
        Session::from_stream_for_test(Box::new(client_side), info),
        peer,
    )
}

async fn read_pointer(peer: &mut DuplexStream) -> (u8, u16, u16) {
    let mut b = [0u8; 6];
    peer.read_exact(&mut b).await.unwrap();
    assert_eq!(b[0], 5);
    (
        b[1],
        u16::from_be_bytes([b[2], b[3]]),
        u16::from_be_bytes([b[4], b[5]]),
    )
}

#[tokio::test]
async fn button_press_release_and_chord_masks() {
    let (s, mut peer) = session_with_peer();
    let v = VncSession::from_session(s);
    v.pointer_button(10, 20, PointerButton::Left, true)
        .await
        .unwrap();
    v.pointer_move(11, 21).await.unwrap(); // drag keeps the button held
    v.pointer_button(11, 21, PointerButton::Right, true)
        .await
        .unwrap();
    v.pointer_button(11, 21, PointerButton::Left, false)
        .await
        .unwrap();
    v.pointer_button(11, 21, PointerButton::Right, false)
        .await
        .unwrap();
    let got = [
        read_pointer(&mut peer).await,
        read_pointer(&mut peer).await,
        read_pointer(&mut peer).await,
        read_pointer(&mut peer).await,
        read_pointer(&mut peer).await,
    ];
    assert_eq!(got[0], (button::LEFT, 10, 20));
    assert_eq!(got[1], (button::LEFT, 11, 21));
    assert_eq!(got[2], (button::LEFT | button::RIGHT, 11, 21));
    assert_eq!(got[3], (button::RIGHT, 11, 21));
    assert_eq!(got[4], (0, 11, 21));
}

#[tokio::test]
async fn out_of_range_coordinates_clamp() {
    let (s, mut peer) = session_with_peer();
    let v = VncSession::from_session(s);
    v.pointer_move(-30, 99_999).await.unwrap();
    assert_eq!(read_pointer(&mut peer).await, (0, 0, u16::MAX));
}

#[tokio::test]
async fn scroll_sends_wheel_press_release_pairs() {
    let (s, mut peer) = session_with_peer();
    let v = VncSession::from_session(s);
    v.pointer_scroll(5, 6, -2).await.unwrap();
    v.pointer_scroll(5, 6, 1).await.unwrap();
    let mut got = Vec::new();
    for _ in 0..6 {
        got.push(read_pointer(&mut peer).await.0);
    }
    assert_eq!(
        got,
        vec![
            button::SCROLL_UP,
            0,
            button::SCROLL_UP,
            0,
            button::SCROLL_DOWN,
            0
        ]
    );
}

#[tokio::test]
async fn key_events_and_type_text_reach_the_wire() {
    let (s, mut peer) = session_with_peer();
    let v = VncSession::from_session(s);
    v.key_event(keysym::CTRL_L, true).await.unwrap();
    v.type_text("a".into()).await.unwrap();
    v.key_event(keysym::CTRL_L, false).await.unwrap();
    let mut ev = Vec::new();
    for _ in 0..4 {
        let mut b = [0u8; 8];
        peer.read_exact(&mut b).await.unwrap();
        ev.push((b[1] == 1, u32::from_be_bytes([b[4], b[5], b[6], b[7]])));
    }
    assert_eq!(
        ev,
        vec![
            (true, keysym::CTRL_L),
            (true, u32::from('a')),
            (false, u32::from('a')),
            (false, keysym::CTRL_L)
        ]
    );
}

#[tokio::test]
async fn clipboard_goes_out_and_comes_in() {
    let (s, mut peer) = session_with_peer();
    let v = VncSession::from_session(s);
    v.set_clipboard("hi".into()).await.unwrap();
    let mut b = [0u8; 10];
    peer.read_exact(&mut b).await.unwrap();
    assert_eq!(&b[..1], &[6]);
    assert_eq!(&b[8..], b"hi");

    // ServerCutText "yo"
    peer.write_all(&[3, 0, 0, 0, 0, 0, 0, 2, b'y', b'o'])
        .await
        .unwrap();
    for _ in 0..100 {
        if let Some(t) = v.take_clipboard() {
            assert_eq!(t, "yo");
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("clipboard never arrived");
}

#[tokio::test]
async fn disconnecting_stops_text_being_typed() {
    let (s, mut peer) = session_with_peer();
    let v = Arc::new(VncSession::from_session(s));
    let typing = tokio::spawn({
        let v = Arc::clone(&v);
        async move { v.type_text("x".repeat(1000)).await }
    });
    peer.read_exact(&mut [0; 16]).await.unwrap();
    v.disconnect().await;
    let mut rest = Vec::new();
    // The connection closes, soon and with hardly a key more.
    let closed = tokio::time::timeout(Duration::from_secs(2), peer.read_to_end(&mut rest)).await;
    assert!(closed.is_ok());
    assert!(rest.len() <= 32, "{} more bytes", rest.len());
    assert!(typing.await.unwrap().is_err());
}

#[tokio::test]
async fn disconnected_session_reports_typed_error() {
    let (s, _peer) = session_with_peer();
    let v = VncSession::from_session(s);
    v.disconnect().await;
    assert!(!v.is_connected());
    assert_eq!(v.key_event(1, true).await, Err(VncFfiError::SessionClosed));
}

#[tokio::test]
async fn core_errors_map_to_typed_variants() {
    use optivnc_core::error::VncError;
    let e = VncFfiError::from(VncError::CertificateChanged {
        target: "h:1".into(),
        stored: "a".into(),
        presented: "b".into(),
    });
    assert_eq!(
        e,
        VncFfiError::CertificateChanged {
            target: "h:1".into(),
            pinned: "a".into(),
            presented: "b".into()
        }
    );
    assert_eq!(
        VncFfiError::from(VncError::ConnectionClosed),
        VncFfiError::ConnectionClosed
    );
    assert!(matches!(
        VncFfiError::from(VncError::AuthFailed("x".into())),
        VncFfiError::AuthFailed { .. }
    ));
    // The phone app tells a blocked client from a wrong password by the text.
    assert_eq!(
        VncFfiError::from(VncError::Refused("too many".into())),
        VncFfiError::AuthFailed {
            message: "too many".into()
        }
    );
}

#[tokio::test]
async fn empty_host_is_rejected_before_connecting() {
    let r = VncSession::connect("  ".into(), 5900, None, None, crate::api::TlsMode::Off).await;
    assert!(matches!(r, Err(VncFfiError::InvalidArgument { .. })));
}

#[tokio::test]
async fn pump_sends_first_frame_then_one_per_ack_and_closes_on_eof() {
    let (s, mut peer) = session_with_peer();
    let session = Arc::new(s);
    let ack = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(pump::run(session.clone(), ack.clone(), move |ev| {
        tx.send(ev).is_ok()
    }));

    match rx.recv().await.unwrap() {
        SessionEvent::Frame {
            width,
            height,
            rgba,
            refreshed,
        } => {
            assert_eq!((width, height), (4, 3));
            assert_eq!(refreshed, 0);
            assert_eq!(rgba.len(), 4 * 3 * 4);
        }
        _ => panic!("expected the initial frame"),
    }
    // Nothing more is requested or sent until the first frame is acknowledged.
    ack.notify_one();
    // Idle screen: the pump asks for incremental updates, sends nothing else.
    let mut req = [0u8; 10];
    peer.read_exact(&mut req).await.unwrap();
    assert_eq!((req[0], req[1]), (3, 1));
    assert!(rx.try_recv().is_err());

    // An update arrives (zero rectangles still counts as a completed update),
    // but it does not answer the request for the whole screen.
    assert_eq!(session.client.request_refresh().await.unwrap(), 1);
    peer.write_all(&[0, 0, 0, 0]).await.unwrap();
    assert!(matches!(
        rx.recv().await.unwrap(),
        SessionEvent::Frame { refreshed: 0, .. }
    ));
    ack.notify_one();
    let mut whole = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 3, 0, 0, 0, 0];
    whole.extend([7; 4 * 3 * 4]);
    peer.write_all(&whole).await.unwrap();
    assert!(matches!(
        rx.recv().await.unwrap(),
        SessionEvent::Frame { refreshed: 1, .. }
    ));

    // Server goes away: the stream ends with a typed error.
    drop(peer);
    loop {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
        {
            Some(SessionEvent::Closed { error }) => {
                assert!(error.is_some());
                break;
            }
            Some(_) => {}
            None => panic!("stream ended without Closed"),
        }
    }
    task.await.unwrap();
}

#[tokio::test]
async fn concurrent_pointer_calls_never_reorder_masks() {
    for _ in 0..20 {
        let (s, mut peer) = session_with_peer();
        let v = VncSession::from_session(s);
        let (a, b) = tokio::join!(
            v.pointer_button(1, 1, PointerButton::Left, true),
            v.pointer_move(2, 2)
        );
        a.unwrap();
        b.unwrap();
        let first = read_pointer(&mut peer).await.0;
        let second = read_pointer(&mut peer).await.0;
        // A move may precede the press, but must never carry a stale mask
        // after it.
        assert!(
            (first, second) == (0, button::LEFT) || (first, second) == (button::LEFT, button::LEFT),
            "masks out of order: {first} then {second}"
        );
    }
}

#[test]
fn unavailable_pin_store_is_not_a_certificate_change() {
    use optivnc_core::error::VncError;
    let e = VncFfiError::from(VncError::CertificateChanged {
        target: "h:1".into(),
        stored: crate::pin::STORE_UNAVAILABLE.into(),
        presented: "b".into(),
    });
    assert_eq!(
        e,
        VncFfiError::PinStoreUnavailable {
            target: "h:1".into()
        }
    );
}

#[tokio::test]
async fn unacked_frame_is_never_followed_by_another() {
    let (s, mut peer) = session_with_peer();
    let ack = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let timings = pump::Timings {
        ack_dead: Duration::from_millis(600),
        idle_poll: Duration::from_millis(50),
        heartbeat: Duration::from_secs(60),
    };
    let task = tokio::spawn(pump::run_with(
        Arc::new(s),
        ack,
        move |ev| tx.send(ev).is_ok(),
        timings,
    ));
    assert!(matches!(
        rx.recv().await.unwrap(),
        SessionEvent::Frame { .. }
    ));
    // New data arrives, but the first frame was never acknowledged.
    peer.write_all(&[0, 0, 0, 0]).await.unwrap();
    // Well past the old 500 ms ack timeout: still no second frame.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rx.try_recv().is_err());
    // A dead listener ends the stream with a timeout.
    match rx.recv().await.unwrap() {
        SessionEvent::Closed {
            error: Some(VncFfiError::Timeout { .. }),
        } => {}
        _ => panic!("expected Closed(Timeout)"),
    }
    task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn stalled_request_write_reports_the_timeout() {
    // A 4-byte pipe the peer never drains: the 10-byte update request stalls.
    let (s, _peer) = session_with_buffer(4);
    let ack = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(pump::run(Arc::new(s), ack.clone(), move |ev| {
        tx.send(ev).is_ok()
    }));
    assert!(matches!(
        rx.recv().await.unwrap(),
        SessionEvent::Frame { .. }
    ));
    ack.notify_one();
    match rx.recv().await.unwrap() {
        SessionEvent::Closed {
            error: Some(VncFfiError::Timeout { .. }),
        } => {}
        _ => panic!("expected Closed(Timeout)"),
    }
    task.await.unwrap();
}

#[tokio::test]
async fn idle_pump_stops_when_the_listener_is_gone() {
    let (s, _peer) = session_with_peer();
    let ack = Arc::new(Notify::new());
    let timings = pump::Timings {
        ack_dead: Duration::from_secs(30),
        idle_poll: Duration::from_millis(20),
        heartbeat: Duration::from_millis(40),
    };
    ack.notify_one(); // pre-acked first frame is dropped; ack again below
    let ack2 = ack.clone();
    let task = tokio::spawn(pump::run_with(
        Arc::new(s),
        ack,
        // Accept the first frame, reject everything after (sink gone).
        {
            let mut n = 0;
            move |_| {
                n += 1;
                n == 1
            }
        },
        timings,
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    ack2.notify_one();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("pump kept running")
        .unwrap();
}

#[test]
fn ssh_keys_are_created_and_read_back() {
    use crate::api::sftp::{SshKeyFfiError, create_ssh_key, read_ssh_key};
    let made = create_ssh_key("phone".into()).ok().unwrap();
    let read = read_ssh_key(made.private_text, None).ok().unwrap();
    assert_eq!(read.public_line, made.public_line);
    assert_eq!(read.fingerprint, made.fingerprint);
    assert!(matches!(
        read_ssh_key(made.public_line, None),
        Err(SshKeyFfiError::Unusable { .. })
    ));
}

#[tokio::test]
async fn a_damaged_saved_key_is_reported_before_connecting() {
    use crate::api::sftp::{SftpFfiError, SftpSession};
    let result = SftpSession::connect(
        "127.0.0.1".into(),
        1,
        "user".into(),
        String::new(),
        Some("damaged".into()),
        None,
    )
    .await;
    assert!(matches!(result, Err(SftpFfiError::InvalidArgument { .. })));
}

/// An SSH server that refuses every password and counts them.
#[derive(Clone, Default)]
struct SshServer {
    passwords: Arc<AtomicUsize>,
}

impl russh::server::Server for SshServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl russh::server::Handler for SshServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Self::Error> {
        self.passwords.fetch_add(1, Ordering::SeqCst);
        Ok(Auth::reject())
    }
}

#[tokio::test]
async fn a_password_goes_only_to_a_server_with_the_pinned_key() {
    use crate::api::sftp::{SftpFfiError, SftpSession, create_ssh_key};
    let host_key = create_ssh_key("host".into()).ok().unwrap();
    let config = Arc::new(russh::server::Config {
        auth_rejection_time: Duration::from_millis(1),
        keys: vec![russh::keys::PrivateKey::from_openssh(&host_key.private_text).unwrap()],
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut server = SshServer::default();
    let passwords = server.passwords.clone();
    tokio::spawn(async move {
        let _ = server.run_on_socket(config, &listener).await;
    });
    let connect = async |pin: Option<&str>| {
        SftpSession::connect(
            "127.0.0.1".into(),
            port,
            "user".into(),
            "secret".into(),
            None,
            pin.map(Into::into),
        )
        .await
        .err()
        .unwrap()
    };

    match connect(None).await {
        SftpFfiError::HostKeyUnknown { presented } => assert_eq!(presented, host_key.fingerprint),
        other => panic!("no pin: {other:?}"),
    }
    match connect(Some("SHA256:other")).await {
        SftpFfiError::HostKeyChanged { pinned, presented } => {
            assert_eq!(pinned, "SHA256:other");
            assert_eq!(presented, host_key.fingerprint);
        }
        other => panic!("wrong pin: {other:?}"),
    }
    assert_eq!(passwords.load(Ordering::SeqCst), 0);
    match connect(Some(&host_key.fingerprint)).await {
        SftpFfiError::OperationFailed { .. } => {}
        other => panic!("right pin: {other:?}"),
    }
    assert_eq!(passwords.load(Ordering::SeqCst), 1);
}
