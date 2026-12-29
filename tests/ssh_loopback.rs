//! Loopback tests for the generic SSH transport: an in-process russh server
//! (password auth + direct-tcpip) stands in for a real host.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use russh::server::{self, Auth, ChannelOpenHandle, Msg, Server as _, Session};
use russh::{Channel, ChannelId};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use optivnc::ssh::{
    AcceptAllHostKeys, HostKeyPolicy, PortForward, PublicKey, SshConnectOptions, SshSession,
};

#[derive(Clone)]
struct TestServer {
    good_password: &'static str,
    attempts: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
}

impl server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.connections.fetch_add(1, Ordering::SeqCst);
        self.clone()
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        if password == self.good_password {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _oa: &str,
        _op: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        // Dropping `reply` unanswered rejects the channel.
        let Ok(mut target) = TcpStream::connect((host, port as u16)).await else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut s = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut s, &mut target).await;
        });
        Ok(())
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn data(
        &mut self,
        _c: ChannelId,
        _d: &[u8],
        _s: &mut Session,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

struct Fixture {
    port: u16,
    attempts: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
}

async fn start_server() -> Fixture {
    let config = Arc::new(server::Config {
        auth_rejection_time: std::time::Duration::from_millis(1),
        auth_rejection_time_initial: Some(std::time::Duration::from_millis(0)),
        keys: vec![russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap()],
        ..Default::default()
    });
    let attempts = Arc::new(AtomicUsize::new(0));
    let connections = Arc::new(AtomicUsize::new(0));
    let mut srv = TestServer {
        good_password: "good",
        attempts: attempts.clone(),
        connections: connections.clone(),
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = srv.run_on_socket(config, &listener).await;
    });
    Fixture {
        port,
        attempts,
        connections,
    }
}

fn opts(port: u16, pws: &[&str]) -> SshConnectOptions {
    SshConnectOptions::new(
        "127.0.0.1",
        port,
        "user",
        pws.iter().map(|s| s.to_string()).collect(),
        "SSH-2.0-OptiVncTest_0",
        Arc::new(AcceptAllHostKeys),
    )
}

#[tokio::test]
async fn tries_passwords_on_one_connection() {
    let fx = start_server().await;
    let s = SshSession::connect(opts(fx.port, &["bad1", "bad2", "good", "never"]))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(s.working_password(), "good");
    assert_eq!(fx.connections.load(Ordering::SeqCst), 1);
    assert_eq!(fx.attempts.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn rejected_and_empty_credentials() {
    let fx = start_server().await;
    let e = SshSession::connect(opts(fx.port, &["bad"])).await.err().unwrap();
    assert_eq!(e, "Credentials rejected by server");
    assert_eq!(fx.connections.load(Ordering::SeqCst), 1);
    let e = SshSession::connect(opts(fx.port, &[])).await.err().unwrap();
    assert_eq!(e, "No password or key to try");
}

#[tokio::test]
async fn host_key_policy_can_reject() {
    struct DenyAll;
    impl HostKeyPolicy for DenyAll {
        fn check(&self, _h: &str, _p: u16, _k: &PublicKey) -> bool {
            false
        }
    }
    let fx = start_server().await;
    let denied = SshSession::connect(opts(fx.port, &["good"]).with_host_key_policy(Arc::new(DenyAll)))
        .await;
    assert!(denied.is_err());
    let ok = SshSession::connect(
        opts(fx.port, &["good"]).with_host_key_policy(Arc::new(AcceptAllHostKeys)),
    )
    .await;
    assert!(ok.is_ok());
}

#[tokio::test]
async fn port_forward_carries_traffic_and_stops() {
    // A target echo server the SSH server will dial.
    let echo = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = echo.accept().await else { break };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });

    let fx = start_server().await;
    let session = Arc::new(SshSession::connect(opts(fx.port, &["good"])).await.unwrap());
    let fwd = PortForward::start(session, "127.0.0.1", 0, "127.0.0.1", echo_port)
        .await
        .unwrap();
    assert!(fwd.is_running());
    let addr = fwd.local_addr();

    // Two independent connections through the same forward.
    for msg in [&b"hello tunnel"[..], &b"second"[..]] {
        let mut c = TcpStream::connect(addr).await.unwrap();
        c.write_all(msg).await.unwrap();
        let mut got = vec![0u8; msg.len()];
        tokio::time::timeout(std::time::Duration::from_secs(5), c.read_exact(&mut got))
            .await
            .expect("timeout")
            .unwrap();
        assert_eq!(got, msg);
    }

    fwd.stop();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(TcpStream::connect(addr).await.is_err(), "listener should be closed");
}

#[tokio::test]
async fn independent_sessions_coexist() {
    let a = start_server().await;
    let b = start_server().await;
    let sa = SshSession::connect(opts(a.port, &["good"])).await.unwrap();
    let sb = SshSession::connect(opts(b.port, &["x", "good"])).await.unwrap();
    assert_eq!(sa.working_password(), "good");
    assert_eq!(sb.working_password(), "good");
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SshSession>();
    assert_send_sync::<PortForward>();
}
