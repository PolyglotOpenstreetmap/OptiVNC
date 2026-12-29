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

/// A server on this machine, until it is dropped.
struct Server {
    files: Files,
    port: u16,
    pin: String,
    _runtime: tokio::runtime::Runtime,
}

impl Server {
    fn start() -> Self {
        let files: Files = Default::default();
        let key =
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap();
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
            while let Ok((socket, _)) = listener.accept().await {
                let ssh = Ssh {
                    files: served.clone(),
                    channel: None,
                };
                let session = server::run_stream(config.clone(), socket, ssh)
                    .await
                    .unwrap();
                tokio::spawn(session);
            }
        });
        Self {
            files,
            port,
            pin,
            _runtime: runtime,
        }
    }

    fn file(&self, path: &str) -> Option<Vec<u8>> {
        self.files.lock().unwrap().get(path).cloned()
    }

    /// Whether part of "/keep.txt" was written, all with `byte`.
    fn has_part(&self, byte: u8) -> bool {
        self.file("/keep.txt")
            .is_some_and(|file| file.first() == Some(&byte))
    }

    fn worker(&self, ctx: &Context) -> Worker {
        let (host, user, password) = ("127.0.0.1".into(), "u".into(), "p".into());
        let pin = Some(self.pin.clone());
        Worker::start(ctx.clone(), host, self.port, user, password, CLIENT_ID, pin).unwrap()
    }

    /// A tab that is connected and has nothing to do.
    fn tab(&self, ctx: &Context) -> Tab {
        let mut tab = Tab::new();
        tab.local_initial = false;
        tab.worker = Some(self.worker(ctx));
        poll_until(ctx, &mut tab, |tab| tab.connected);
        // The listing made on connecting, which this server refuses.
        poll_until(ctx, &mut tab, |tab| tab.activity.is_none());
        tab
    }
}

fn wait_until(what: impl Fn() -> bool) {
    for _ in 0..1000 {
        if what() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("waited too long");
}

fn poll_until(ctx: &Context, tab: &mut Tab, done: impl Fn(&Tab) -> bool) {
    for _ in 0..1000 {
        tab.poll(ctx);
        if done(tab) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("waited too long: {}", tab.notice);
}

/// SIZE times `byte`, in a file that is removed at the end.
fn local_file(byte: u8) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), vec![byte; SIZE]).unwrap();
    file
}

fn upload(files: &[(&tempfile::NamedTempFile, &str, bool)]) -> Job {
    Job::Upload {
        files: files
            .iter()
            .map(|(local, remote, replace)| (local.path().into(), remote.to_string(), *replace))
            .collect(),
    }
}

/// Disconnect while the first of two files is sent.
fn finishes_only_the_file_being_sent(replace: bool) {
    let ctx = Context::default();
    let server = Server::start();
    if replace {
        server
            .files
            .lock()
            .unwrap()
            .insert("/keep.txt".into(), b"original".to_vec());
    }
    let mut tab = server.tab(&ctx);
    let local = local_file(b'n');
    tab.submit(upload(&[
        (&local, "/keep.txt", replace),
        (&local, "/next.txt", false),
    ]));
    wait_until(|| server.has_part(b'n'));
    tab.disconnect();
    assert!(tab.notice.contains("finished first"), "{}", tab.notice);

    tab.host = "127.0.0.1".into();
    tab.username = "u".into();
    tab.password = "p".into();
    tab.connect(&ctx, &Preferences::default());
    assert!(
        tab.worker.is_none() && tab.notice.contains("still being finished"),
        "{}",
        tab.notice
    );

    poll_until(&ctx, &mut tab, |tab| tab.finishing.is_none());
    assert!(tab.notice.contains("has finished"), "{}", tab.notice);
    let sent = server.file("/keep.txt").unwrap();
    assert!(sent == vec![b'n'; SIZE], "{} bytes left", sent.len());
    assert_eq!(server.file("/next.txt"), None);
    tab.connect(&ctx, &Preferences::default());
    assert!(tab.worker.is_some(), "{}", tab.notice);
}

#[test]
fn disconnecting_finishes_a_file_being_replaced() {
    finishes_only_the_file_being_sent(true);
}

#[test]
fn disconnecting_finishes_a_new_file() {
    finishes_only_the_file_being_sent(false);
}

#[test]
fn two_uploads_never_write_the_same_file() {
    let ctx = Context::default();
    let server = Server::start();
    let (mut first, mut second) = (server.tab(&ctx), server.tab(&ctx));
    let (old, new) = (local_file(b'o'), local_file(b'n'));
    first.submit(upload(&[(&old, "/keep.txt", true)]));
    wait_until(|| server.has_part(b'o'));
    first.disconnect();
    second.submit(upload(&[(&new, "/keep.txt", true)]));
    poll_until(&ctx, &mut second, |tab| {
        tab.error && tab.notice.contains("still being uploaded")
    });
    poll_until(&ctx, &mut second, |tab| tab.activity.is_none());
    poll_until(&ctx, &mut first, |tab| tab.finishing.is_none());
    assert!(server.file("/keep.txt").unwrap() == vec![b'o'; SIZE]);
    // Afterwards it can be replaced.
    second.submit(upload(&[(&new, "/keep.txt", true)]));
    poll_until(&ctx, &mut second, |tab| tab.activity.is_none());
    assert!(
        server.file("/keep.txt").unwrap() == vec![b'n'; SIZE],
        "{}",
        second.notice
    );
}

struct AnyKey;

impl crate::ssh::HostKeyPolicy for AnyKey {
    fn check(&self, _: &str, _: u16, _: &crate::ssh::PublicKey) -> bool {
        true
    }
}

#[test]
fn disconnecting_between_two_files_does_not_send_the_next() {
    let server = Server::start();
    let (cancel, canceled) = tokio::sync::watch::channel(());
    let uploads = worker::Uploads {
        server: "test".into(),
        sending: tokio::sync::Mutex::new(()),
        canceled,
    };
    let local = local_file(b'n');
    let job = upload(&[(&local, "/keep.txt", true), (&local, "/next.txt", true)]);
    let cancel = Mutex::new(Some(cancel));
    let progress = |done, _| {
        if done == 1 {
            drop(cancel.lock().unwrap().take());
        }
    };
    let options = crate::ssh::SshConnectOptions::new(
        "127.0.0.1",
        server.port,
        "u",
        vec!["p".into()],
        CLIENT_ID,
        Arc::new(AnyKey),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let client = crate::ssh::SftpConnection::connect(options).await.unwrap();
        worker::run(&client, job, &uploads, progress)
            .await
            .map(|_| ())
            .unwrap();
    });
    assert!(server.file("/keep.txt").unwrap() == vec![b'n'; SIZE]);
    assert_eq!(server.file("/next.txt"), None);
}
