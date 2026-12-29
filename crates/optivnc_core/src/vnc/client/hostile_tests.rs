//! Whatever a server sends, the client answers with an error: it does not
//! panic, hang, or reserve memory for a size that makes no sense.

use super::*;
use crate::hostile::{damaged, within};
use crate::vnc::stream::BoxedStream;
use rfb_encodings::get_encoder;

const W: u16 = 40;
const H: u16 = 24;

/// Let the reader of a connected client read `sent`, after which the server
/// hangs up. Returns what ended it.
async fn read(sent: Vec<u8>) -> VncError {
    let stream: BoxedStream = Box::new(std::io::Cursor::new(sent));
    let (reader, _writer) = tokio::io::split(stream);
    reader_loop(
        reader,
        Arc::new(RwLock::new(Framebuffer::new(W, H))),
        Default::default(),
        Default::default(),
        Default::default(),
        PixelFormat::rgba32(),
        Default::default(),
    )
    .await
    .expect_err("the server hung up")
}

/// An update with one rectangle.
fn update(x: u16, y: u16, w: u16, h: u16, encoding: i32, body: &[u8]) -> Vec<u8> {
    let mut sent = vec![0, 0, 0, 1];
    for n in [x, y, w, h] {
        sent.extend(n.to_be_bytes());
    }
    sent.extend(encoding.to_be_bytes());
    sent.extend(body);
    sent
}

/// Pictures that make an encoder use its different ways to pack one.
fn pictures() -> [Vec<u8>; 4] {
    let picture = |color: fn(usize) -> [u8; 3]| -> Vec<u8> {
        (0..W as usize * H as usize)
            .flat_map(|i| {
                let [r, g, b] = color(i);
                [r, g, b, 255]
            })
            .collect()
    };
    [
        picture(|_| [70, 80, 90]),
        picture(|i| if i % 3 == 0 { [0; 3] } else { [255; 3] }),
        picture(|i| [(i % 5 * 50) as u8, 9, 9]),
        picture(|i| [(i * 7) as u8, (i * 13) as u8, (i * 31) as u8]),
    ]
}

/// One valid message of every kind the client reads, by name.
fn messages() -> Vec<(String, Vec<u8>)> {
    let rect = |encoding, body: &[u8]| update(0, 0, W, H, encoding, body);
    let zip = || flate2::Compress::new(flate2::Compression::default(), true);
    let mut all = Vec::new();
    for (n, picture) in pictures().iter().enumerate() {
        let mut add = |name: &str, sent| all.push((format!("{name}, picture {n}"), sent));
        add("raw", rect(ENCODING_RAW, picture));
        let encoder = get_encoder(rfb_encodings::ENCODING_HEXTILE).unwrap();
        let packed = encoder.encode(picture, W, H, 0, 0);
        add("hextile", rect(ENCODING_HEXTILE, &packed));
        let encoder = get_encoder(rfb_encodings::ENCODING_TIGHT).unwrap();
        let packed = encoder.encode(picture, W, H, 0, 6);
        add("tight", rect(ENCODING_TIGHT, &packed));
        let packed = rfb_encodings::zlib::encode_zlib_persistent(picture, &mut zip()).unwrap();
        add("zlib", rect(ENCODING_ZLIB, &packed));
        let format = rfb_encodings::PixelFormat::rgba32();
        let packed =
            rfb_encodings::zrle::encode_zrle_persistent(picture, W, H, &format, &mut zip())
                .unwrap();
        add("zrle", rect(ENCODING_ZRLE, &packed));
    }
    let mut add = |name: &str, sent: Vec<u8>| all.push((name.to_string(), sent));
    // Three pixels are too few to be compressed.
    let gradient = [0x40, 2, 9, 8, 7, 1, 2, 3, 200, 100, 50];
    add(
        "tight gradient",
        update(0, 0, 3, 1, ENCODING_TIGHT, &gradient),
    );
    add(
        "copy",
        update(4, 4, 20, 10, ENCODING_COPY_RECT, &[0, 1, 0, 2]),
    );
    let cursor = [0x5A; 9 * 3 * 4 + 2 * 3];
    add("cursor", update(2, 2, 9, 3, ENCODING_CURSOR, &cursor));
    add("new size", update(0, 0, 50, 30, ENCODING_DESKTOP_SIZE, &[]));
    let screens = [&[1, 0, 0, 0][..], &[0; 16]].concat();
    add(
        "new screens",
        update(1, 0, 50, 30, ENCODING_EXT_DESKTOP_SIZE, &screens),
    );
    let mut open = update(0, 0, 1, 1, ENCODING_RAW, &[1, 2, 3, 4]);
    open[2..4].fill(0xFF);
    open.extend(&update(0, 0, 0, 0, ENCODING_LAST_RECT, &[])[4..]);
    add("unknown number of areas", open);
    add("colours", vec![1, 0, 0, 0, 0, 1, 1, 2, 3, 4, 5, 6]);
    add("bell", vec![2]);
    add("clipboard", b"\x03\0\0\0\0\0\0\x05hello".to_vec());
    all
}

#[tokio::test]
async fn the_messages_of_the_sweep_are_valid_to_begin_with() {
    for (name, sent) in messages() {
        // The unknown message after it is seen as one, so this one was read
        // to its end and no further.
        let error = read([sent, vec![255]].concat()).await;
        assert!(
            matches!(&error, VncError::Protocol(e) if e == "Unknown server message type: 255"),
            "{name}: {error}"
        );
    }
}

