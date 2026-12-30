//! Keeps a good copy of the settings file.
//!
//! The window library writes `app.ron` in place and starts with empty
//! settings when it cannot read it, so a crash or power cut during a save
//! would cost every saved server.

use std::collections::HashMap;
use std::io::{ErrorKind, Write as _};
use std::path::Path;
use std::time::Duration;

const FILE: &str = "app.ron";
const GOOD_COPY: &str = "app.ron.bak";
const DAMAGED: &str = "app.ron.damaged";

/// Whether the window library will be able to read this.
fn usable(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .is_ok_and(|text| ron::from_str::<HashMap<String, String>>(text).is_ok())
}

/// Replace `path` in one step, so that it is never half written.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let partial = path.with_extension(format!("{}.part", std::process::id()));
    let mut file = std::fs::File::create(&partial)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let done = written.and_then(|()| std::fs::rename(&partial, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    done
}

/// Copy the settings file, if it is whole. Best effort.
pub(crate) fn back_up(folder: &Path) {
    let Ok(bytes) = std::fs::read(folder.join(FILE)) else {
        return;
    };
    let copy = folder.join(GOOD_COPY);
    if !usable(&bytes) || std::fs::read(&copy).is_ok_and(|old| old == bytes) {
        return;
    }
    if let Err(error) = write_whole(&copy, &bytes) {
        tracing::warn!("could not back up the settings: {error}");
    }
}

/// Before the settings are loaded: put the good copy back when the file is
/// damaged. Returns what to tell the user, if anything.
pub(crate) fn repair(folder: &Path) -> Option<String> {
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
            Err(error) => {
                return Some(format!("The settings in {} cannot be read: {error}", path.display()));
            }
        }
        tries += 1;
    };
    let kept = folder.join(DAMAGED);
    let kept = match write_whole(&kept, &damaged) {
        Ok(()) => format!("The damaged file is kept as {}.", kept.display()),
        Err(error) => format!("The damaged file could not be kept: {error}."),
    };
    let restored = std::fs::read(folder.join(GOOD_COPY))
        .ok()
        .filter(|bytes| usable(bytes))
        .is_some_and(|bytes| write_whole(&path, &bytes).is_ok());
    Some(if restored {
        format!("The settings file was damaged. An earlier copy was put back; the last changes may be missing. {kept}")
    } else {
        format!("The settings file was damaged and there is no good copy, so OptiVNC starts with empty settings. {kept}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"{"hosts": "old"}"#;
    const NEW: &str = r#"{"hosts": "new"}"#;

    fn read(folder: &Path, name: &str) -> Option<String> {
        std::fs::read_to_string(folder.join(name)).ok()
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
