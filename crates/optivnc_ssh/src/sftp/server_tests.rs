//! Transfers against an in-process SFTP server with a made-up file tree.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh_sftp::protocol::{Attrs, Data, File, Handle, Name, Status, StatusCode};
use russh_sftp::server::Handler;
use tokio::net::{TcpListener, TcpStream};

use super::*;

#[derive(Clone)]
enum Node {
    File(Vec<u8>),
    Dir,
    /// A link to this path.
    Link(&'static str),
    /// Never ends when read.
    Device,
    /// Listed as a file, but a device once opened.
    Disguised,
}

#[derive(Default)]
struct Tree {
    /// In the order they are listed. A path may be there twice, as two names
    /// are that a case-ignoring disk treats as one.
    nodes: Vec<(String, Node)>,
    opened: Vec<String>,
    refuse_writes: bool,
    refuse_removal: bool,
    /// How long a read takes, and the most it gives.
    read_time: Duration,
    read_most: Option<usize>,
    /// The longest read asked for.
    longest_read: u32,
    /// Done when the first data arrives.
    on_write: Option<Box<dyn FnOnce() + Send>>,
}

impl Tree {
    fn find(&self, path: &str) -> Option<&Node> {
        self.nodes.iter().find(|(p, _)| p == path).map(|(_, n)| n)
    }

    fn follow(&self, path: &str) -> Option<&Node> {
        match self.find(path)? {
            Node::Link(target) => self.find(target),
            node => Some(node),
        }
    }
}

fn attributes(node: &Node, opened: bool) -> FileAttributes {
    let (mode, size) = match node {
        Node::File(data) => (0o100644, data.len()),
        Node::Dir => (0o040755, 0),
        Node::Link(target) => (0o120777, target.len()),
        Node::Disguised if !opened => (0o100644, 0),
        Node::Device | Node::Disguised => (0o020666, 0),
    };
    FileAttributes {
        size: Some(size as u64),
        permissions: Some(mode),
        ..FileAttributes::empty()
    }
}

struct Server {
    tree: Arc<Mutex<Tree>>,
    listed: bool,
}

fn done(id: u32) -> Result<Status, StatusCode> {
    Ok(Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    })
}

/// Handles are the paths themselves.
impl Handler for Server {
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
        let mut tree = self.tree.lock().unwrap();
        tree.opened.push(path.clone());
        let exists = tree.follow(&path).is_some();
        if exists && flags.contains(OpenFlags::EXCLUDE) {
            return Err(StatusCode::Failure);
        }
        if !exists {
            if !flags.contains(OpenFlags::CREATE) {
                return Err(StatusCode::NoSuchFile);
            }
            tree.nodes.push((path.clone(), Node::File(Vec::new())));
        }
        Ok(Handle { id, handle: path })
    }

    async fn close(&mut self, id: u32, _: String) -> Result<Status, StatusCode> {
        done(id)
    }

    async fn read(
        &mut self,
        id: u32,
        path: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let read_time = self.tree.lock().unwrap().read_time;
        tokio::time::sleep(read_time).await;
        let mut tree = self.tree.lock().unwrap();
        tree.longest_read = tree.longest_read.max(len);
        let len = tree.read_most.map_or(len as usize, |most| most.min(len as usize));
        let data = match tree.follow(&path) {
            Some(Node::File(data)) => {
                let rest = data.get(offset as usize..).unwrap_or_default();
                rest[..rest.len().min(len)].to_vec()
            }
            // Fail in the end, so that a broken client does not hang the test.
            Some(Node::Device | Node::Disguised) if offset < 4 << 20 => vec![0; len],
            _ => return Err(StatusCode::Failure),
        };
        if data.is_empty() {
            return Err(StatusCode::Eof);
        }
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        path: String,
        _: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let mut tree = self.tree.lock().unwrap();
        if tree.refuse_writes {
            return Err(StatusCode::Failure);
        }
        if let Some(act) = tree.on_write.take() {
            act();
        }
        for (known, node) in &mut tree.nodes {
            if let Node::File(content) = node
                && *known == path
            {
                content.extend(&data);
            }
        }
        done(id)
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        let tree = self.tree.lock().unwrap();
        let node = tree.follow(&path).ok_or(StatusCode::NoSuchFile)?;
        Ok(Attrs {
            id,
            attrs: attributes(node, false),
        })
    }

    async fn fstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        let tree = self.tree.lock().unwrap();
        let node = tree.follow(&path).ok_or(StatusCode::NoSuchFile)?;
        Ok(Attrs {
            id,
            attrs: attributes(node, true),
        })
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        _: String,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        done(id)
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        self.listed = false;
        match self.tree.lock().unwrap().follow(&path) {
            Some(Node::Dir) => Ok(Handle { id, handle: path }),
            _ => Err(StatusCode::NoSuchFile),
        }
    }

    async fn readdir(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        if std::mem::replace(&mut self.listed, true) {
            return Err(StatusCode::Eof);
        }
        let tree = self.tree.lock().unwrap();
        let children = tree.nodes.iter().filter_map(|(known, node)| {
            let name = known.strip_prefix(&path)?.strip_prefix('/')?;
            (!name.contains('/')).then(|| File::new(name, attributes(node, false)))
        });
        Ok(Name {
            id,
            files: children.collect(),
        })
    }

    async fn remove(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        let mut tree = self.tree.lock().unwrap();
        if tree.refuse_removal {
            return Err(StatusCode::PermissionDenied);
        }
        tree.nodes.retain(|(known, _)| *known != path);
        done(id)
    }
}

