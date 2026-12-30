//! A session against a small VNC server that writes down the input.

use super::*;
use crate::input::{button, keysym};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

#[derive(Debug, PartialEq)]
enum Sent {
    Key(u32, bool),
    Pointer(u16, u16, u8),
}

async fn serve(mut s: TcpStream, sent: mpsc::UnboundedSender<Sent>) -> std::io::Result<()> {
    s.write_all(b"RFB 003.008\n").await?;
    s.read_exact(&mut [0; 12]).await?;
    s.write_all(&[1, 1]).await?; // one login type: none
    s.read_u8().await?;
    s.write_u32(0).await?;
    s.read_u8().await?;
    s.write_all(&[0, 2, 0, 1]).await?;
    s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]).await?;
    s.write_u32(0).await?; // no name
    loop {
        match s.read_u8().await? {
            0 => drop(s.read_exact(&mut [0; 19]).await?),
            2 => {
                s.read_u8().await?;
                let encodings = s.read_u16().await? as usize;
                s.read_exact(&mut vec![0; encodings * 4]).await?;
            }
            3 => {
                s.read_exact(&mut [0; 9]).await?;
                // The whole screen, raw.
                s.write_all(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0]).await?;
                s.write_all(&[0; 8]).await?;
            }
            4 => {
                let down = s.read_u8().await? == 1;
                s.read_u16().await?;
                let _ = sent.send(Sent::Key(s.read_u32().await?, down));
            }
            5 => {
                let buttons = s.read_u8().await?;
                let (x, y) = (s.read_u16().await?, s.read_u16().await?);
                let _ = sent.send(Sent::Pointer(x, y, buttons));
            }
            other => panic!("unexpected message {other}"),
        }
    }
}

async fn session() -> (VncSession, mpsc::UnboundedReceiver<Sent>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sender, sent) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        // Ends with an error once the client hangs up.
        let _ = serve(stream, sender).await;
    });
    let policy = TlsPolicy::Off;
    let session = VncSession::connect_with_policy("127.0.0.1", port, None, policy).await;
    (session.unwrap(), sent)
}

async fn next(sent: &mut mpsc::UnboundedReceiver<Sent>) -> Sent {
    let next = tokio::time::timeout(Duration::from_secs(5), sent.recv()).await;
    next.expect("nothing more was sent").unwrap()
}

#[tokio::test]
async fn a_cancelled_combination_leaves_no_key_down() {
    let (mut session, mut sent) = session().await;
    tokio::select! {
        done = session.key_combo(&[keysym::CTRL_L], u32::from('c')) => done.unwrap(),
        first = next(&mut sent) => assert_eq!(first, Sent::Key(keysym::CTRL_L, true)),
    }
    while next(&mut sent).await != Sent::Key(keysym::CTRL_L, false) {}
}

#[tokio::test]
async fn a_cancelled_drag_lets_go_where_it_was() {
    let (mut session, mut sent) = session().await;
    tokio::select! {
        done = session.drag(0, 0, 100, 0) => done.unwrap(),
        () = async { while next(&mut sent).await != Sent::Pointer(30, 0, button::LEFT) {} } => {}
    }
    let mut last = 30;
    loop {
        match next(&mut sent).await {
            Sent::Pointer(x, 0, button::LEFT) => last = x,
            let_go => {
                assert_eq!(let_go, Sent::Pointer(last, 0, 0));
                break;
            }
        }
    }
}
