//! Disconnecting during an upload, from a server that writes slowly.

use super::super::*;
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{FileAttributes, Handle, OpenFlags, Status, StatusCode};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// Sent in some twenty writes.
const SIZE: usize = 160_000;

/// Holds files in memory.
struct Disk(Files);

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    }
}

impl russh_sftp::server::Handler for Disk {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn open(
        &mut self,
        id: u32,
        path: String,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let mut files = self.0.lock().unwrap();
        if flags.contains(OpenFlags::EXCLUDE) && files.contains_key(&path) {
            return Err(StatusCode::Failure);
        }
        if flags.contains(OpenFlags::TRUNCATE) || !files.contains_key(&path) {
            files.insert(path.clone(), Vec::new());
        }
        Ok(Handle { id, handle: path })
    }
    async fn close(&mut self, id: u32, _: String) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
    async fn write(
        &mut self,
        id: u32,
        path: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut files = self.0.lock().unwrap();
        let file = files.get_mut(&path).ok_or(StatusCode::Failure)?;
        let end = offset as usize + data.len();
        if file.len() < end {
            file.resize(end, 0);
        }
        file[offset as usize..end].copy_from_slice(&data);
        Ok(ok(id))
    }
    async fn fsetstat(
        &mut self,
        id: u32,
        _: String,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
    async fn remove(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        self.0.lock().unwrap().remove(&path);
        Ok(ok(id))
    }
}

struct Ssh {
    files: Files,
    channel: Option<Channel<Msg>>,
}

impl server::Handler for Ssh {
    type Error = russh::Error;
    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }
    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        _: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(id)?;
        let stream = self.channel.take().unwrap().into_stream();
        russh_sftp::server::run(stream, Disk(self.files.clone())).await;
        Ok(())
    }
}

/// Upload SIZE bytes to "/keep.txt", disconnect once the server has some of
/// it, and return what the server is left with.
fn disconnect_during_upload(before: Option<&[u8]>) -> HashMap<String, Vec<u8>> {
    let files: Files = Default::default();
    if let Some(before) = before {
        files
            .lock()
            .unwrap()
            .insert("/keep.txt".into(), before.to_vec());
    }
    let key =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let pin = key
        .public_key()
        .fingerprint(crate::ssh::HashAlg::Sha256)
        .to_string();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = files.clone();
    runtime.spawn(async move {
        let config = Arc::new(server::Config {
            keys: vec![key],
            ..Default::default()
        });
        let (socket, _) = listener.accept().await.unwrap();
        let session = server::run_stream(
            config,
            socket,
            Ssh {
                files: served,
                channel: None,
            },
        )
        .await
        .unwrap();
        let _ = session.await;
    });
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("keep.txt");
    std::fs::write(&local, vec![b'n'; SIZE]).unwrap();
    let ctx = Context::default();
    let mut tab = Tab::new();
    tab.local_initial = false;
    tab.worker = Some(
        Worker::start(
            ctx.clone(),
            "127.0.0.1".into(),
            port,
            "u".into(),
            "p".into(),
            CLIENT_ID,
            Some(pin),
        )
        .unwrap(),
    );
    for _ in 0..1000 {
        tab.poll(&ctx);
        if tab.connected {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(tab.connected, "{}", tab.notice);
    // The folder listing made on connecting, which this server refuses.
    for _ in 0..500 {
        tab.poll(&ctx);
        if tab.activity.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    tab.submit(Job::Upload {
        files: vec![
            (local.clone(), "/keep.txt".into(), before.is_some()),
            (local, "/next.txt".into(), false),
        ],
    });
    let some = |files: &Files| {
        files
            .lock()
            .unwrap()
            .get("/keep.txt")
            .is_some_and(|f| f.first() == Some(&b'n'))
    };
    for _ in 0..500 {
        if some(&files) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(some(&files), "the upload has begun");
    tab.disconnect();
    assert!(tab.notice.contains("finished first"), "{}", tab.notice);
    // Wait until the server has not changed for a second.
    let mut last = files.lock().unwrap().clone();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = files.lock().unwrap().clone();
        if now == last {
            return now;
        }
        last = now;
    }
}

fn finishes_only_the_file_being_sent(before: Option<&[u8]>) {
    let left = disconnect_during_upload(before);
    let sent = &left["/keep.txt"];
    assert!(*sent == vec![b'n'; SIZE], "{} bytes left", sent.len());
    assert!(!left.contains_key("/next.txt"));
}

#[test]
fn disconnecting_finishes_a_file_being_replaced() {
    finishes_only_the_file_being_sent(Some(b"original"));
}

#[test]
fn disconnecting_finishes_a_new_file() {
    finishes_only_the_file_being_sent(None);
}