async fn serve(nodes: &[(&str, Node)]) -> (Sftp, Arc<Mutex<Tree>>) {
    let tree = Arc::new(Mutex::new(Tree {
        nodes: nodes.iter().map(|(p, n)| (p.to_string(), n.clone())).collect(),
        ..Tree::default()
    }));
    let (near, far) = tokio::io::duplex(1 << 16);
    let server = Server {
        tree: tree.clone(),
        listed: false,
    };
    russh_sftp::server::run(far, server).await;
    (Sftp::start(near).await.unwrap(), tree)
}

fn file(text: &str) -> Node {
    Node::File(text.into())
}

async fn download(sftp: &Sftp, targets: &[(&str, bool)], to: &Path) -> Result<DownloadSummary, String> {
    let targets: Vec<_> = targets.iter().map(|(p, d)| (p.to_string(), *d)).collect();
    sftp.download_many(&targets, to, |_| ()).await
}

fn skipped(summary: &DownloadSummary) -> Vec<(&str, &str)> {
    let mut all: Vec<_> = summary.skipped.iter().map(|s| (s.path.as_str(), s.reason)).collect();
    all.sort();
    all
}

fn local_names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_folder_download_reports_names_it_cannot_save() {
    let (sftp, _) = serve(&[
        ("/d", Node::Dir),
        ("/d/backup 12:30.log", file("log")),
        ("/d/a\\b", file("x")),
        ("/d/c:d", Node::Dir),
        ("/d/c:d/inside", file("x")),
        ("/d/ok.txt", file("ok")),
    ])
    .await;
    let local = tempfile::tempdir().unwrap();
    let summary = download(&sftp, &[("/d", true)], local.path()).await.unwrap();
    assert_eq!(summary.files, 1);
    assert_eq!(
        skipped(&summary),
        [
            ("/d/a\\b", BAD_NAME),
            ("/d/backup 12:30.log", BAD_NAME),
            ("/d/c:d", BAD_NAME)
        ]
    );
    assert_eq!(local_names(&local.path().join("d")), ["ok.txt"]);

    // Chosen directly, it is an error.
    let direct = download(&sftp, &[("/d/backup 12:30.log", false)], local.path()).await;
    assert!(direct.unwrap_err().contains("Invalid name"));
}

#[tokio::test]
async fn a_folder_download_passes_links_it_cannot_follow() {
    let (sftp, _) = serve(&[
        ("/d", Node::Dir),
        ("/d/broken", Node::Link("/nowhere")),
        ("/d/folder", Node::Link("/other")),
        ("/d/good", Node::Link("/other/file")),
        ("/d/last", file("last")),
        ("/other", Node::Dir),
        ("/other/file", file("linked")),
    ])
    .await;
    let local = tempfile::tempdir().unwrap();
    let summary = download(&sftp, &[("/d", true)], local.path()).await.unwrap();
    assert_eq!(summary.files, 2);
    assert_eq!(
        skipped(&summary),
        [("/d/broken", BROKEN_LINK), ("/d/folder", FOLDER_LINK)]
    );
    let read = |name| std::fs::read_to_string(local.path().join("d").join(name)).unwrap();
    assert_eq!((read("good").as_str(), read("last").as_str()), ("linked", "last"));
}

