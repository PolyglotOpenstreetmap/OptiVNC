//! Parse `.vnc` configuration files (INI-like format used by TigerVNC,
//! TightVNC, RealVNC, and others) and register Windows file associations.

use std::path::Path;

use des::Des;
use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};

// ── Public types ──────────────────────────────────────────────────────────────

/// Connection settings extracted from a `.vnc` file.
#[derive(Debug, Clone)]
pub struct VncFileConfig {
    pub host: String,
    pub port: u16,
    /// Decrypted plaintext password.  `None` means we could not decrypt it
    /// (unsupported obfuscation) — the password field will be left empty so
    /// the user can type it manually.
    pub password: Option<String>,
}

// ── Parsing ───────────────────────────────────────────────────────────────────

/// The text of one line of a `.vnc` file, without a byte order mark.
fn line_text(line: &[u8]) -> String {
    String::from_utf8_lossy(line).trim_start_matches('\u{feff}').trim().to_string()
}

/// The lines of a `.vnc` file, each with whether it is about the connection:
/// in the `[connection]` section, or anywhere when there is no such section.
fn lines(content: &[u8]) -> impl Iterator<Item = (&[u8], bool)> {
    let header = |line: &[u8]| Some(line_text(line)).filter(|text| text.starts_with('['));
    let is_connection = |text: String| text.eq_ignore_ascii_case("[connection]");
    let lines = content.split_inclusive(|byte| *byte == b'\n');
    let mut inside = !lines.clone().filter_map(header).any(is_connection);
    let sections = !inside;
    lines.map(move |line| {
        if sections && let Some(text) = header(line) {
            inside = is_connection(text);
        }
        (line, inside)
    })
}

/// Parse the textual content of a `.vnc` configuration file.
/// Returns `None` when no `Host=` entry is found.
pub fn parse_vnc_file(content: &str) -> Option<VncFileConfig> {
    let mut host = String::new();
    let mut port: u16 = 5900;
    let mut password: Option<String> = None;

    for (line, about_connection) in lines(content.as_bytes()) {
        let line = line_text(line);
        // Skip section headers and other sections
        if line.starts_with('[') || !about_connection {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());

        // TightVNC and UltraVNC write the keys in lower case.
        match k.to_ascii_lowercase().as_str() {
            "host" => {
                // The host field may already embed the port: "hostname:5900".
                // Some exporters emit a bare
                // trailing colon with no port digits ("192.0.2.1:") to mean
                // "use the default" — still strip it from the host, just
                // don't touch `port` when there's nothing valid after it.
                let (h, p) = split_host_port(v);
                host = h;
                if let Some(p) = p {
                    port = p;
                }
            }
            "port" => {
                if let Ok(p) = v.parse::<u16>() {
                    port = p;
                }
            }
            "password" => {
                if !v.is_empty() {
                    password = decrypt_vnc_password(v);
                }
            }
            _ => {}
        }
    }

    if host.is_empty() {
        return None;
    }
    Some(VncFileConfig {
        host,
        port,
        password,
    })
}

/// Read the `.vnc` file at `path`. `Err` says why it cannot be used.
pub fn read_vnc_file(path: &Path) -> Result<VncFileConfig, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    // Viewers on Windows write the code page of the computer.
    parse_vnc_file(&String::from_utf8_lossy(&bytes)).ok_or_else(|| format!("{} is not a .vnc file", path.display()))
}

