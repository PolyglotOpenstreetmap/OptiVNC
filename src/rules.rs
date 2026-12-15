//! User-defined host rules (`rules.toml`, see `docs/RULES.md`).
//!
//! Sites often put many devices behind one relay host and tell them apart
//! by port, with the VNC and SSH ports of one device derived from the same
//! digits (for example VNC 5xxxx and SFTP 4xxxx). Such conventions are site
//! specific, so they live in a file the user supplies instead of in the
//! source. A rule names the hosts it applies to, how VNC and SFTP ports map
//! onto each other, and the SFTP accounts to offer by default.

use std::path::Path;

use serde::Deserialize;

/// File name of the rules file inside OptiVNC's configuration directory.
pub const RULES_FILE: &str = "rules.toml";

/// A port pattern: 1 to 5 characters, each a digit or `#`. Literal digits
/// must match; each `#` captures one digit, and the captured digits are
/// written into the other pattern's `#`s in order. A pattern without `#`
/// is a fixed port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortPattern {
    text: String,
    captures: usize,
}

impl PortPattern {
    pub fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        if trimmed.is_empty()
            || trimmed.len() > 5
            || !trimmed.chars().all(|c| c.is_ascii_digit() || c == '#')
        {
            return Err(format!(
                "\"{text}\" is not a port pattern: use 1 to 5 digits, with '#' for a digit to carry over"
            ));
        }
        // Ports are compared as written without leading zeros, so a leading
        // zero could never match anything.
        if trimmed.starts_with('0') {
            return Err(format!("\"{text}\" starts with 0, which no port does"));
        }
        let captures = trimmed.chars().filter(|&c| c == '#').count();
        if captures == 0 && !trimmed.parse::<u16>().is_ok_and(|port| port > 0) {
            return Err(format!("\"{text}\" is not a port between 1 and 65535"));
        }
        Ok(Self {
            text: trimmed.into(),
            captures,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn is_fixed(&self) -> bool {
        self.captures == 0
    }

    /// The digits `port` puts in the `#` places, or `None` if it does not
    /// match.
    fn capture(&self, port: u16) -> Option<Vec<char>> {
        let digits = port.to_string();
        if digits.len() != self.text.len() {
            return None;
        }
        let mut captured = Vec::with_capacity(self.captures);
        for (want, got) in self.text.chars().zip(digits.chars()) {
            if want == '#' {
                captured.push(got);
            } else if want != got {
                return None;
            }
        }
        Some(captured)
    }

    fn fill(&self, digits: &[char]) -> Option<u16> {
        if self.is_fixed() {
            return self.text.parse().ok();
        }
        if digits.len() != self.captures {
            return None;
        }
        let mut digits = digits.iter();
        let port: String = self
            .text
            .chars()
            .map(|c| {
                if c == '#' {
                    digits.next().copied().unwrap_or('0')
                } else {
                    c
                }
            })
            .collect();
        // A carried-over leading zero would name a shorter port than the
        // pattern describes, which the reverse mapping could not undo.
        if port.starts_with('0') {
            return None;
        }
        port.parse().ok().filter(|port| *port > 0)
    }
}

/// A host name pattern, compared case-insensitively; `*` matches any run
/// of characters (including none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPattern(String);

impl HostPattern {
    pub fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("a host pattern is empty".into());
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err(format!("host pattern \"{text}\" contains a space"));
        }
        Ok(Self(trimmed.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn matches(&self, host: &str) -> bool {
        let host = host.trim();
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host)
            .to_ascii_lowercase();
        glob(self.0.as_bytes(), host.as_bytes())
    }
}

/// `*`-only glob match with backtracking to the most recent star.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

/// A default SFTP account a rule offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleAccount {
    pub username: String,
    /// Absolute remote folder to open; empty means `/`.
    pub remote_dir: String,
    /// Local folder to show next to it, as written in the file (see
    /// [`expand_home`]); empty keeps the current one.
    pub local_dir: String,
}

/// `dir` with a leading `~` replaced by the user's home folder, so one rules
/// file can serve several people. Unchanged when it has no such prefix or
/// the home folder is unknown.
pub fn expand_home(dir: &str) -> String {
    let rest = match dir.strip_prefix('~') {
        Some(rest) if rest.is_empty() || starts_with_separator(rest) => rest,
        _ => return dir.to_string(),
    };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|home| !home.is_empty());
    match home {
        Some(home) => format!("{}{rest}", home.to_string_lossy()),
        None => dir.to_string(),
    }
}