/// The same name listed twice stands in for two names a disk treats as one.
#[tokio::test]
async fn a_download_never_overwrites_its_own_files() {
    let (sftp, _) = serve(&[
        ("/d", Node::Dir),
        ("/d/file", file("first")),
        ("/d/file", file("second")),
        ("/d/sub", Node::Dir),
        ("/d/sub", Node::Dir),
        ("/d/sub/inside", file("inside")),
        ("/e", Node::Dir),
        ("/e/file", file("other")),
        ("/e/d", file("a file")),
    ])
    .await;
    let local = tempfile::tempdir().unwrap();
    // The second time, the files of the first are replaced.
    for old in [None, Some("old")] {
        if let Some(old) = old {
            std::fs::write(local.path().join("d/file"), old).unwrap();
        }
        let summary = download(&sftp, &[("/d", true)], local.path()).await.unwrap();
        let kept = std::fs::read_to_string(local.path().join("d/file")).unwrap();
        assert_eq!(kept, "first");
        assert_eq!(summary.files, 2);
        assert_eq!(
            skipped(&summary),
            [("/d/file", NAME_CLASH), ("/d/sub", NAME_CLASH)]
        );
    }
    // The same between items selected together.
    let targets = [("/d", true), ("/e/file", false), ("/e/d", false)];
    let summary = download(&sftp, &targets, local.path()).await.unwrap();
    assert_eq!(summary.files, 3);
    assert!(skipped(&summary).contains(&("/e/d", NAME_CLASH)));
}

#[tokio::test]
async fn devices_are_not_downloaded() {
    let (sftp, tree) = serve(&[
        ("/d", Node::Dir),
        ("/d/device", Node::Device),
        ("/d/link", Node::Link("/zero")),
        ("/d/ok", file("ok")),
        ("/zero", Node::Device),
        ("/disguised", Node::Disguised),
    ])
    .await;
    let local = tempfile::tempdir().unwrap();
    let summary = download(&sftp, &[("/d", true)], local.path()).await.unwrap();
    assert_eq!(summary.files, 1);
    assert_eq!(
        skipped(&summary),
        [("/d/device", NOT_REGULAR), ("/d/link", NOT_REGULAR)]
    );

    // Chosen directly, they are errors.
    let copy = local.path().join("copy");
    for path in ["/d/link", "/zero", "/disguised", "/d"] {
        let error = sftp.download_new_file(path, &copy).await.unwrap_err();
        assert!(error.contains(NOT_REGULAR), "{error}");
        let error = sftp.download_file(path, &copy).await.unwrap_err();
        assert!(error.contains(NOT_REGULAR), "{error}");
    }
    assert_eq!(local_names(local.path()), ["d"]);
    // Opening a pipe could block the server.
    assert!(!tree.lock().unwrap().opened.iter().any(|p| p == "/zero" || p == "/d/link"));
}

#[tokio::test]
async fn a_failed_new_upload_is_removed() {
    let (sftp, tree) = serve(&[("/there", file("theirs"))]).await;
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), "contents").unwrap();
    tree.lock().unwrap().refuse_writes = true;
    sftp.upload_new_file(local.path(), "/new").await.unwrap_err();
    assert!(tree.lock().unwrap().find("/new").is_none());
    // Not a file that was there before.
    sftp.upload_new_file(local.path(), "/there").await.unwrap_err();
    assert!(tree.lock().unwrap().find("/there").is_some());

    tree.lock().unwrap().refuse_writes = false;
    assert_eq!(sftp.upload_new_file(local.path(), "/new").await, Ok(8));

    tree.lock().unwrap().refuse_writes = true;
    tree.lock().unwrap().refuse_removal = true;
    let error = sftp.upload_new_file(local.path(), "/stuck").await.unwrap_err();
    assert!(error.contains("/stuck could not be removed"), "{error}");
}

#[tokio::test]
async fn uploading_a_folder_creates_nothing() {
    let (sftp, tree) = serve(&[]).await;
    let local = tempfile::tempdir().unwrap();
    sftp.upload_new_file(local.path(), "/new").await.unwrap_err();
    assert!(tree.lock().unwrap().opened.is_empty());
}

