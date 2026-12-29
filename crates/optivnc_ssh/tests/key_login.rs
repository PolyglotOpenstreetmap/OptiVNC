//! Key login against an in-process russh server.

use std::sync::Arc;

use optivnc_ssh::{
    AcceptAllHostKeys, KeyError, SftpConnection, SshConnectOptions, SshKey, SshSession,
};
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{self, Auth, Server as _, VerifiedPublicKey};

#[derive(Clone)]
struct TestServer {
    accepted: PublicKey,
    password_too: bool,
}

impl server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        _: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if key.public_key.key_data() != self.accepted.key_data() {
            return Ok(Auth::reject());
        }
        if self.password_too {
            return Ok(Auth::Reject {
                proceed_with_methods: Some((&[russh::MethodKind::Password][..]).into()),
                partial_success: true,
            });
        }
        Ok(Auth::Accept)
    }

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if password == "good" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }
}

async fn serve(key: &SshKey, password_too: bool) -> u16 {
    let host_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let config = Arc::new(server::Config {
        auth_rejection_time: std::time::Duration::from_millis(1),
        keys: vec![host_key],
        ..Default::default()
    });
    let mut server = TestServer {
        accepted: key.public_line().unwrap().parse().unwrap(),
        password_too,
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = server.run_on_socket(config, &listener).await;
    });
    port
}

fn options(port: u16, user: &str, key: Option<&SshKey>, passwords: &[&str]) -> SshConnectOptions {
    SshConnectOptions::new(
        "127.0.0.1",
        port,
        user,
        passwords.iter().map(|p| p.to_string()).collect(),
        "SSH-2.0-OptiVncTest_0",
        Arc::new(AcceptAllHostKeys),
    )
    .with_key(key.cloned())
}

async fn connect(port: u16, key: Option<&SshKey>, passwords: &[&str]) -> Result<(), String> {
    SshSession::connect(options(port, "user", key, passwords))
        .await
        .map(drop)
}

#[tokio::test]
async fn a_key_logs_in_without_a_password() {
    let key = SshKey::generate("phone").unwrap();
    let port = serve(&key, false).await;
    connect(port, Some(&key), &[]).await.unwrap();
    let other = SshKey::generate("other").unwrap();
    let refused = connect(port, Some(&other), &[]).await.unwrap_err();
    assert!(refused.contains("key"), "{refused}");
    // A refused key still leaves the password.
    connect(port, Some(&other), &["good"]).await.unwrap();
    assert!(connect(port, None, &[]).await.is_err());
}

#[tokio::test]
async fn a_server_may_ask_for_both() {
    let key = SshKey::generate("phone").unwrap();
    let port = serve(&key, true).await;
    connect(port, Some(&key), &["good"]).await.unwrap();
    let missing = connect(port, Some(&key), &[]).await.unwrap_err();
    assert!(missing.contains("also wants a password"), "{missing}");
    let wrong = connect(port, Some(&key), &["bad"]).await.unwrap_err();
    assert!(wrong.contains("not the password"), "{wrong}");
}

#[test]
fn keys_survive_being_stored() {
    let key = SshKey::generate("my phone").unwrap();
    let read = SshKey::read(&key.private_text().unwrap(), None).unwrap();
    assert_eq!(read.fingerprint(), key.fingerprint());
    assert!(read.public_line().unwrap().ends_with(" my phone"));
}

#[test]
fn a_passphrase_is_asked_for_and_checked() {
    let mut rng = rand::rng();
    let plain = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let locked = plain.encrypt(&mut rng, "secret").unwrap();
    let text = locked.to_openssh(Default::default()).unwrap();
    let read = |passphrase| SshKey::read(&text, passphrase).map(|k| k.fingerprint());
    assert_eq!(read(None), Err(KeyError::PassphraseNeeded));
    assert_eq!(read(Some("")), Err(KeyError::PassphraseNeeded));
    assert_eq!(read(Some("wrong")), Err(KeyError::WrongPassphrase));
    assert!(read(Some("secret")).is_ok());
    let public = plain.public_key().to_openssh().unwrap();
    assert!(
        matches!(SshKey::read(&public, None), Err(KeyError::Unusable(m)) if m.contains(".pub"))
    );
    assert!(matches!(
        SshKey::read("hello", None),
        Err(KeyError::Unusable(_))
    ));
}

