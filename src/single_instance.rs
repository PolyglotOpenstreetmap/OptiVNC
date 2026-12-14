//! One OptiVNC process for all windows.
//!
//! The first copy started becomes the *primary*: it holds a lock file in the
//! settings folder and listens on a loopback port. A copy started later
//! hands its target (a `.vnc` file or a link, or nothing) to the primary and
//! exits, so every window shares one host list and one set of settings
//! instead of each process overwriting the other's saves.
//!
//! The lock is an OS file lock, released when the primary ends however it
//! ends, so a crash never leaves a stale primary behind. The port and a
//! random token are written beside the lock; only a process that can read
//! the user's settings folder knows the token. A target never contains a
//! password (see `crate::launch`).

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const LOCK_FILE: &str = "instance.lock";
const ADDRESS_FILE: &str = "instance.addr";
/// Longest target accepted, in bytes (a path or a link).
const MAX_TARGET: u64 = 32 * 1024;
/// How long a later copy waits for a primary that is still starting.
const HANDOVER_WAIT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// Called from the listener thread when a target arrives, to wake the GUI.
type Waker = Box<dyn Fn() + Send + Sync>;

/// The primary's end: targets handed over by later copies.
pub struct Inbox {
    targets: mpsc::Receiver<String>,
    waker: Arc<OnceLock<Waker>>,
    /// Held for the life of the process: this is what makes it the primary.
    _lock: File,
}

impl Inbox {
    /// The next target a later copy handed over; an empty one only asks for
    /// the window to be shown.
    pub fn try_next(&self) -> Option<String> {
        self.targets.try_recv().ok()
    }

    /// Set what wakes the GUI when a target arrives (once the GUI exists).
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        let _ = self.waker.set(Box::new(waker));
    }
}

/// What this process is, as decided by [`claim`].
pub enum Claim {
    /// The first copy: show the GUI and take what later copies hand over.
    Primary(Inbox),
    /// Another copy took the target: this process has nothing left to do.
    HandedOver,
    /// No primary could be reached or become: run on its own, as before.
    Alone,
}

/// Become the primary for the settings folder `dir`, or hand `target` to
/// the one that is.
pub fn claim(dir: &Path, target: &str) -> Claim {
    if std::fs::create_dir_all(dir).is_err() {
        return Claim::Alone;
    }
    let Ok(lock) = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))
    else {
        return Claim::Alone;
    };
    match lock.try_lock() {
        Ok(()) => match listen(dir, lock) {
            Ok(inbox) => Claim::Primary(inbox),
            Err(_) => Claim::Alone,
        },
        Err(std::fs::TryLockError::WouldBlock) => {
            // The primary may only just have started: give it a moment to
            // publish its address.
            let deadline = Instant::now() + HANDOVER_WAIT;
            loop {
                if hand_over(dir, target).is_ok() {
                    return Claim::HandedOver;
                }
                if Instant::now() >= deadline {
                    return Claim::Alone;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Err(std::fs::TryLockError::Error(_)) => Claim::Alone,
    }
}

/// `target` as the primary must see it: a relative file path is resolved
/// here, since the primary runs in another folder.
pub fn portable_target(target: &str) -> String {
    if target.contains("://") {
        return target.to_string();
    }
    std::path::absolute(target)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| target.to_string())
}

fn listen(dir: &Path, lock: File) -> std::io::Result<Inbox> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|error| std::io::Error::other(error.to_string()))?;
    let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    // Written beside the lock, then renamed, so a reader never sees half.
    let partial = dir.join(format!("{ADDRESS_FILE}.{}", std::process::id()));
    std::fs::write(&partial, format!("{port}\n{token}\n"))?;
    std::fs::rename(&partial, dir.join(ADDRESS_FILE))?;

    let (sender, targets) = mpsc::channel();
    let waker: Arc<OnceLock<Waker>> = Arc::new(OnceLock::new());
    let wake = waker.clone();
    std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Some(target) = receive(stream, &token) {
                    if sender.send(target).is_err() {
                        break;
                    }
                    if let Some(wake) = wake.get() {
                        wake();
                    }
                }
            }
        })?;
    Ok(Inbox {
        targets,
        waker,
        _lock: lock,
    })
}