#[tokio::test]
async fn reading_text_stops_at_the_limit() {
    let (sftp, _) = serve(&[
        ("/link", Node::Link("/log")),
        ("/log", Node::File(vec![b'x'; 100_000])),
        ("/zero", Node::Device),
    ])
    .await;
    let whole = sftp.read_text("/link", 100_000).await.unwrap().unwrap();
    assert_eq!(whole.len(), 100_000);
    for path in ["/link", "/zero"] {
        let error = sftp.read_text(path, 99_999).await.unwrap_err();
        assert!(error.contains("larger than 99999 bytes"), "{error}");
    }
}

/// Bytes that differ from one place to the next.
fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn downloads_ask_for_large_pieces_and_stay_whole() {
    const PIECE: usize = 128 * 1024;
    let local = tempfile::tempdir().unwrap();
    // A server may give less than was asked.
    for most in [None, Some(1), Some(32 * 1024), Some(PIECE - 1)] {
        for size in [0, 1, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE + 7] {
            if most == Some(1) && size > 1 {
                continue; // Slow, and says no more.
            }
            let (sftp, tree) = serve(&[("/f", Node::File(pattern(size)))]).await;
            tree.lock().unwrap().read_most = most;
            let (new, kept) = (local.path().join("new"), local.path().join("kept"));
            assert_eq!(sftp.download_new_file("/f", &new).await, Ok(size as u64));
            sftp.download_file("/f", &kept).await.unwrap();
            for path in [&new, &kept] {
                let same = std::fs::read(path).unwrap() == pattern(size);
                assert!(same, "{size} bytes, at most {most:?} at once");
            }
            assert_eq!(tree.lock().unwrap().longest_read as usize, PIECE);
            std::fs::remove_file(new).unwrap();
        }
    }
}

/// Large pieces take their time on a slow link.
#[tokio::test(start_paused = true)]
async fn a_slow_download_is_not_given_up() {
    let (sftp, tree) = serve(&[("/f", file("slow"))]).await;
    tree.lock().unwrap().read_time = Duration::from_secs(20);
    let local = tempfile::tempdir().unwrap();
    let copy = local.path().join("f");
    sftp.download_file("/f", &copy).await.unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), b"slow");
}

/// A link that has gone silent, noticed before the connection is given up.
#[tokio::test(start_paused = true)]
async fn a_download_that_gets_no_answer_says_so() {
    let (sftp, tree) = serve(&[("/f", file("silent"))]).await;
    tree.lock().unwrap().read_time = Duration::from_secs(3600);
    let local = tempfile::tempdir().unwrap();
    let copy = local.path().join("f");
    let error = sftp.download_file("/f", &copy).await.unwrap_err();
    assert_eq!(error, "Cannot download /f: the server did not answer in time");
    assert!(!copy.exists());

    // The same between two files: nothing at all comes back any more.
    let (near, far) = tokio::io::duplex(1 << 16);
    let (server_side, relayed) = tokio::io::duplex(1 << 16);
    russh_sftp::server::run(server_side, Server { tree, listed: false }).await;
    let (silence, silent) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut far, mut relayed) = (far, relayed);
        tokio::select! {
            _ = tokio::io::copy_bidirectional(&mut far, &mut relayed) => {}
            _ = silent => std::future::pending().await,
        }
    });
    let sftp = Sftp::start(near).await.unwrap();
    silence.send(()).unwrap();
    let error = sftp.download_file("/f", &copy).await.unwrap_err();
    assert_eq!(error, "Cannot open /f: the server did not answer in time");
    let error = sftp.fetch_tree("/", &copy, &[], |_| false).await.unwrap_err();
    assert_eq!(error, "Cannot list /: the server did not answer in time");
}

/// A large file is not read into memory first: what happens to it during the
/// upload shows in the copy.
#[tokio::test]
async fn an_upload_that_replaces_a_file_reads_it_bit_by_bit() {
    let (sftp, tree) = serve(&[("/f", file(""))]).await;
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), pattern(4 << 20)).unwrap();
    let shortened = local.reopen().unwrap();
    tree.lock().unwrap().on_write = Some(Box::new(move || shortened.set_len(2 << 20).unwrap()));
    assert_eq!(sftp.upload_file(local.path(), "/f").await, Ok(2 << 20));
    let tree = tree.lock().unwrap();
    assert!(matches!(tree.find("/f"), Some(Node::File(data)) if *data == pattern(2 << 20)));
}

/// An SSH server with the tree behind SFTP; anybody may log in.
struct Ssh {
    tree: Arc<Mutex<Tree>>,
    channel: Option<russh::Channel<russh::server::Msg>>,
}