/// Runs OpenSSH's server as the current user, with a temporary folder in place
/// of the home folder.
#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs OpenSSH's server"]
async fn installs_a_key_over_sftp() {
    use std::os::unix::fs::PermissionsExt;

    struct Stop(std::process::Child);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let home = tempfile::tempdir().unwrap();
    let etc = tempfile::tempdir().unwrap();
    let (first, second) = (
        SshKey::generate("a").unwrap(),
        SshKey::generate("b").unwrap(),
    );
    let file = |name: &str, text: &str| {
        let path = etc.path().join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        path.display().to_string()
    };
    let host_key = file(
        "host",
        &SshKey::generate("").unwrap().private_text().unwrap(),
    );
    let extra = file("extra", &first.public_line().unwrap());
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let home_path = home.path().display();
    let config = file(
        "config",
        &format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {host_key}\nPidFile none\nUsePAM no\n\
             StrictModes no\nPasswordAuthentication no\n\
             AuthorizedKeysFile {extra} {home_path}/.ssh/authorized_keys\n\
             Subsystem sftp internal-sftp\nForceCommand internal-sftp -d {home_path}\n"
        ),
    );
    let _server = Stop(
        std::process::Command::new("/usr/sbin/sshd")
            .args(["-D", "-e", "-f", &config])
            .spawn()
            .unwrap(),
    );
    let user = std::env::var("USER").unwrap();
    let login = |key: &SshKey| SftpConnection::connect(options(port, &user, Some(key), &[]));
    let mut tries = 0;
    let sftp = loop {
        match login(&first).await {
            Ok(sftp) => break sftp,
            Err(e) if tries == 20 => panic!("{e}"),
            Err(_) => tries += 1,
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert!(login(&second).await.is_err());

    // An upload arrives whole, with its time and without extra permissions.
    let source = etc.path().join("source");
    std::fs::write(&source, "contents").unwrap();
    sftp.files()
        .upload_file_streamed(&source, "copy")
        .await
        .unwrap();
    let copy = home.path().join("copy");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "contents");
    assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o133, 0);

    // A folder arrives without what cannot be saved.
    let folder = home.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("ok"), "ok").unwrap();
    std::fs::write(folder.join("12:30"), "").unwrap();
    for (name, target) in [("up", ".."), ("broken", "nowhere"), ("zero", "/dev/zero")] {
        std::os::unix::fs::symlink(target, folder.join(name)).unwrap();
    }
    let pipe = std::process::Command::new("mkfifo").arg(folder.join("pipe")).status();
    assert!(pipe.unwrap().success());
    let saved = tempfile::tempdir().unwrap();
    let targets = [("folder".to_string(), true)];
    let summary = sftp.download_many(&targets, saved.path(), |_| ()).await.unwrap();
    let mut skipped: Vec<_> = summary.skipped.iter().map(|s| s.path.as_str()).collect();
    skipped.sort();
    assert_eq!(summary.files, 1);
    assert_eq!(
        skipped,
        ["folder/12:30", "folder/broken", "folder/pipe", "folder/up", "folder/zero"]
    );
    assert_eq!(std::fs::read_to_string(saved.path().join("folder/ok")).unwrap(), "ok");

    let keys = home.path().join(".ssh/authorized_keys");
    let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(sftp.files().install_key(&second).await, Ok(true));
    assert_eq!(mode(&keys), 0o600);
    assert_eq!(mode(keys.parent().unwrap()), 0o700);
    login(&second).await.unwrap();
    assert_eq!(sftp.files().install_key(&second).await, Ok(false));

    // Keep what is there, also without a line break at the end.
    std::fs::write(&keys, "# mine\nssh-ed25519 AAAA other").unwrap();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o664)).unwrap();
    assert_eq!(sftp.files().install_key(&second).await, Ok(true));
    let line = second.public_line().unwrap();
    assert_eq!(
        std::fs::read_to_string(&keys).unwrap(),
        format!("# mine\nssh-ed25519 AAAA other\n{line}\n")
    );
    assert_eq!(mode(&keys), 0o644);
}

/// Try a real server: `OPTIVNC_SSH_SERVER="host port user private-key-file"`.
/// Works in a new folder under `/tmp` there and removes it again.
#[tokio::test]
#[ignore = "needs OPTIVNC_SSH_SERVER"]
async fn real_server() {
    let server = std::env::var("OPTIVNC_SSH_SERVER").unwrap();
    let [host, port, user, file] = server.split(' ').collect::<Vec<_>>()[..] else {
        panic!("host port user private-key-file");
    };
    let key = SshKey::read(&std::fs::read_to_string(file).unwrap(), None)
        .ok()
        .unwrap();
    let mut login = options(port.parse().unwrap(), user, Some(&key), &[]);
    login.host = host.into();
    let sftp = SftpConnection::connect(login).await.unwrap();
    let files = sftp.files();

    let local = tempfile::tempdir().unwrap();
    let folder = format!("/tmp/optivnc-test-{}", rand::random::<u64>());
    files.create_dir(&folder).await.unwrap();
    let mut results = Vec::new();
    // Nothing, a little, and more than fits in one message.
    for size in [0, 9, 3_000_000] {
        let data: Vec<u8> = (0..size).map(|i: usize| (i * 31 % 251) as u8).collect();
        let (source, copy) = (local.path().join("source"), local.path().join("copy"));
        std::fs::write(&source, &data).unwrap();
        let _ = std::fs::remove_file(&copy);
        let remote = format!("{folder}/file");
        let sent = files.upload_file_streamed(&source, &remote).await;
        let listed = files.list_dir(&folder).await.map(|l| l[0].size);
        let received = files.download_new_file(&remote, &copy).await;
        let same = std::fs::read(&copy).is_ok_and(|copy| copy == data);
        let removed = files.remove_file(&remote).await;
        println!("{size} bytes: sent {sent:?}, listed {listed:?}, received {received:?}");
        results.push(same && listed == Ok(size as u64) && removed.is_ok());
    }
    files.remove_dir(&folder).await.unwrap();
    sftp.disconnect().await.unwrap();
    assert_eq!(results, [true; 3]);
}