/// Whether `rest` starts with a path separator: `/` everywhere, `\` only on
/// Windows (elsewhere a backslash is part of a file name).
fn starts_with_separator(rest: &str) -> bool {
    rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\'))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    pub hosts: Vec<HostPattern>,
    pub vnc_port: Option<PortPattern>,
    pub sftp_port: Option<PortPattern>,
    pub accounts: Vec<RuleAccount>,
    /// Text that precedes a device's number in the name of its `.vnc`
    /// file, lower case; see [`Rule::vnc_port_for_file`].
    pub vnc_file_marker: Option<String>,
}

/// The number that follows `marker` (lower case) in `file_name`: the digits
/// after the first occurrence of the marker that has any, compared without
/// regard to case and with separators (anything but a letter or digit)
/// allowed in between. "sn" finds 306 in `Tower SN0306.vnc`, `sn-306.vnc`
/// and `Device_SN_0306 (copy).vnc`.
fn number_after(marker: &str, file_name: &str) -> Option<String> {
    let lower = file_name.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(marker) {
        let after = from + found + marker.len();
        let digits: String = lower[after..]
            .chars()
            .skip_while(|c| !c.is_alphanumeric())
            .take_while(char::is_ascii_digit)
            .collect();
        if !digits.is_empty() {
            return Some(digits);
        }
        from = after;
    }
    None
}

/// Which of a host's ports a lookup starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    Vnc(u16),
    Sftp(u16),
}

impl Rule {
    pub fn matches_host(&self, host: &str) -> bool {
        self.hosts.iter().any(|pattern| pattern.matches(host))
    }

    /// The VNC port of the device a `.vnc` file with this name belongs to:
    /// the number after [`Self::vnc_file_marker`] in the name, written into
    /// the `#`s of `vnc_port` with leading zeros added or dropped to fit.
    /// `None` without a marker, when the name has no such number, or when
    /// the number has more digits than the pattern has `#`s.
    pub fn vnc_port_for_file(&self, file_name: &str) -> Option<u16> {
        let pattern = self.vnc_port.as_ref()?;
        let number = number_after(self.vnc_file_marker.as_deref()?, file_name)?;
        let number = number.trim_start_matches('0');
        if number.len() > pattern.captures {
            return None;
        }
        let digits: Vec<char> = format!("{number:0>width$}", width = pattern.captures)
            .chars()
            .collect();
        pattern.fill(&digits)
    }

    /// Whether `port` fits this rule's pattern for its kind. An omitted
    /// pattern accepts every port.
    fn accepts(&self, port: Port) -> bool {
        let (pattern, port) = match port {
            Port::Vnc(port) => (&self.vnc_port, port),
            Port::Sftp(port) => (&self.sftp_port, port),
        };
        pattern
            .as_ref()
            .is_none_or(|pattern| pattern.capture(port).is_some())
    }

    /// Map `port` onto the other kind. An omitted source pattern accepts
    /// every port (so only a fixed target can be produced); an omitted
    /// target means this direction is not mapped.
    fn map(&self, port: Port) -> Option<u16> {
        let (source, target, port) = match port {
            Port::Vnc(port) => (&self.vnc_port, &self.sftp_port, port),
            Port::Sftp(port) => (&self.sftp_port, &self.vnc_port, port),
        };
        let target = target.as_ref()?;
        let digits = match source {
            Some(source) => source.capture(port)?,
            None => Vec::new(),
        };
        if !target.is_fixed() && digits.len() != target.captures {
            return None;
        }
        target.fill(&digits)
    }
}