impl russh::server::Handler for Ssh {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, _: &str) -> Result<russh::server::Auth, russh::Error> {
        Ok(russh::server::Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        channel: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _: &mut russh::server::Session,
    ) -> Result<(), russh::Error> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        id: russh::ChannelId,
        _: &str,
        session: &mut russh::server::Session,
    ) -> Result<(), russh::Error> {
        session.channel_success(id)?;
        let server = Server {
            tree: self.tree.clone(),
            listed: false,
        };
        russh_sftp::server::run(self.channel.take().unwrap().into_stream(), server).await;
        Ok(())
    }
}

/// Connect over a link that carries `carries` bytes to the server and then
/// goes silent both ways, without closing.
async fn connect_over_link(carries: usize) -> SftpConnection {
    let config = Arc::new(russh::server::Config {
        keys: vec![
            russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap(),
        ],
        ..Default::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let far = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let ssh = Ssh {
            tree: Default::default(),
            channel: None,
        };
        let _ = russh::server::run_stream(config, stream, ssh).await.unwrap().await;
    });
    let link = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = link.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (near, _) = link.accept().await.unwrap();
        let far = TcpStream::connect(far).await.unwrap();
        let (mut from_near, mut to_near) = near.into_split();
        let (mut from_far, mut to_far) = far.into_split();
        let left = AtomicUsize::new(carries);
        let there = async {
            let mut piece = [0; 4096];
            loop {
                let n = from_near.read(&mut piece).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                if left.load(Ordering::SeqCst) < n {
                    left.store(0, Ordering::SeqCst);
                    std::future::pending::<()>().await;
                }
                left.fetch_sub(n, Ordering::SeqCst);
                to_far.write_all(&piece[..n]).await.unwrap();
            }
        };
        let back = async {
            let mut piece = [0; 4096];
            loop {
                let n = from_far.read(&mut piece).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                if left.load(Ordering::SeqCst) == 0 {
                    std::future::pending::<()>().await;
                }
                if to_near.write_all(&piece[..n]).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            _ = there => {}
            _ = back => {}
        }
    });
    let options = SshConnectOptions::new(
        "127.0.0.1",
        port,
        "user",
        vec!["any".into()],
        "SSH-2.0-OptiVncTest_0",
        Arc::new(crate::AcceptAllHostKeys),
    );
    SftpConnection::connect(options).await.unwrap()
}

#[tokio::test]
async fn an_upload_over_a_dead_link_fails() {
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), pattern(4 << 20)).unwrap();
    let connection = connect_over_link(500_000).await;
    let upload = connection.files().upload_new_file(local.path(), "/f");
    let ended = tokio::time::timeout(Duration::from_secs(8), upload).await;
    let error = ended.expect("the upload hangs").unwrap_err();
    assert!(error.contains("Connection lost"), "{error}");
}

/// As when only the server's SFTP program ends.
#[tokio::test]
async fn an_upload_ends_with_the_stream() {
    let (near, far) = tokio::io::duplex(1 << 16);
    let tree = Arc::new(Mutex::new(Tree::default()));
    let (stop, stopped) = tokio::sync::oneshot::channel();
    tree.lock().unwrap().on_write = Some(Box::new(|| stop.send(()).unwrap()));
    let (server_side, relayed) = tokio::io::duplex(1 << 16);
    let server = Server {
        tree,
        listed: false,
    };
    russh_sftp::server::run(server_side, server).await;
    tokio::spawn(async move {
        let (mut far, mut relayed) = (far, relayed);
        tokio::select! {
            _ = tokio::io::copy_bidirectional(&mut far, &mut relayed) => {}
            _ = stopped => {}
        }
    });
    let sftp = Sftp::start(near).await.unwrap();
    let data = pattern(4 << 20);
    let upload = sftp.upload_bytes("/f", &data, None, None);
    let ended = tokio::time::timeout(Duration::from_secs(5), upload).await;
    let error = ended.expect("the upload hangs").unwrap_err();
    assert!(error.contains("Connection lost"), "{error}");
}

#[tokio::test]
async fn an_idle_connection_stays_up() {
    let connection = connect_over_link(usize::MAX).await;
    // Longer than a dead one lasts.
    tokio::time::sleep(crate::session::KEEPALIVE_INTERVAL * 6).await;
    let local = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(local.path(), "still here").unwrap();
    assert_eq!(connection.files().upload_new_file(local.path(), "/f").await, Ok(10));
}
