//! Keeps a good copy of the settings file.
//!
//! The window library writes `app.ron` in place and starts with empty
//! settings when it cannot read it, so a crash or power cut during a save
//! would cost every saved server.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FILE: &str = "app.ron";
const GOOD_COPY: &str = "app.ron.bak";
const DAMAGED: &str = "app.ron.damaged";

/// Good copies that could not be set aside yet: not to be replaced.
static TO_SET_ASIDE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// The same in the settings that were saved meanwhile, for the next start.
const TO_SET_ASIDE_KEY: &str = "good_copy_to_set_aside";

/// What the window library will read from this, if it can.
fn parse(bytes: &[u8]) -> Option<HashMap<String, String>> {
    ron::from_str(std::str::from_utf8(bytes).ok()?).ok()
}

fn usable(bytes: &[u8]) -> bool {
    parse(bytes).is_some()
}

/// Replace `path` in one step, so that it is never half written: through a
/// draft beside it that only this call uses, removed when it fails. A file
/// that others may not read stays that way.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (draft, mut file) = new_draft(path)?;
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(path) {
        // Else it stays private.
        let _ = file.set_permissions(old.permissions());
    }
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let done = written.and_then(|()| std::fs::rename(&draft, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    done
}

/// [`write_whole`] for a file the user chose, with what writing into it does:
/// a link stays and the file it leads to is changed or made, and a read-only
/// file is refused.
pub(crate) fn overwrite(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    match path.canonicalize() {
        Ok(path) => {
            File::options().write(true).open(&path)?;
            write_whole(&path, bytes)
        }
        // There is nothing to lose behind a link that leads to no file.
        Err(_) if path.is_symlink() => std::fs::write(path, bytes),
        Err(_) => write_whole(path, bytes),
    }
}

/// A new file next to `path`, never one that was there. It is private when it
/// is to replace a file, which may be private too.
fn new_draft(path: &Path) -> std::io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.subsec_nanos());
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if !std::fs::metadata(path).is_err_and(|error| error.kind() == ErrorKind::NotFound) {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    loop {
        // A short name of its own: one made from the file's could be longer
        // than the filesystem allows.
        let draft = path.with_file_name(format!(
            ".optivnc.{}-{}-{nanos}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match options.open(&draft) {
            Ok(file) => return Ok((draft, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Before new settings are written: copy the ones there are.
pub(crate) fn before_save(folder: &Path, storage: &mut dyn eframe::Storage) {
    if back_up(folder) {
        storage.set_string(TO_SET_ASIDE_KEY, "true".into());
    } else if storage.get_string(TO_SET_ASIDE_KEY).is_some() {
        // Removing makes eframe write the file, even when nothing was there.
        storage.remove_string(TO_SET_ASIDE_KEY);
    }
}

/// Copy the settings file, if it is whole. Best effort. Returns whether an
/// older good copy is still in the way, to be set aside first.
fn back_up(folder: &Path) -> bool {
    let copy = folder.join(GOOD_COPY);
    let mut bytes = std::fs::read(folder.join(FILE)).unwrap_or_default();
    let mut settings = parse(&bytes);
    let mut waiting = TO_SET_ASIDE.lock().unwrap().contains(&copy);
    if let Some(settings) = &mut settings
        && settings.remove(TO_SET_ASIDE_KEY).is_some()
    {
        waiting = true;
        // The copy does not say so: it is what is compared below.
        bytes = ron::to_string(&BTreeMap::from_iter(settings)).unwrap_or_default().into();
    }
    let same = settings.is_some() && std::fs::read(&copy).is_ok_and(|old| old == bytes);
    if waiting && !same && let Err(error) = set_aside(&copy) {
        tracing::warn!("no backup of the settings, to keep the older one: {error}");
        return true;
    }
    if settings.is_none() || same {
        return false;
    }
    if let Err(error) = write_whole(&copy, &bytes) {
        tracing::warn!("could not back up the settings: {error}");
    }
    false
}

/// Before the settings are loaded: put the good copy back when the file is
/// damaged. Returns what to tell the user, if anything.
pub(crate) fn repair(folder: &Path) -> Option<String> {
    repair_with(folder, write_whole)
}

fn repair_with(
    folder: &Path,
    write: impl Fn(&Path, &[u8]) -> std::io::Result<()>,
) -> Option<String> {
    let path = folder.join(FILE);
    let mut tries = 0;
    let damaged = loop {
        match std::fs::read(&path) {
            Ok(bytes) if usable(&bytes) => {
                back_up(folder);
                return None;
            }
            // Another copy of the program may be writing it just now.
            Ok(_) if tries < 5 => std::thread::sleep(Duration::from_millis(100)),
            Ok(bytes) => break bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            Err(_) if tries < 5 => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => {
                // Once it can be read again, the empty settings are saved.
                let note = format!("The settings in {} cannot be read: {error}.", path.display());
                let copy = folder.join(GOOD_COPY);
                return Some(match std::fs::read(&copy) {
                    Ok(bytes) if usable(&bytes) => {
                        format!("{note} The last good copy is {}.", keep(&copy))
                    }
                    Err(error) if error.kind() != ErrorKind::NotFound => {
                        format!("{note} {}", keep_unread(&copy, &error))
                    }
                    _ => note,
                });
            }
        }
        tries += 1;
    };
    let kept = folder.join(DAMAGED);
    let kept = match write(&kept, &damaged) {
        Ok(()) => format!("The damaged file is kept as {}.", kept.display()),
        Err(error) => format!("The damaged file could not be kept: {error}."),
    };
    let copy = folder.join(GOOD_COPY);
    let good = match std::fs::read(&copy) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            return Some(format!(
                "The settings file was damaged, so OptiVNC starts with empty settings. {} {kept}",
                keep_unread(&copy, &error)
            ));
        }
        read => read.ok().filter(|bytes| usable(bytes)),
    };
    Some(match good.map(|bytes| write(&path, &bytes)) {
        Some(Ok(())) => format!(
            "The settings file was damaged. An earlier copy was put back; the last changes may be missing. {kept}"
        ),
        Some(Err(error)) => format!(
            "The settings file was damaged and the good copy could not be put back ({error}), so \
             OptiVNC starts with empty settings. The good copy is {}. {kept}",
            keep(&copy)
        ),
        None => format!(
            "The settings file was damaged and there is no good copy, so OptiVNC starts with empty settings. {kept}"
        ),
    })
}

/// Keep the good copy when the settings start empty. Returns where it is.
fn keep(copy: &Path) -> String {
    match set_aside(copy) {
        Ok(path) => path.display().to_string(),
        Err(error) => format!(
            "{}, to be renamed to {FILE}.good-… once that is possible ({error})",
            copy.display()
        ),
    }
}

/// [`keep`] a copy that cannot be read now and may be good. Returns a
/// sentence about it.
fn keep_unread(copy: &Path, error: &std::io::Error) -> String {
    format!("The good copy cannot be read either ({error}). It is {}.", keep(copy))
}

/// Rename the good copy, so that a backup of the empty settings does not
/// replace it. When that fails, [`back_up`] tries again first.
fn set_aside(copy: &Path) -> std::io::Result<PathBuf> {
    let mut n = 1;
    let path = loop {
        let path = copy.with_file_name(format!("{FILE}.good-{n}"));
        if !path.exists() {
            break path;
        }
        n += 1;
    };
    let done = match std::fs::rename(copy, &path) {
        // Nothing left to keep.
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        done => done,
    };
    let mut waiting = TO_SET_ASIDE.lock().unwrap();
    waiting.retain(|other| other != copy);
    if done.is_err() {
        waiting.push(copy.to_path_buf());
    }
    done.map(|()| path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const OLD: &str = r#"{"hosts": "old"}"#;
    const NEW: &str = r#"{"hosts": "new"}"#;

    fn read(folder: &Path, name: &str) -> Option<String> {
        std::fs::read_to_string(folder.join(name)).ok()
    }

    /// Two writes at once, or a name as long as the filesystem allows.
    #[test]
    fn each_write_has_a_short_named_draft_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}.toml", "r".repeat(250)));
        let write = |text: String| {
            for _ in 0..50 {
                write_whole(&path, text.as_bytes()).unwrap();
            }
        };
        std::thread::scope(|scope| {
            scope.spawn(|| write("a".repeat(5000)));
            scope.spawn(|| write("b".repeat(9000)));
        });
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text == "a".repeat(5000) || text == "b".repeat(9000));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// A folder cannot be replaced by a file.
    #[test]
    fn a_write_that_fails_leaves_no_draft_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::create_dir_all(path.join("in_the_way")).unwrap();
        assert!(write_whole(&path, b"{}").is_err());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(left, [path]);
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_stays_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, OLD).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_whole(&path, NEW.as_bytes()).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn the_draft_of_an_existing_file_is_private_from_the_start() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |file: &File| file.metadata().unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let usual = mode(&File::create(dir.path().join("other")).unwrap());
        assert_eq!(mode(&new_draft(&path).unwrap().1), usual, "a new file");
        std::fs::write(&path, OLD).unwrap();
        assert_eq!(mode(&new_draft(&path).unwrap().1), 0o600);
        // The file itself keeps the mode it has.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        write_whole(&path, NEW.as_bytes()).unwrap();
        assert_eq!(mode(&File::open(&path).unwrap()), 0o640);
    }

    #[test]
    fn a_damaged_settings_file_is_replaced_by_the_last_good_copy() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        assert_eq!(repair(folder), None, "nothing saved yet");
        std::fs::write(folder.join(FILE), OLD).unwrap();
        assert_eq!(repair(folder), None);
        std::fs::write(folder.join(FILE), NEW).unwrap();
        back_up(folder);
        for damaged in [&NEW[..9], ""] {
            std::fs::write(folder.join(FILE), damaged).unwrap();
            back_up(folder);
            let note = repair(folder).unwrap();
            assert!(note.contains("put back"), "{note}");
            assert_eq!(read(folder, FILE).as_deref(), Some(NEW));
            assert_eq!(read(folder, DAMAGED).as_deref(), Some(damaged));
        }
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 3, "no other files left");
    }

    #[test]
    fn the_good_copy_is_not_lost_when_the_settings_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        std::fs::write(folder.join(FILE), OLD).unwrap();
        back_up(folder);
        // A folder in its place cannot be read as a file.
        std::fs::remove_file(folder.join(FILE)).unwrap();
        std::fs::create_dir(folder.join(FILE)).unwrap();
        let note = repair(folder).unwrap();
        assert!(note.contains("cannot be read") && note.contains("good-1"), "{note}");
        // It can be again: the empty settings are saved, and backed up.
        std::fs::remove_dir(folder.join(FILE)).unwrap();
        std::fs::write(folder.join(FILE), "{}").unwrap();
        back_up(folder);
        assert_eq!(read(folder, "app.ron.good-1").as_deref(), Some(OLD));
    }

    #[test]
    fn a_good_copy_that_cannot_be_put_back_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        std::fs::write(folder.join(FILE), OLD).unwrap();
        back_up(folder);
        std::fs::write(folder.join(FILE), "").unwrap();
        let note = repair_with(folder, |path, bytes| {
            if path.ends_with(FILE) { Err(ErrorKind::StorageFull.into()) } else { write_whole(path, bytes) }
        })
        .unwrap();
        assert!(note.contains("could not be put back") && note.contains("good-1"), "{note}");
        // The empty settings are saved, and backed up.
        std::fs::write(folder.join(FILE), "{}").unwrap();
        back_up(folder);
        assert_eq!(read(folder, GOOD_COPY).as_deref(), Some("{}"));
        assert_eq!(read(folder, "app.ron.good-1").as_deref(), Some(OLD));
    }

    #[test]
    fn many_older_good_copies_do_not_cost_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        std::fs::write(folder.join(GOOD_COPY), OLD).unwrap();
        for n in 1..100 {
            std::fs::write(folder.join(format!("{FILE}.good-{n}")), "{}").unwrap();
        }
        std::fs::create_dir(folder.join(FILE)).unwrap();
        let note = repair(folder).unwrap();
        assert!(note.contains("good-100"), "{note}");
        assert_eq!(read(folder, "app.ron.good-100").as_deref(), Some(OLD));
    }

    #[cfg(unix)]
    #[test]
    fn a_good_copy_that_cannot_be_renamed_yet_is_not_lost() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let allow = |mode| {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        std::fs::write(folder.join(GOOD_COPY), OLD).unwrap();
        std::fs::create_dir(folder.join(FILE)).unwrap();
        // Nothing in the folder can be renamed (unless root runs this).
        allow(0o555);
        let note = repair(folder);
        allow(0o755);
        assert!(note.unwrap().contains("good-"));
        // The empty settings are saved, and backed up.
        std::fs::remove_dir(folder.join(FILE)).unwrap();
        std::fs::write(folder.join(FILE), "{}").unwrap();
        back_up(folder);
        assert_eq!(read(folder, "app.ron.good-1").as_deref(), Some(OLD));
        assert_eq!(read(folder, GOOD_COPY).as_deref(), Some("{}"));
        // From then on backups go as usual.
        std::fs::write(folder.join(FILE), NEW).unwrap();
        back_up(folder);
        assert_eq!(read(folder, GOOD_COPY).as_deref(), Some(NEW));
        assert!(!folder.join("app.ron.good-2").exists());
    }

    /// Settings in memory, and how often something was removed from them:
    /// the window library then writes its file, even if nothing was there.
    #[derive(Default)]
    pub(crate) struct Memory(pub(crate) HashMap<String, String>, usize);

    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
            self.1 += 1;
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn a_save_without_changes_does_not_write_the_file_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut storage = Memory::default();
        before_save(dir.path(), &mut storage);
        assert_eq!(storage.1, 0, "nothing was there to remove");
        storage.0.insert(TO_SET_ASIDE_KEY.into(), "true".into());
        before_save(dir.path(), &mut storage);
        assert!(!storage.0.contains_key(TO_SET_ASIDE_KEY));
    }

    /// Closed before the good copy could be renamed: the next start knows.
    #[cfg(unix)]
    #[test]
    fn a_good_copy_is_still_kept_after_a_restart() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let allow = |mode| {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        // Root could put the copy back.
        let root = std::fs::metadata("/proc/self").is_ok_and(|me| {
            std::os::unix::fs::MetadataExt::uid(&me) == 0
        });
        if root {
            return;
        }
        let mut storage = Memory::default();
        storage.0.insert("a".into(), "1".into());
        storage.0.insert("b".into(), "2".into());
        let mut save = || {
            before_save(folder, &mut storage);
            let text = ron::to_string(&storage.0).unwrap();
            std::fs::write(folder.join(FILE), text).unwrap();
        };
        std::fs::write(folder.join(GOOD_COPY), OLD).unwrap();
        std::fs::write(folder.join(FILE), "").unwrap();
        // Files can be written, but none made or renamed (unless by root).
        allow(0o555);
        let note = repair(folder);
        save();
        allow(0o755);
        assert!(note.is_some());
        // Another run of the program.
        TO_SET_ASIDE.lock().unwrap().retain(|copy| !copy.starts_with(folder));
        assert_eq!(repair(folder), None);
        save();
        save();
        save();
        assert_eq!(read(folder, "app.ron.good-1").as_deref(), Some(OLD));
        // Only once.
        assert!(!folder.join("app.ron.good-2").exists());
        assert!(!read(folder, FILE).unwrap().contains(TO_SET_ASIDE_KEY));
    }

    #[test]
    fn a_good_copy_that_cannot_be_read_now_is_not_lost() {
        for damaged in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path();
            // A folder in its place cannot be read as a file.
            std::fs::create_dir(folder.join(GOOD_COPY)).unwrap();
            if damaged {
                std::fs::write(folder.join(FILE), "").unwrap();
            } else {
                std::fs::create_dir(folder.join(FILE)).unwrap();
            }
            let note = repair(folder).unwrap();
            assert!(note.contains("good-1") && !note.contains("no good copy"), "{note}");
            assert!(folder.join("app.ron.good-1").is_dir());
            assert!(!folder.join(GOOD_COPY).exists());
        }
    }

    #[test]
    fn a_damaged_settings_file_without_a_copy_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), b"{\"hosts\": \"\xff").unwrap();
        let note = repair(dir.path()).unwrap();
        assert!(note.contains("empty settings"), "{note}");
        assert_eq!(std::fs::read(dir.path().join(DAMAGED)).unwrap(), b"{\"hosts\": \"\xff");
    }

    /// What is written while another copy of the program starts is waited for.
    #[test]
    fn a_settings_file_that_is_being_written_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, OLD).unwrap();
        back_up(dir.path());
        std::fs::write(&path, "").unwrap();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            std::fs::write(&path, NEW).unwrap();
        });
        assert_eq!(repair(dir.path()), None);
        writer.join().unwrap();
        assert_eq!(read(dir.path(), FILE).as_deref(), Some(NEW));
    }
}
