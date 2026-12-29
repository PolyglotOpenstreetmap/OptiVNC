//! Port forwarding through an in-process russh server.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use optivnc_ssh::{AcceptAllHostKeys, PortForward, SshConnectOptions, SshSession};
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, Msg, Server as _, Session};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Lets everybody in and answers every forwarded connection with an echo.
#[derive(Clone)]
struct Echo;

impl server::Server for Echo {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for Echo {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: russh::Channel<Msg>,
        _: &str,
        _: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        tokio::spawn(async move {
            let (mut read, mut write) = tokio::io::split(channel.into_stream());
            let _ = tokio::io::copy(&mut read, &mut write).await;
        });
        Ok(())
    }
}

async fn echoes(stream: &mut TcpStream) -> bool {
    let mut answer = [0; 5];
    let talk = async {
        stream.write_all(b"hello").await?;
        stream.read_exact(&mut answer).await
    };
    let talked = tokio::time::timeout(Duration::from_secs(5), talk).await;
    matches!(talked, Ok(Ok(_))) && answer == *b"hello"
}

/// Uses up the file descriptors, so it runs again in a process of its own with
/// a low limit.
#[test]
fn a_forward_survives_running_out_of_files() {
    const ALONE: &str = "OPTIVNC_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let status = std::process::Command::new("sh")
            .args(["-c", "ulimit -n 128 && exec \"$0\" --exact a_forward_survives_running_out_of_files"])
            .arg(std::env::current_exe().unwrap())
            .env(ALONE, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let config = Arc::new(server::Config {
            keys: vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()],
            ..Default::default()
        });
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = Echo.run_on_socket(config, &listener).await;
        });
        let options = SshConnectOptions::new(
            "127.0.0.1",
            port,
            "user",
            vec!["any".into()],
            "SSH-2.0-OptiVncTest_0",
            Arc::new(AcceptAllHostKeys),
        );
        let session = Arc::new(SshSession::connect(options).await.unwrap());
        let forward = PortForward::start(session, "127.0.0.1", 0, "echo", 7).await.unwrap();
        let mut before = TcpStream::connect(forward.local_addr()).await.unwrap();
        assert!(echoes(&mut before).await);

        let mut hoard = Vec::new();
        while let Ok(file) = std::fs::File::open("/dev/null") {
            hoard.push(file);
        }
        // Leaves one descriptor, for the client's end alone.
        hoard.pop();
        let mut during = TcpStream::connect(forward.local_addr()).await.unwrap();
        assert!(std::fs::File::open("/dev/null").is_err());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(forward.is_running());
        assert!(echoes(&mut before).await);
        drop(hoard);
        assert!(echoes(&mut during).await);
    });
}
