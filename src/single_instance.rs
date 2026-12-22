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
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const LOCK_FILE: &str = "instance.lock";
const ADDRESS_FILE: &str = "instance.addr";
/// Longest target accepted, in bytes (a path or a link).
const MAX_TARGET: u64 = 32 * 1024;
/// How long a later copy waits for a primary that is still starting.
const HANDOVER_WAIT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// Hand-overs read at once; more than this are dropped, not queued.
const MAX_CLIENTS: usize = 8;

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
    // The process id lets a later copy allow this one to the foreground.
    let pid = std::process::id();
    write_private(&partial, &format!("{port}\n{token}\n{pid}\n"))?;
    std::fs::rename(&partial, dir.join(ADDRESS_FILE))?;

    let (sender, targets) = mpsc::channel();
    let waker: Arc<OnceLock<Waker>> = Arc::new(OnceLock::new());
    let wake = waker.clone();
    std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            let token: Arc<str> = token.into();
            let busy = Arc::new(AtomicUsize::new(0));
            for stream in listener.incoming().flatten() {
                // Each hand-over is read on its own thread, so a client that
                // sends nothing (or sends slowly) holds up no other one.
                if busy.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
                    busy.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let (token, sender, wake, done) =
                    (token.clone(), sender.clone(), wake.clone(), busy.clone());
                let reader = std::thread::Builder::new()
                    .name("single-instance-client".into())
                    .spawn(move || {
                        if let Some(target) = receive(stream, &token) {
                            if sender.send(target).is_ok() {
                                if let Some(wake) = wake.get() {
                                    wake();
                                }
                            }
                        }
                        done.fetch_sub(1, Ordering::SeqCst);
                    });
                if reader.is_err() {
                    busy.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })?;
    Ok(Inbox {
        targets,
        waker,
        _lock: lock,
    })
}

/// Write `text` to a new file at `path` that only this user can read: the
/// token in it is what lets a process hand a target to the primary.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    // A file left by an earlier process with this id may be readable by
    // others: the mode below only applies to a file created here.
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// Read one hand-over: the token line, then the target line. Anything else
/// (a wrong token, an oversized or unfinished message, one not complete
/// within [`IO_TIMEOUT`] in all) is dropped.
fn receive(mut stream: TcpStream, token: &str) -> Option<String> {
    let deadline = Instant::now() + IO_TIMEOUT;
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let mut message = Vec::new();
    let mut chunk = [0u8; 1024];
    // Two lines: the token, then the target.
    while message.iter().filter(|&&byte| byte == b'\n').count() < 2 {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() || message.len() as u64 >= MAX_TARGET {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(count) => message.extend_from_slice(&chunk[..count]),
        }
    }
    // The last read may have taken the message past the limit.
    if message.len() as u64 > MAX_TARGET {
        return None;
    }
    let message = String::from_utf8(message).ok()?;
    let (given, rest) = message.split_once('\n')?;
    if given.trim_end_matches('\r') != token {
        return None;
    }
    let (target, _) = rest.split_once('\n')?;
    stream.write_all(b"ok\n").ok()?;
    Some(target.trim_end_matches('\r').to_string())
}

/// The primary's port, token and (when it wrote one) process id.
fn address(dir: &Path) -> Option<(u16, String, Option<u32>)> {
    let text = std::fs::read_to_string(dir.join(ADDRESS_FILE)).ok()?;
    let mut lines = text.lines();
    let port = lines.next()?.trim().parse().ok()?;
    let token = lines.next()?.trim().to_string();
    let pid = lines.next().and_then(|line| line.trim().parse().ok());
    (!token.is_empty()).then_some((port, token, pid))
}

/// Let the primary bring its window to the front when it takes the target.
///
/// Windows only lets the process the user just started take the foreground;
/// the primary has been running in the background, so its request to come
/// forward would just flash its taskbar button. This copy, started by the
/// user, passes that right on before it exits.
#[cfg(windows)]
fn allow_to_front(pid: Option<u32>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // A primary from an older build wrote no id: allow whichever process
    // asks next, which is the primary acting on this hand-over.
    // SAFETY: plain call; failure only means the window stays behind.
    unsafe { AllowSetForegroundWindow(pid.unwrap_or(ASFW_ANY)) };
}

#[cfg(not(windows))]
fn allow_to_front(_pid: Option<u32>) {}

/// Give `target` to the primary and wait for it to accept.
fn hand_over(dir: &Path, target: &str) -> Result<(), String> {
    if target.contains(['\r', '\n']) {
        return Err("a target cannot span lines".into());
    }
    let (port, token, pid) = address(dir).ok_or("no primary address")?;
    allow_to_front(pid);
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
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        inbox.set_waker(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        assert!(matches!(claim(&dir, "sftp://user@host:40001/backup"), Claim::HandedOver));
        assert_eq!(next(&inbox).as_deref(), Some("sftp://user@host:40001/backup"));
        // No target: only asks for the window.
        assert!(matches!(claim(&dir, ""), Claim::HandedOver));
        assert_eq!(next(&inbox).as_deref(), Some(""));
        // The waker runs after the target is queued: wait for it.
        let deadline = Instant::now() + Duration::from_secs(5);
        while woken.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(woken.load(Ordering::SeqCst), 2);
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
        let (port, token, _) = address(&dir).unwrap();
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
        // Complete, but longer than allowed however it is split into reads;
        // one that just fits is taken.
        let fill = |total: u64| "x".repeat(total as usize - token.len() - 2);
        assert_eq!(send(format!("{token}\n{}\n", fill(MAX_TARGET + 1))), "");
        assert_eq!(send(format!("{token}\n{}\n", fill(MAX_TARGET + 500))), "");
        assert_eq!(send(format!("{token}\n{}\n", fill(MAX_TARGET))), "ok\n");
        assert_eq!(next(&inbox), Some(fill(MAX_TARGET)));
        assert_eq!(send(format!("{token}\nvnc://good\n")), "ok\n");
        assert_eq!(next(&inbox).as_deref(), Some("vnc://good"));
        assert_eq!(inbox.try_next(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_silent_client_is_dropped_and_holds_up_no_other() {
        let dir = folder("slow");
        let Claim::Primary(inbox) = claim(&dir, "") else {
            panic!("primary");
        };
        let (port, token, _) = address(&dir).unwrap();
        // Sends half the token, then nothing.
        let mut slow = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        slow.write_all(&token.as_bytes()[..4]).unwrap();
        let started = Instant::now();
        assert!(hand_over(&dir, "vnc://prompt").is_ok());
        assert_eq!(next(&inbox).as_deref(), Some("vnc://prompt"));
        assert!(started.elapsed() < IO_TIMEOUT, "the slow client was waited for");
        // The slow one is closed once its time is up, whatever it sent.
        slow.set_read_timeout(Some(IO_TIMEOUT * 3)).unwrap();
        let mut answer = String::new();
        assert_eq!(slow.read_to_string(&mut answer).ok(), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_the_token() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("private");
        let _primary = claim(&dir, "");
        let mode = std::fs::metadata(dir.join(ADDRESS_FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "mode {mode:o}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_stay_as_they_are_and_file_paths_become_absolute() {
        assert_eq!(portable_target("sftp://user@host/x"), "sftp://user@host/x");
        assert!(Path::new(&portable_target("device.vnc")).is_absolute());
    }
}