/// Split a `Host=` value into host and optional port.
///
/// Handles `name`, `name:port`, `name::port`, a trailing bare colon (`name:`), a bracketed
/// IPv6 literal with or without port (`[::1]`, `[::1]:5900`), and a bare IPv6
/// literal (`fe80::1`), whose colons are part of the address — never a port.
fn split_host_port(v: &str) -> (String, Option<u16>) {
    if let Some(rest) = v.strip_prefix('[') {
        if let Some((addr, tail)) = rest.split_once(']') {
            let port = tail.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
            return (addr.to_string(), port);
        }
    }
    if let Some((name, port)) = v.split_once("::") {
        if !name.is_empty() && v.parse::<std::net::Ipv6Addr>().is_err() {
            if let Ok(port) = port.parse::<u16>() {
                return (name.to_string(), Some(port));
            }
        }
    }
    match v.matches(':').count() {
        0 => (v.to_string(), None),
        1 => {
            let (h, p) = v.split_once(':').unwrap_or((v, ""));
            (h.to_string(), p.parse::<u16>().ok())
        }
        _ => (v.to_string(), None),
    }
}

/// The password for a server opened from a file: the file's, or else the one
/// `stored` for that server. The format holds only the first 8 bytes of a
/// password; when that is what the file has, the stored one is meant.
pub fn password_to_use(file: Option<String>, stored: String) -> String {
    match file {
        Some(start) if start.len() == 8 && stored.starts_with(&start) => stored,
        Some(password) => password,
        None => stored,
    }
}

// ── Writing ───────────────────────────────────────────────────────────────────

/// Serialize a `.vnc` config file body for `host`/`port`/`password`, in the
/// same format `parse_vnc_file` reads back (industry-standard TigerVNC /
/// TightVNC viewer format — the password obfuscation is a well-known fixed
/// key, not a secret, so the file is portable to other compatible viewers).
pub fn write_vnc_file(host: &str, port: u16, password: Option<&str>) -> String {
    let mut out = format!("[connection]\nHost={host}\nPort={port}\n");
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        out.push_str(&format!("Password={}\n", encrypt_vnc_password(pw)));
    }
    out
}

/// Change the `.vnc` file at `path` to `host`/`port`/`password`, and leave
/// everything else in it as it is.
pub fn update_vnc_file(
    path: &Path,
    host: &str,
    port: u16,
    password: Option<&str>,
) -> Result<(), String> {
    let host = crate::hosts::bare(host);
    let old = match std::fs::read(path) {
        Ok(old) => old,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return std::fs::write(path, write_vnc_file(host, port, password))
                .map_err(|error| error.to_string());
        }
        Err(error) => return Err(error.to_string()),
    };
    if parse_vnc_file(&String::from_utf8_lossy(&old)).is_none() {
        return Err(format!("{} is no longer a .vnc file", path.display()));
    }
    crate::settings_file::overwrite(path, &updated_content(&old, host, port, password))
        .map_err(|error| error.to_string())
}

fn updated_content(old: &[u8], host: &str, port: u16, password: Option<&str>) -> Vec<u8> {
    let port_text = port.to_string();
    let password = password.filter(|pw| !pw.is_empty()).map(encrypt_vnc_password);
    let mut missing =
        vec![("Host", Some(host)), ("Port", Some(&port_text)), ("Password", password.as_deref())];
    let wanted = missing.clone();
    let line_end = if old.windows(2).any(|pair| pair == b"\r\n") { "\r\n" } else { "\n" };
    let mut new = Vec::new();
    // Where a missing line goes: after the last of these, or the header.
    let mut place = 0;
    for (line, about_connection) in lines(old) {
        let text = line_text(line);
        if !about_connection || text.starts_with('[') {
            new.extend_from_slice(line);
            if about_connection && text.eq_ignore_ascii_case("[connection]") {
                place = new.len();
            }
            continue;
        }
        let setting = text.split_once('=').and_then(|(key, value)| {
            let (name, wanted) =
                wanted.iter().find(|(name, _)| name.eq_ignore_ascii_case(key.trim()))?;
            Some((*name, value.trim(), *wanted))
        });
        let Some((name, value, wanted)) = setting else {
            new.extend_from_slice(line);
            continue;
        };
        missing.retain(|(other, _)| *other != name);
        let Some(wanted) = wanted else { continue };
        let mut wanted = wanted.to_string();
        if name == "Host" {
            // The port may be with the host, where some viewers look for it.
            match split_host_port(value) {
                (old_host, None) if old_host == host => wanted = value.to_string(),
                (old_host, Some(old_port)) if old_host == host && old_port == port => {
                    wanted = value.to_string();
                }
                (_, Some(_)) if host.contains(':') => wanted = format!("[{host}]:{port}"),
                (_, Some(_)) => wanted = format!("{host}:{port}"),
                _ => {}
            }
        }
        if wanted == value {
            new.extend_from_slice(line);
        } else {
            let start = line.iter().position(|byte| *byte == b'=').map_or(0, |at| at + 1);
            let spaces = line[start..].iter().take_while(|byte| matches!(byte, b' ' | b'\t'));
            let start = start + spaces.count();
            let end = line.trim_ascii_end().len().max(start);
            new.extend_from_slice(&line[..start]);
            new.extend_from_slice(wanted.as_bytes());
            new.extend_from_slice(&line[end..]);
        }
        place = new.len();
    }
    let mut added: String = missing
        .iter()
        .filter_map(|(name, value)| Some(format!("{name}={}{line_end}", (*value)?)))
        .collect();
    if !added.is_empty() && place > 0 && new[place - 1] != b'\n' {
        added.insert_str(0, line_end);
    }
    new.splice(place..place, added.into_bytes());
    new
}