#[test]
fn damaged_messages_end_in_an_error() {
    within(120, |now| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        for (name, sent) in messages() {
            for damaged in damaged(&sent, 400) {
                now(format!("{name}: {damaged:?}"));
                runtime.block_on(read(damaged));
            }
        }
    });
}

#[tokio::test]
async fn sizes_that_make_no_sense_are_refused_before_anything_is_read() {
    let too_much = [0xFF; 4];
    let mut cases = vec![
        ("clipboard", [&[3, 0, 0, 0][..], &too_much].concat()),
        ("zlib", update(0, 0, 4, 4, ENCODING_ZLIB, &too_much)),
        ("zrle", update(0, 0, 4, 4, ENCODING_ZRLE, &too_much)),
        ("cursor", update(0, 0, 4096, 4096, ENCODING_CURSOR, &[])),
    ];
    for encoding in [
        ENCODING_RAW,
        ENCODING_COPY_RECT,
        ENCODING_HEXTILE,
        ENCODING_ZLIB,
        ENCODING_TIGHT,
        ENCODING_ZRLE,
        ENCODING_DESKTOP_SIZE,
        ENCODING_EXT_DESKTOP_SIZE,
    ] {
        cases.push(("area", update(0, 0, 0xFFFF, 0xFFFF, encoding, &[])));
    }
    for (name, sent) in cases {
        let error = read(sent.clone()).await;
        // Waiting for the rest would have ended in "hung up".
        assert!(
            matches!(error, VncError::Protocol(_)),
            "{name} {sent:?}: {error}"
        );
    }
}

/// What a server says until the session starts, by login. The last four
/// fail whatever follows, as it does not depend on what the client says.
fn logins() -> Vec<(&'static str, Vec<u8>)> {
    let v38 = b"RFB 003.008\n";
    let init = [
        &[
            0, 2, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ][..],
        b"\0\0\0\x04desk",
    ]
    .concat();
    let capability = |code: u8| [&[0, 0, 0, code][..], b"TGHTNOAUTH__"].concat();
    let ok = [0; 4];
    let password = [&[7; 16][..], &ok, &init].concat();
    let tight = [
        &[1, 16, 0, 0, 0, 1][..],
        &capability(0),
        &[0, 0, 0, 1],
        &capability(1),
        &ok,
        &init,
        &[0; 8],
    ]
    .concat();
    let vencrypt = [1, 19, 0, 2, 0, 1, 0, 0, 1, 5, 1, 22, 3, 3, 0, 9, 5, 5, 5, 5];
    vec![
        ("3.8 none", [v38, &[1, 1][..], &ok, &init].concat()),
        ("3.7 none", [b"RFB 003.007\n", &[1, 1][..], &init].concat()),
        (
            "3.3 none",
            [b"RFB 003.003\n", &[0, 0, 0, 1][..], &init].concat(),
        ),
        ("3.8 password", [v38, &[1, 2][..], &password].concat()),
        (
            "3.3 password",
            [b"RFB 003.003\n", &[0, 0, 0, 2][..], &password].concat(),
        ),
        ("tight", [v38, &tight[..]].concat()),
        ("vencrypt", [v38, &vencrypt[..]].concat()),
        (
            "apple",
            [v38, &[1, 30, 0, 2, 0, 128][..], &[0; 256], &ok, &init].concat(),
        ),
        (
            "rsa-aes",
            [v38, &[1, 6, 0, 0, 4, 0][..], &[0xC5; 256], &[9; 80]].concat(),
        ),
        ("refused", [v38, &[0][..], b"\0\0\0\x04busy"].concat()),
    ]
}

/// Log in to a server that says `sent` to every client, then hangs up.
async fn log_in(sent: Vec<u8>, policy: TlsPolicy) -> Result<VncClient> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let serving = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            stream.write_all(&sent).await.ok();
            stream.shutdown().await.ok();
            // Until the client is gone, so that it can read everything.
            let mut nowhere = tokio::io::sink();
            tokio::io::copy(&mut stream, &mut nowhere).await.ok();
        }
    });
    let client = VncClient::connect_as("127.0.0.1", port, Some("me"), Some("x"), policy).await;
    serving.abort();
    client
}

#[test]
fn damaged_logins_end_in_an_error_or_a_session() {
    let _store = crate::vnc::vencrypt::test_store();
    within(120, |now| {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (n, (name, sent)) in logins().into_iter().enumerate() {
            let client = runtime.block_on(log_in(sent.clone(), TlsPolicy::Off));
            assert_eq!(client.is_ok(), n < 6, "{name}: {:?}", client.err());
            for damaged in damaged(&sent, 150) {
                now(format!("{name}: {damaged:?}"));
                runtime.block_on(log_in(damaged, TlsPolicy::Off)).ok();
            }
        }
    });
}

#[test]
fn no_damaged_login_gets_past_required_encryption() {
    let _store = crate::vnc::vencrypt::test_store();
    within(120, |now| {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (name, sent) in logins() {
            for damaged in damaged(&sent, 50) {
                now(format!("{name}: {damaged:?}"));
                let client = runtime.block_on(log_in(damaged, TlsPolicy::Require));
                assert!(client.is_err(), "logged in without encryption");
            }
        }
    });
}