/// The parsed rules file. The default value has no rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    rule: Vec<RawRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    name: String,
    hosts: Vec<String>,
    #[serde(default)]
    vnc_port: Option<RawPort>,
    #[serde(default)]
    sftp_port: Option<RawPort>,
    #[serde(default)]
    vnc_file_marker: Option<String>,
    #[serde(default)]
    account: Vec<RawAccount>,
}

/// A port may be written as a pattern string or, when fixed, a number.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawPort {
    Number(i64),
    Text(String),
}

impl RawPort {
    fn parse(&self) -> Result<PortPattern, String> {
        match self {
            Self::Number(port) => PortPattern::parse(&port.to_string()),
            Self::Text(text) => PortPattern::parse(text),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAccount {
    username: String,
    #[serde(default)]
    remote_dir: String,
    #[serde(default)]
    local_dir: String,
}

impl Rules {
    /// Parse and validate the text of a rules file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawFile = toml::from_str(text).map_err(|error| error.to_string())?;
        let rules = raw
            .rule
            .into_iter()
            .enumerate()
            .map(|(index, rule)| {
                let label = format!("rule {} (\"{}\")", index + 1, rule.name);
                validate(rule).map_err(|error| format!("{label}: {error}"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { rules })
    }

    /// Load the rules file at `path`. A missing file is not an error: it
    /// means no rules.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    /// Validate the rules file at `source` and copy it to `destination`
    /// (creating its folder). Nothing is written when validation fails.
    pub fn import(source: &Path, destination: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(source)
            .map_err(|error| format!("Cannot read {}: {error}", source.display()))?;
        let rules = Self::parse(&text).map_err(|error| format!("{}: {error}", source.display()))?;
        if let Some(folder) = destination.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("Cannot create {}: {error}", folder.display()))?;
        }
        // Write a file of this call's own next to the destination, then
        // rename it into place, so a failed write never leaves a truncated
        // rules file and two imports never share or delete each other's file.
        let (partial, mut file) = staging_file(destination)
            .map_err(|error| format!("Cannot write {}: {error}", destination.display()))?;
        let written = std::io::Write::write_all(&mut file, text.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| {
                drop(file);
                std::fs::rename(&partial, destination)
            });
        if let Err(error) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(format!("Cannot write {}: {error}", destination.display()));
        }
        Ok(rules)
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The SFTP port the first rule that maps this VNC endpoint gives it.
    pub fn sftp_port_for_vnc(&self, host: &str, vnc_port: u16) -> Option<(u16, &Rule)> {
        self.map(host, Port::Vnc(vnc_port))
    }

    /// The VNC port the first rule that maps this SFTP endpoint gives it.
    pub fn vnc_port_for_sftp(&self, host: &str, sftp_port: u16) -> Option<(u16, &Rule)> {
        self.map(host, Port::Sftp(sftp_port))
    }

    fn map(&self, host: &str, port: Port) -> Option<(u16, &Rule)> {
        self.rules
            .iter()
            .filter(|rule| rule.matches_host(host))
            .find_map(|rule| rule.map(port).map(|mapped| (mapped, rule)))
    }

    /// The VNC endpoints a `.vnc` file with this name may belong to: each
    /// rule whose marker finds a number in the name, with the port it gives.
    pub fn vnc_ports_for_file<'a>(
        &'a self,
        file_name: &'a str,
    ) -> impl Iterator<Item = (&'a Rule, u16)> + 'a {
        self.rules
            .iter()
            .filter_map(move |rule| rule.vnc_port_for_file(file_name).map(|port| (rule, port)))
    }

    /// The first rule matching `host` and `port` that offers accounts.
    pub fn accounts_for(&self, host: &str, port: Port) -> Option<&Rule> {
        self.rules
            .iter()
            .find(|rule| !rule.accounts.is_empty() && rule.matches_host(host) && rule.accepts(port))
    }
}

/// Create a new, uniquely named file next to `destination`. It is created
/// exclusively, so it is never a file that already existed.
fn staging_file(destination: &Path) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    loop {
        let partial = destination.with_file_name(format!(
            // A fixed, short name: one built from the destination's could be
            // longer than the filesystem allows when the destination's is not.
            ".optivnc-rules.{}-{}-{nanos}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
        {
            Ok(file) => return Ok((partial, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

fn validate(raw: RawRule) -> Result<Rule, String> {
    let name = raw.name.trim().to_string();
    if name.is_empty() {
        return Err("name is empty".into());
    }
    if raw.hosts.is_empty() {
        return Err("hosts is empty".into());
    }
    let hosts = raw
        .hosts
        .iter()
        .map(|host| HostPattern::parse(host))
        .collect::<Result<Vec<_>, _>>()?;
    let vnc_port = raw
        .vnc_port
        .map(|port| port.parse().map_err(|error| format!("vnc_port: {error}")))
        .transpose()?;
    let sftp_port = raw
        .sftp_port
        .map(|port| port.parse().map_err(|error| format!("sftp_port: {error}")))
        .transpose()?;
    if let (Some(vnc), Some(sftp)) = (&vnc_port, &sftp_port)
        && !vnc.is_fixed()
        && !sftp.is_fixed()
        && vnc.captures != sftp.captures
    {
        return Err(format!(
            "vnc_port \"{}\" has {} '#' but sftp_port \"{}\" has {}; they must have the same number",
            vnc.text, vnc.captures, sftp.text, sftp.captures
        ));
    }
    let vnc_file_marker = raw
        .vnc_file_marker
        .map(|marker| {
            let marker = marker.trim().to_ascii_lowercase();
            if marker.is_empty() || !marker.chars().all(|c| c.is_ascii_alphabetic()) {
                return Err(format!(
                    "vnc_file_marker \"{marker}\" must be letters only, such as \"SN\""
                ));
            }
            if vnc_port.as_ref().is_none_or(PortPattern::is_fixed) {
                return Err(
                    "vnc_file_marker needs a vnc_port with '#' for the number to go into".into(),
                );
            }
            Ok(marker)
        })
        .transpose()?;
    let accounts = raw
        .account
        .into_iter()
        .map(|account| {
            let username = account.username.trim().to_string();
            if username.is_empty() || username.chars().any(|c| c.is_whitespace() || c == '@') {
                return Err(format!(
                    "account username \"{}\" is not valid",
                    account.username
                ));
            }
            let remote_dir = account.remote_dir.trim().to_string();
            if !remote_dir.is_empty() && !remote_dir.starts_with('/') {
                return Err(format!(
                    "account \"{username}\": remote_dir \"{remote_dir}\" must start with /"
                ));
            }
            let local_dir = account.local_dir.trim().to_string();
            let in_home = local_dir
                .strip_prefix('~')
                .is_some_and(|rest| rest.is_empty() || starts_with_separator(rest));
            if !local_dir.is_empty() && !in_home && !Path::new(&local_dir).is_absolute() {
                return Err(format!(
                    "account \"{username}\": local_dir \"{local_dir}\" must be a full path or start with ~/"
                ));
            }
            Ok(RuleAccount {
                username,
                remote_dir,
                local_dir,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Rule {
        name,
        hosts,
        vnc_port,
        sftp_port,
        accounts,
        vnc_file_marker,
    })
}

#[cfg(test)]
mod vnc_file_tests {
    use super::*;

    fn relay() -> Rules {
        Rules::parse(
            "[[rule]]\nname = \"Relay\"\nhosts = [\"relay.example.com\"]\n\
             vnc_port = \"5####\"\nsftp_port = \"4####\"\nvnc_file_marker = \"SN\"\n",
        )
        .unwrap()
    }

    fn port(name: &str) -> Option<u16> {
        relay().vnc_ports_for_file(name).map(|(_, port)| port).next()
    }

    #[test]
    fn the_number_after_the_marker_gives_the_vnc_port() {
        assert_eq!(port("Tower SN0306.vnc"), Some(50306));
        assert_eq!(port("sn-306.vnc"), Some(50306));
        assert_eq!(port("Device_SN_3078 (copy).vnc"), Some(53078));
        assert_eq!(port("SN 00306.vnc"), Some(50306), "extra leading zeros drop");
        // The first marker that is followed by a number counts.
        assert_eq!(port("Snowhill church sn12.vnc"), Some(50012));
        assert_eq!(port("Ünïcode SN7.vnc"), Some(50007));
    }

    #[test]
    fn names_without_a_usable_number_identify_nothing() {
        assert_eq!(port("Tower.vnc"), None);
        assert_eq!(port("SN.vnc"), None);
        assert_eq!(port("SNX12.vnc"), None, "letters are not separators");
        assert_eq!(port("SN123456.vnc"), None, "more digits than the port holds");
        assert_eq!(port("306.vnc"), None);
        assert_eq!(Rules::default().vnc_ports_for_file("SN0306.vnc").count(), 0);
    }

    #[test]
    fn a_marker_is_letters_and_needs_a_port_to_fill() {
        let rule = |extra: &str| {
            Rules::parse(&format!(
                "[[rule]]\nname = \"R\"\nhosts = [\"*\"]\n{extra}\n"
            ))
        };
        assert!(rule("vnc_port = \"5####\"\nvnc_file_marker = \"S N\"").is_err());
        assert!(rule("vnc_port = \"5####\"\nvnc_file_marker = \"\"").is_err());
        assert!(rule("vnc_port = 5900\nvnc_file_marker = \"SN\"").is_err());
        assert!(rule("vnc_file_marker = \"SN\"").is_err());
        assert!(rule("vnc_port = \"5####\"\nvnc_file_marker = \"sn\"").is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
[[rule]]
name = "Example relay"
hosts = ["relay.example.com", "*.relay.example.net"]
vnc_port  = "5####"
sftp_port = "4####"
[[rule.account]]
username = "user"
remote_dir = "/"
[[rule.account]]
username = "technician"
remote_dir = "/home/technician"
"#;

    fn example() -> Rules {
        Rules::parse(EXAMPLE).expect("example parses")
    }

    #[test]
    fn accounts_may_name_a_local_folder() {
        let home = if cfg!(windows) { "C:\\Users\\me" } else { "/home/me" };
        let text = format!(
            "[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\n\
             [[rule.account]]\nusername = \"u\"\nlocal_dir = '~/Devices'\n\
             [[rule.account]]\nusername = \"v\"\nlocal_dir = '{home}'\n\
             [[rule.account]]\nusername = \"w\"\n"
        );
        let rules = Rules::parse(&text).expect("parses");
        let accounts = &rules.accounts_for("x.example.com", Port::Sftp(22)).unwrap().accounts;
        assert_eq!(accounts[0].local_dir, "~/Devices");
        assert_eq!(accounts[1].local_dir, home);
        assert_eq!(accounts[2].local_dir, "");
    }

    #[test]
    fn a_relative_local_folder_is_refused() {
        let text = "[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\n[[rule.account]]\nusername = \"u\"\nlocal_dir = \"Devices\"\n";
        let error = Rules::parse(text).unwrap_err();
        assert!(error.contains("local_dir"), "{error}");
        let text = text.replace("Devices", "~other/Devices");
        assert!(Rules::parse(&text).is_err());
    }

    #[test]
    fn only_a_leading_tilde_names_the_home_folder() {
        assert_eq!(expand_home("/srv/~x"), "/srv/~x");
        assert_eq!(expand_home("~other/x"), "~other/x");
        assert_eq!(expand_home(""), "");
    }

    /// A backslash separates folders only on Windows; elsewhere `~\x` is a
    /// file name, so it is neither expanded nor accepted as a home folder.
    #[test]
    fn a_backslash_after_the_tilde_counts_only_on_windows() {
        let rule = "[[rule]]\nname = \"r\"\nhosts = [\"h\"]\n\
                    [[rule.account]]\nusername = \"u\"\nlocal_dir = '~\\Devices'\n";
        if cfg!(windows) {
            assert!(Rules::parse(rule).is_ok());
            assert_ne!(expand_home("~\\Devices"), "~\\Devices");
        } else {
            assert!(Rules::parse(rule).unwrap_err().contains("local_dir"));
            assert_eq!(expand_home("~\\Devices"), "~\\Devices");
        }
    }

    #[test]
    fn maps_vnc_to_sftp_carrying_digits() {
        let rules = example();
        let (port, rule) = rules.sftp_port_for_vnc("relay.example.com", 51234).unwrap();
        assert_eq!(port, 41234);
        assert_eq!(rule.name, "Example relay");
    }

    #[test]
    fn maps_sftp_back_to_vnc() {
        let rules = example();
        assert_eq!(
            rules
                .vnc_port_for_sftp("relay.example.com", 41234)
                .map(|(p, _)| p),
            Some(51234)
        );
    }

    #[test]
    fn host_match_is_case_insensitive_with_wildcards() {
        let rules = example();
        assert!(
            rules
                .sftp_port_for_vnc("RELAY.Example.COM", 51234)
                .is_some()
        );
        assert!(
            rules
                .sftp_port_for_vnc("eu.relay.example.net", 51234)
                .is_some()
        );
        assert!(
            rules
                .sftp_port_for_vnc("a.b.relay.example.net", 51234)
                .is_some()
        );
        // The dot before the domain is literal.
        assert!(
            rules
                .sftp_port_for_vnc("relay.example.net", 51234)
                .is_none()
        );
        assert!(
            rules
                .sftp_port_for_vnc("other.example.com", 51234)
                .is_none()
        );
        assert!(
            rules
                .sftp_port_for_vnc("relay.example.com.evil", 51234)
                .is_none()
        );
    }

    #[test]
    fn literal_digits_and_length_must_match() {
        let rules = example();
        assert!(
            rules
                .sftp_port_for_vnc("relay.example.com", 61234)
                .is_none()
        );
        assert!(rules.sftp_port_for_vnc("relay.example.com", 5900).is_none());
        assert!(rules.vnc_port_for_sftp("relay.example.com", 22).is_none());
    }

    #[test]
    fn fixed_ports_map_both_ways() {
        let rules = Rules::parse(
            r#"
[[rule]]
name = "Fixed"
hosts = ["box.example.com"]
vnc_port = 5900
sftp_port = "2222"
"#,
        )
        .unwrap();
        assert_eq!(
            rules
                .sftp_port_for_vnc("box.example.com", 5900)
                .map(|(p, _)| p),
            Some(2222)
        );
        assert_eq!(
            rules
                .vnc_port_for_sftp("box.example.com", 2222)
                .map(|(p, _)| p),
            Some(5900)
        );
        assert!(rules.sftp_port_for_vnc("box.example.com", 5901).is_none());
    }

    #[test]
    fn omitted_key_leaves_that_direction_unmapped() {
        let rules = Rules::parse(
            r#"
[[rule]]
name = "SSH elsewhere"
hosts = ["*.example.org"]
sftp_port = 2222
"#,
        )
        .unwrap();
        // No vnc_port: every VNC port maps to the fixed SFTP port ...
        assert_eq!(
            rules
                .sftp_port_for_vnc("a.example.org", 5901)
                .map(|(p, _)| p),
            Some(2222)
        );
        // ... but SFTP cannot be mapped back.
        assert!(rules.vnc_port_for_sftp("a.example.org", 2222).is_none());
    }

    #[test]
    fn fixed_source_cannot_fill_a_pattern() {
        let rules = Rules::parse(
            r#"
[[rule]]
name = "Mixed"
hosts = ["box.example.com"]
vnc_port = "5900"
sftp_port = "4####"
"#,
        )
        .unwrap();
        assert!(rules.sftp_port_for_vnc("box.example.com", 5900).is_none());
        assert_eq!(
            rules
                .vnc_port_for_sftp("box.example.com", 41234)
                .map(|(p, _)| p),
            Some(5900)
        );
    }

    #[test]
    fn first_mapping_rule_wins() {
        let rules = Rules::parse(
            r#"
[[rule]]
name = "Specific"
hosts = ["a.example.com"]
vnc_port = "5####"
sftp_port = "22"
[[rule]]
name = "General"
hosts = ["*.example.com"]
vnc_port = "5####"
sftp_port = "4####"
"#,
        )
        .unwrap();
        let (port, rule) = rules.sftp_port_for_vnc("a.example.com", 51234).unwrap();
        assert_eq!((port, rule.name.as_str()), (22, "Specific"));
        let (port, rule) = rules.sftp_port_for_vnc("b.example.com", 51234).unwrap();
        assert_eq!((port, rule.name.as_str()), (41234, "General"));
    }

    #[test]
    fn leading_zero_results_are_not_ports() {
        let rules = Rules::parse(
            "[[rule]]\nname = \"Short\"\nhosts = [\"x.example.com\"]\nvnc_port = \"5####\"\nsftp_port = \"####\"\n",
        )
        .unwrap();
        assert_eq!(
            rules
                .sftp_port_for_vnc("x.example.com", 51234)
                .map(|(p, _)| p),
            Some(1234)
        );
        assert!(rules.sftp_port_for_vnc("x.example.com", 50123).is_none());
        // 6#### filled with 9s would overflow a port.
        let rules = Rules::parse(
            r#"
[[rule]]
name = "Overflow"
hosts = ["x.example.com"]
vnc_port = "5####"
sftp_port = "6####"
"#,
        )
        .unwrap();
        assert!(rules.sftp_port_for_vnc("x.example.com", 59999).is_none());
        assert_eq!(
            rules
                .sftp_port_for_vnc("x.example.com", 51234)
                .map(|(p, _)| p),
            Some(61234)
        );
    }

    #[test]
    fn accounts_offered_for_matching_hosts() {
        let rules = example();
        let rule = rules
            .accounts_for("relay.example.com", Port::Vnc(51234))
            .unwrap();
        let names: Vec<_> = rule.accounts.iter().map(|a| a.username.as_str()).collect();
        assert_eq!(names, ["user", "technician"]);
        assert_eq!(rule.accounts[1].remote_dir, "/home/technician");
        assert!(
            rules
                .accounts_for("relay.example.com", Port::Sftp(41234))
                .is_some()
        );
        assert!(
            rules
                .accounts_for("relay.example.com", Port::Vnc(5900))
                .is_none()
        );
        assert!(
            rules
                .accounts_for("other.example.com", Port::Vnc(51234))
                .is_none()
        );
    }

    #[test]
    fn empty_file_has_no_rules() {
        assert!(Rules::parse("").unwrap().is_empty());
    }

    fn error(text: &str) -> String {
        Rules::parse(text).expect_err("must be rejected")
    }

    #[test]
    fn rejects_unequal_capture_counts() {
        let message = error(
            r#"
[[rule]]
name = "Bad"
hosts = ["x.example.com"]
vnc_port = "5####"
sftp_port = "4###"
"#,
        );
        assert!(message.contains("rule 1 (\"Bad\")"), "{message}");
        assert!(message.contains("same number"), "{message}");
    }

    #[test]
    fn rejects_empty_hosts() {
        assert!(error("[[rule]]\nname = \"A\"\nhosts = []\n").contains("hosts is empty"));
        assert!(error("[[rule]]\nname = \"A\"\nhosts = [\"\"]\n").contains("empty"));
        assert!(error("[[rule]]\nname = \"A\"\n").contains("hosts"));
    }

    #[test]
    fn rejects_unparsable_ports() {
        for port in [
            "\"5x###\"",
            "\"123456\"",
            "\"70000\"",
            "\"0\"",
            "\"\"",
            "\"05###\"",
            "0",
        ] {
            let text =
                format!("[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\nvnc_port = {port}\n");
            assert!(error(&text).contains("vnc_port"), "{port}");
        }
    }

    #[test]
    fn rejects_unknown_keys() {
        let message =
            error("[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\nvnc = \"5900\"\n");
        assert!(message.contains("vnc"), "{message}");
        assert!(error("[rules]\n").contains("rules"));
        assert!(
            error("[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\n[[rule.account]]\nusername = \"u\"\npassword = \"p\"\n")
                .contains("password")
        );
    }

    #[test]
    fn rejects_bad_accounts() {
        let text = "[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\n[[rule.account]]\nusername = \"u\"\nremote_dir = \"home\"\n";
        assert!(error(text).contains("must start with /"));
        let text = "[[rule]]\nname = \"A\"\nhosts = [\"x.example.com\"]\n[[rule.account]]\nusername = \" \"\n";
        assert!(error(text).contains("username"));
    }

    #[test]
    fn rejects_broken_toml() {
        assert!(!error("[[rule]\nname=").is_empty());
    }

    #[test]
    fn load_and_import_files() {
        let dir = std::env::temp_dir().join(format!("optivnc-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let missing = dir.join("nested").join(RULES_FILE);
        assert_eq!(Rules::load(&missing), Ok(Rules::default()));

        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("mine.toml");
        std::fs::write(&source, EXAMPLE).unwrap();
        let imported = Rules::import(&source, &missing).unwrap();
        assert_eq!(imported, example());
        assert_eq!(Rules::load(&missing), Ok(example()));

        // An invalid file is reported and does not replace the good one.
        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "[[rule]]\nname = \"A\"\nhosts = []\n").unwrap();
        let message = Rules::import(&broken, &missing).unwrap_err();
        assert!(message.contains("broken.toml"), "{message}");
        assert_eq!(Rules::load(&missing), Ok(example()));
        std::fs::write(&missing, "nonsense = 1").unwrap();
        assert!(Rules::load(&missing).unwrap_err().contains(RULES_FILE));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_stages_in_a_file_of_its_own() {
        let dir = std::env::temp_dir().join(format!("optivnc-rules-stage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let destination = dir.join(RULES_FILE);
        // A file another import (or anything else) left with the old name.
        let foreign = dir.join("rules.toml.partial");
        std::fs::write(&foreign, "not ours").unwrap();
        let (a, _) = staging_file(&destination).unwrap();
        let (b, _) = staging_file(&destination).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.parent(), Some(dir.as_path()));
        std::fs::remove_file(&a).unwrap();
        std::fs::remove_file(&b).unwrap();

        // The longest name a filesystem takes still has room for the stage.
        let long = dir.join(format!("{}.toml", "r".repeat(250)));
        let (stage, _) = staging_file(&long).unwrap();
        assert!(stage.file_name().unwrap().len() < 64);
        std::fs::remove_file(&stage).unwrap();

        let source = dir.join("mine.toml");
        std::fs::write(&source, EXAMPLE).unwrap();
        Rules::import(&source, &destination).unwrap();
        assert_eq!(Rules::load(&destination), Ok(example()));
        // Only the destination was added; the foreign file is untouched.
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["mine.toml", "rules.toml", "rules.toml.partial"]);
        assert_eq!(std::fs::read_to_string(&foreign).unwrap(), "not ours");

        // A failed rename removes this call's file only.
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(blocked.join("inner")).unwrap();
        assert!(Rules::import(&source, &blocked).is_err());
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["blocked", "mine.toml", "rules.toml", "rules.toml.partial"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