/// Read one hand-over: the token line, then the target line. Anything else
/// (a wrong token, an oversized or unfinished message) is dropped.
fn receive(stream: TcpStream, token: &str) -> Option<String> {
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let mut reader = BufReader::new((&stream).take(MAX_TARGET));
    let mut given = String::new();
    reader.read_line(&mut given).ok()?;
    if given.trim_end_matches(['\r', '\n']) != token {
        return None;
    }
    let mut target = String::new();
    reader.read_line(&mut target).ok()?;
    if !target.ends_with('\n') {
        return None;
    }
    (&stream).write_all(b"ok\n").ok()?;
    Some(target.trim_end_matches(['\r', '\n']).to_string())
}

fn address(dir: &Path) -> Option<(u16, String)> {
    let text = std::fs::read_to_string(dir.join(ADDRESS_FILE)).ok()?;
    let mut lines = text.lines();
    let port = lines.next()?.trim().parse().ok()?;
    let token = lines.next()?.trim().to_string();
    (!token.is_empty()).then_some((port, token))
}

/// Give `target` to the primary and wait for it to accept.
fn hand_over(dir: &Path, target: &str) -> Result<(), String> {
    if target.contains(['\r', '\n']) {
        return Err("a target cannot span lines".into());
    }
    let (port, token) = address(dir).ok_or("no primary address")?;
    let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream =
        TcpStream::connect_timeout(&primary, IO_TIMEOUT).map_err(|error| error.to_string())?;
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok();
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok();
    stream
        .write_all(format!("{token}\n{target}\n").as_bytes())
        .map_err(|error| error.to_string())?;
    let mut answer = [0u8; 3];
    stream
        .read_exact(&mut answer)
        .map_err(|error| error.to_string())?;
    (&answer == b"ok\n")
        .then_some(())
        .ok_or_else(|| "the primary did not accept the target".into())
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("optivnc_instance_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn next(inbox: &Inbox) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(target) = inbox.try_next() {
                return Some(target);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    #[test]
    fn a_later_copy_hands_its_target_to_the_first() {
        let dir = folder("handover");
        let Claim::Primary(inbox) = claim(&dir, "") else {
            panic!("the first copy is the primary");
        };
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = woken.clone();
        inbox.set_waker(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        assert!(matches!(claim(&dir, "sftp://user@host:40001/backup"), Claim::HandedOver));
        assert_eq!(next(&inbox).as_deref(), Some("sftp://user@host:40001/backup"));
        // No target: only asks for the window.
        assert!(matches!(claim(&dir, ""), Claim::HandedOver));
        assert_eq!(next(&inbox).as_deref(), Some(""));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_lock_is_free_again_once_the_primary_is_gone() {
        let dir = folder("release");
        let first = claim(&dir, "");
        assert!(matches!(first, Claim::Primary(_)));
        drop(first);
        assert!(matches!(claim(&dir, "vnc://host"), Claim::Primary(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_token_or_a_broken_message_is_ignored() {
        let dir = folder("token");
        let Claim::Primary(inbox) = claim(&dir, "") else {
            panic!("primary");
        };
        let (port, token) = address(&dir).unwrap();
        let send = |text: String| {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            let mut answer = String::new();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let _ = stream.read_to_string(&mut answer);
            answer
        };
        assert_eq!(send("guess\nvnc://evil\n".into()), "");
        assert_eq!(send(format!("{token}\nvnc://cut-off")), "");
        assert!(hand_over(&dir, "vnc://two\nlines").is_err());
        assert_eq!(send(format!("{token}\nvnc://good\n")), "ok\n");
        assert_eq!(next(&inbox).as_deref(), Some("vnc://good"));
        assert_eq!(inbox.try_next(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_stay_as_they_are_and_file_paths_become_absolute() {
        assert_eq!(portable_target("sftp://user@host/x"), "sftp://user@host/x");
        assert!(Path::new(&portable_target("device.vnc")).is_absolute());
    }
}