/// `host` with anything that isn't safe in a filename replaced by `_`.
fn filename_safe(host: &str) -> String {
    host.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Delete the `.vnc` files earlier "Open with" calls left in the temp
/// directory. They carry the (reversibly obfuscated) password, so they should
/// not accumulate; the external viewer reads its file as soon as it starts, so
/// anything older than ten minutes is no longer needed. Best effort.
#[cfg(target_os = "windows")]
fn remove_stale_temp_files() {
    const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with("optivnc_") && name.ends_with(".vnc")) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > MAX_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Write a `.vnc` file for `host`/`port` (embedding `password` when non-empty)
/// into the temp directory and open the Windows "Open with" chooser on it, so
/// the connection can be handed to a standalone VNC client (TightVNC, RealVNC,
/// UltraVNC, …) instead of an embedded viewer. Returns the file path.
///
/// The "Open with" dialog is used rather than a plain shell-open because this
/// exe may itself be the registered `.vnc` handler — the dialog lets the user
/// pick (and optionally default to) a different client.
#[cfg(target_os = "windows")]
pub fn open_with_external_viewer(host: &str, port: u16, password: &str) -> Result<String, String> {
    if host.trim().is_empty() {
        return Err("no host set".to_string());
    }
    let body = write_vnc_file(host, port, Some(password).filter(|p| !p.is_empty()));
    remove_stale_temp_files();
    let path = std::env::temp_dir().join(format!("optivnc_{}-{port}.vnc", filename_safe(host)));
    std::fs::write(&path, body).map_err(|e| format!("write {}: {e}", path.display()))?;
    std::process::Command::new("rundll32.exe")
        .arg("shell32.dll,OpenAs_RunDLL")
        .arg(&path)
        .spawn()
        .map_err(|e| format!("launch \"Open with\": {e}"))?;
    Ok(path.display().to_string())
}

// ── Password decryption ───────────────────────────────────────────────────────

/// Attempt to decrypt a TigerVNC / TightVNC stored password.
///
/// These viewers obfuscate the password with DES-ECB using a fixed key whose
/// bytes are bit-reversed before use — the same treatment that VNC
/// challenge-response auth applies to the user-supplied password.
///
/// Returns the plaintext password, or `None` if the hex is malformed or the
/// decrypted bytes are not valid UTF-8 printable text.
fn decrypt_vnc_password(hex: &str) -> Option<String> {
    // Stored value must be exactly 8 bytes (16 hex chars). Check ASCII too:
    // `len()` counts bytes, and slicing below at a non-character boundary
    // (e.g. a 16-byte value containing multi-byte characters) would panic.
    if hex.len() != 16 || !hex.is_ascii() {
        return None;
    }
    let mut encrypted = [0u8; 8];
    for i in 0..8 {
        encrypted[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }

    let cipher = vnc_des_cipher();
    let mut block = des::cipher::generic_array::GenericArray::from(encrypted);
    cipher.decrypt_block(&mut block);

    // Strip trailing null padding and verify printable ASCII
    let bytes: Vec<u8> = block.iter().copied().take_while(|&b| b != 0).collect();
    let s = String::from_utf8(bytes).ok()?;
    if s.is_empty() || !s.chars().all(|c| c.is_ascii() && !c.is_control()) {
        return None;
    }
    Some(s)
}

/// Encrypt a password with the same fixed-key DES scheme `decrypt_vnc_password`
/// reverses. Like standard VNC auth, only the first 8 bytes are usable.
fn encrypt_vnc_password(password: &str) -> String {
    let cipher = vnc_des_cipher();

    let bytes = password.as_bytes();
    let block: [u8; 8] = std::array::from_fn(|i| bytes.get(i).copied().unwrap_or(0));
    let mut ga = des::cipher::generic_array::GenericArray::from(block);
    cipher.encrypt_block(&mut ga);

    ga.iter().map(|b| format!("{b:02x}")).collect()
}

/// The fixed VNC obfuscation key, as the raw bytes that get bit-reversed
/// before use — the same treatment VNC challenge-response applies to the
/// key. Reverses to the well-known constant `E8 4A D6 60 C4 72 1A E0` that
/// TightVNC / TigerVNC / RealVNC all use, so files written by any of them
/// decrypt here (and ours decrypt there).
const VNC_KEY_RAW: [u8; 8] = [0x17, 0x52, 0x6b, 0x06, 0x23, 0x4e, 0x58, 0x07];

/// Build the DES cipher used for both obfuscating and de-obfuscating stored
/// VNC passwords. Shared by [`encrypt_vnc_password`] / [`decrypt_vnc_password`]
/// so the key can never drift between the two directions.
fn vnc_des_cipher() -> Des {
    let key: [u8; 8] = std::array::from_fn(|i| reverse_bits(VNC_KEY_RAW[i]));
    Des::new_from_slice(&key).expect("key is always 8 bytes")
}

fn reverse_bits(b: u8) -> u8 {
    let mut r = 0u8;
    for i in 0..8 {
        r |= ((b >> i) & 1) << (7 - i);
    }
    r
}

// ── Windows file-association registration ────────────────────────────────────

/// Register this executable as the default handler for `.vnc` files in the
/// per-user registry hive (`HKCU`) — no administrator rights required.
///
/// After calling this, double-clicking any `.vnc` file will open the app and
/// pass the file path as a command-line argument.
#[cfg(target_os = "windows")]
pub fn register_file_association() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_path = exe.to_string_lossy().into_owned();
    let open_cmd = format!("\"{}\" \"%1\"", exe_path);

    let entries: &[(&str, &str)] = &[
        (r"HKCU\Software\Classes\OptiVNC.File", "OptiVNC File"),
        (
            r"HKCU\Software\Classes\OptiVNC.File\shell\open\command",
            &open_cmd,
        ),
        (r"HKCU\Software\Classes\.vnc", "OptiVNC.File"),
    ];

    for (path, value) in entries {
        let status = std::process::Command::new("reg")
            .args(["add", path, "/ve", "/d", value, "/f"])
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("reg add failed for {path}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_hosts_keep_their_colons() {
        assert_eq!(split_host_port("fe80::1"), ("fe80::1".to_string(), None));
        assert_eq!(split_host_port("[::1]"), ("::1".to_string(), None));
        assert_eq!(
            split_host_port("[::1]:5901"),
            ("::1".to_string(), Some(5901))
        );
        assert_eq!(
            split_host_port("host:5902"),
            ("host".to_string(), Some(5902))
        );
        assert_eq!(split_host_port("host"), ("host".to_string(), None));
        assert_eq!(split_host_port("10.1.2.3:"), ("10.1.2.3".to_string(), None));
        let cfg = parse_vnc_file("Host=fe80::1\n").unwrap();
        assert_eq!((cfg.host.as_str(), cfg.port), ("fe80::1", 5900));
    }

    #[test]
    fn files_of_other_programs_are_read() {
        let hex = encrypt_vnc_password("hunter2");
        let tight = format!("[connection]\nhost=box.example.com\nport=5901\npassword={hex}\n");
        let cfg = parse_vnc_file(&tight).unwrap();
        assert_eq!((cfg.host.as_str(), cfg.port), ("box.example.com", 5901));
        assert_eq!(cfg.password.as_deref(), Some("hunter2"));
        let cfg = parse_vnc_file("Host=box.example.com::5901\n").unwrap();
        assert_eq!((cfg.host.as_str(), cfg.port), ("box.example.com", 5901));
        for ipv6 in ["fe80::5901", "::1", "2001:db8::1:5900"] {
            assert_eq!(split_host_port(ipv6), (ipv6.to_string(), None));
        }
    }

    #[test]
    fn a_cut_password_in_a_file_gives_way_to_the_stored_one() {
        let long = "correct horse battery";
        let file = |password| {
            parse_vnc_file(&write_vnc_file("h", 5900, Some(password))).unwrap().password
        };
        assert_eq!(password_to_use(file(long), long.into()), long);
        assert_eq!(password_to_use(file(long), String::new()), "correct ");
        assert_eq!(password_to_use(file("changed"), "changed before".into()), "changed");
        assert_eq!(password_to_use(None, long.into()), long);
    }

    #[test]
    fn non_ascii_password_value_is_rejected_not_a_panic() {
        // 16 bytes, but multi-byte characters: slicing at byte offsets used to
        // land inside a character and panic.
        let value = "ééééééé12"; // 7 x 2 bytes + 2 = 16 bytes
        assert_eq!(value.len(), 16);
        assert_eq!(decrypt_vnc_password(value), None);
        assert!(parse_vnc_file(&format!("Host=h\nPassword={value}\n")).is_some());
    }

    #[test]
    fn encrypt_decrypt_roundtrip() {
        for pw in ["a", "hunter2", "8charsss"] {
            let hex = encrypt_vnc_password(pw);
            assert_eq!(decrypt_vnc_password(&hex).as_deref(), Some(pw));
        }
    }

    #[test]
    fn parses_host_port_and_password() {
        let hex = encrypt_vnc_password("hunter2");
        let cfg = parse_vnc_file(&format!(
            "[Connection]\nHost=vnc.example.com:5901\nPassword={hex}\n"
        ))
        .expect("host present");
        assert_eq!(cfg.host, "vnc.example.com");
        assert_eq!(cfg.port, 5901);
        assert_eq!(cfg.password.as_deref(), Some("hunter2"));
    }

    /// What `old` becomes when the file is updated.
    fn updated(old: &[u8], host: &str, port: u16, password: Option<&str>) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.vnc");
        std::fs::write(&path, old).unwrap();
        update_vnc_file(&path, host, port, password).unwrap();
        // One character for each byte, so that the bytes can be compared.
        std::fs::read(&path).unwrap().into_iter().map(char::from).collect()
    }

    #[test]
    fn updating_a_file_changes_only_host_port_and_password() {
        let pw = encrypt_vnc_password("new");
        // As TightVNC on a Windows computer with a Western code page has it.
        let old = b"; caf\xe9\r\n[Connection]\r\nhost = a.example\r\nport=5900\r\npassword=0011223344556677\r\n\r\n\
            [Options]\r\nPort=1\r\nTitle=caf\xe9\r\nview_only=1";
        // The settings of another section are not the connection's.
        let file = parse_vnc_file(&String::from_utf8_lossy(old)).unwrap();
        assert_eq!((file.host.as_str(), file.port), ("a.example", 5900));
        assert_eq!(
            updated(old, "b.example", 5901, Some("new")),
            format!(
                "; caf\u{e9}\r\n[Connection]\r\nhost = b.example\r\nport=5901\r\npassword={pw}\r\n\r\n\
                 [Options]\r\nPort=1\r\nTitle=caf\u{e9}\r\nview_only=1"
            )
        );
        // A password the user chose not to store does not stay behind.
        for none in [None, Some("")] {
            let new = updated(old, "a.example", 5900, none);
            assert!(!new.contains("password") && new.contains("view_only=1"), "{new}");
        }
    }

    #[test]
    fn updating_a_file_adds_what_is_missing_to_its_section() {
        let pw = encrypt_vnc_password("new");
        assert_eq!(
            updated(b"\xef\xbb\xbf[connection]\nHost=h\n\n[options]\na=1\n", "h", 5901, Some("new")),
            format!("\u{ef}\u{bb}\u{bf}[connection]\nHost=h\nPort=5901\nPassword={pw}\n\n[options]\na=1\n")
        );
        // Without a section, and without an end to the last line.
        assert_eq!(updated(b"a=1\r\nHost=h", "h", 5901, None), "a=1\r\nHost=h\r\nPort=5901\r\n");
    }

    /// Some viewers read the port from there only.
    #[test]
    fn updating_a_file_keeps_the_port_that_is_with_the_host() {
        let host = |old: &str, host, port| {
            let new = updated(old.as_bytes(), host, port, None);
            let file = parse_vnc_file(&new).unwrap();
            assert_eq!((file.host.as_str(), file.port), (host, port));
            new.lines().next().unwrap().to_string()
        };
        assert_eq!(host("Host=h::5901\n", "h", 5901), "Host=h::5901");
        assert_eq!(host("Host=h:5901\n", "h", 5902), "Host=h:5902");
        assert_eq!(host("Host=h:5901\n", "fe80::1", 5902), "Host=[fe80::1]:5902");
    }

    /// Typed or stored with its brackets.
    #[test]
    fn updating_a_file_writes_the_brackets_of_an_address_once() {
        let first = |old: &str| updated(old.as_bytes(), "[::1]", 5901, None).lines().next().unwrap().to_string();
        assert_eq!(first("Host=h:5900\n"), "Host=[::1]:5901");
        assert_eq!(first("Host=[::1]:5901\n"), "Host=[::1]:5901");
        assert_eq!(first("Host=::1\n"), "Host=::1");
    }

    #[test]
    fn a_file_that_is_gone_is_written_anew_and_another_kind_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.vnc");
        update_vnc_file(&path, "h", 5901, None).unwrap();
        assert_eq!(read_vnc_file(&path).unwrap().port, 5901);
        std::fs::write(&path, "a shopping list").unwrap();
        assert!(update_vnc_file(&path, "h", 5901, None).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a shopping list");
    }

    #[cfg(unix)]
    #[test]
    fn updating_a_linked_file_changes_the_file_itself() {
        let dir = tempfile::tempdir().unwrap();
        let (file, link) = (dir.path().join("x.vnc"), dir.path().join("link.vnc"));
        std::fs::write(&file, "Host=h\nother=1\n").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        update_vnc_file(&link, "b", 5900, None).unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Host=b\nPort=5900\nother=1\n");
        // The file is gone, the link is not.
        std::fs::remove_file(&file).unwrap();
        update_vnc_file(&link, "c", 5900, None).unwrap();
        assert!(link.is_symlink());
        assert_eq!(read_vnc_file(&file).unwrap().host, "c");
    }
}
