//! Optional modules, switched on in a user-supplied `modules.toml`.
//!
//! Without the file OptiVNC is a plain VNC and SFTP client. A module is
//! active only when the program was built with it *and* the file turns it
//! on. See `docs/MODULES.md`.

use serde::Deserialize;
use std::path::Path;

/// The file name, in the folder that holds OptiVNC's other settings.
pub const MODULES_FILE: &str = "modules.toml";

/// What `modules.toml` asks for. Everything is off unless the file says so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Modules {
    /// Macro recording, playback and editing.
    #[serde(default)]
    pub macros: bool,
    /// The MCP server (`optivnc mcp`), which lets an AI assistant use
    /// OptiVNC.
    #[serde(default)]
    pub mcp: McpSettings,
}

/// The `[mcp]` table: what an assistant connected through `optivnc mcp`
/// may do. Everything is off unless the file says so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpSettings {
    /// Whether `optivnc mcp` runs at all. Alone it only lets the assistant
    /// read the list of saved hosts.
    #[serde(default)]
    pub enabled: bool,
    /// Let the assistant connect to a saved host with its stored password
    /// and look at the screen. It cannot send input.
    #[serde(default)]
    pub view_screens: bool,
    /// Let the assistant click, type and press keys on a saved host.
    #[serde(default)]
    pub send_input: bool,
    /// Let the assistant run the macros in the `macros` folder on a saved
    /// host. Also needs the macro module (`macros = true`, built in).
    #[serde(default)]
    pub run_macros: bool,
    /// Let the assistant read the macros in the `macros` folder, add new
    /// ones and replace existing ones. Also needs the macro module.
    #[serde(default)]
    pub edit_macros: bool,
    /// Let the assistant list folders, read text files and download files
    /// from a saved host over SFTP.
    #[serde(default)]
    pub read_files: bool,
    /// Let the assistant upload files to a saved host over SFTP. Existing
    /// files are never replaced.
    #[serde(default)]
    pub write_files: bool,
    /// How many seconds a host's VNC connection is kept open after a
    /// call, so the next call need not sign in again. 120 when not given;
    /// 0 closes it after every call.
    #[serde(default)]
    pub keep_connected: Option<u64>,
    /// Exceptions for single saved hosts, by nickname: `[mcp.hosts.<name>]`.
    #[serde(default)]
    pub hosts: std::collections::BTreeMap<String, HostPermissions>,
}

/// One `[mcp.hosts.<nickname>]` table: what differs on that host from the
/// `[mcp]` table. A key that is left out follows `[mcp]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostPermissions {
    /// Keep the host from the assistant altogether: it is not listed and
    /// no tool reaches it.
    #[serde(default)]
    pub hidden: bool,
    /// The machines the table is about, as `host:vnc_port` or just `host`;
    /// an IPv6 address with a port as `[address]:vnc_port`.
    /// With addresses the table follows those machines whatever nickname
    /// they are saved under, and its own name is only a label. Without,
    /// it is about the host saved under the table's name.
    #[serde(default)]
    pub addresses: Vec<String>,
    pub view_screens: Option<bool>,
    pub send_input: Option<bool>,
    pub run_macros: Option<bool>,
    pub read_files: Option<bool>,
    pub write_files: Option<bool>,
}

/// An entry of `addresses` as the host and, if one is given, the port:
/// `host`, `host:port`, an IPv6 address alone, or `[IPv6]` and
/// `[IPv6]:port`. An IPv6 address without brackets is always a host
/// alone, so its last group is never taken for a port.
fn listed_address(entry: &str) -> (&str, Option<u16>) {
    let entry = entry.trim();
    if let Some((host, rest)) = entry.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        return match rest.strip_prefix(':').map(str::parse) {
            Some(Ok(port)) => (host, Some(port)),
            // "[host]" alone; anything else after it names no address.
            None if rest.is_empty() => (host, None),
            _ => (entry, None),
        };
    }
    if entry.parse::<std::net::Ipv6Addr>().is_ok() {
        return (entry, None);
    }
    match entry.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => match port.parse() {
            Ok(port) => (host, Some(port)),
            Err(_) => (entry, None),
        },
        _ => (entry, None),
    }
}

/// Whether two host names are the same: the same IP address however it
/// is written, or the same name apart from case.
fn same_host(one: &str, other: &str) -> bool {
    let bare = |host: &str| -> String {
        let host = host.trim();
        host.strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host)
            .to_string()
    };
    let (one, other) = (bare(one), bare(other));
    match (one.parse::<std::net::IpAddr>(), other.parse::<std::net::IpAddr>()) {
        (Ok(one), Ok(other)) => one == other,
        _ => one.eq_ignore_ascii_case(&other),
    }
}

impl HostPermissions {
    /// Whether the table lists one of `addresses`, each a host and its
    /// VNC port. A listed address without a port stands for every port of
    /// that host.
    pub fn has_address_of(&self, addresses: &[(String, u16)]) -> bool {
        self.addresses.iter().map(|entry| listed_address(entry)).any(|(listed, port)| {
            addresses.iter().any(|(host, vnc_port)| {
                same_host(listed, host) && port.is_none_or(|port| port == *vnc_port)
            })
        })
    }
}

impl McpSettings {
    /// The tables about a saved host, given its nickname and its addresses
    /// (host and VNC port): every table that lists one of its addresses,
    /// and of those without addresses the one named exactly like the host,
    /// or else one whose name differs only in case.
    fn exceptions(&self, nickname: &str, addresses: &[(String, u16)]) -> Vec<&HostPermissions> {
        let named = |exactly: bool| {
            self.hosts.iter().find_map(|(name, host)| {
                let same = if exactly {
                    name == nickname
                } else {
                    name.eq_ignore_ascii_case(nickname)
                };
                (same && host.addresses.is_empty()).then_some(host)
            })
        };
        let mut found: Vec<&HostPermissions> = self
            .hosts
            .values()
            .filter(|host| host.has_address_of(addresses))
            .collect();
        found.extend(named(true).or_else(|| named(false)));
        found
    }

    /// Whether the saved host is kept from the assistant.
    pub fn hides(&self, nickname: &str, addresses: &[(String, u16)]) -> bool {
        self.exceptions(nickname, addresses).iter().any(|host| host.hidden)
    }

    /// What the assistant may do on a saved host: `[mcp]` with that host's
    /// exceptions applied. Where several tables are about the host, one
    /// that takes a permission away wins over one that gives it.
    pub fn on_host(&self, nickname: &str, addresses: &[(String, u16)]) -> Self {
        let tables = self.exceptions(nickname, addresses);
        let decide = |general: bool, key: fn(&HostPermissions) -> Option<bool>| {
            let said: Vec<bool> = tables.iter().filter_map(|host| key(host)).collect();
            if said.is_empty() {
                general
            } else {
                said.iter().all(|allowed| *allowed)
            }
        };
        Self {
            hosts: Default::default(),
            view_screens: decide(self.view_screens, |host| host.view_screens),
            send_input: decide(self.send_input, |host| host.send_input),
            run_macros: decide(self.run_macros, |host| host.run_macros),
            read_files: decide(self.read_files, |host| host.read_files),
            write_files: decide(self.write_files, |host| host.write_files),
            ..self.clone()
        }
    }

    /// What the assistant may do on at least one host: the tools to offer.
    /// A host that is hidden allows nothing.
    pub fn anywhere(&self) -> Self {
        let mut any = Self {
            hosts: Default::default(),
            ..self.clone()
        };
        for host in self.hosts.values().filter(|host| !host.hidden) {
            any.view_screens |= host.view_screens == Some(true);
            any.send_input |= host.send_input == Some(true);
            any.run_macros |= host.run_macros == Some(true);
            any.read_files |= host.read_files == Some(true);
            any.write_files |= host.write_files == Some(true);
        }
        any
    }

    /// Whether macros are to be run or edited anywhere.
    pub fn wants_macros(&self) -> bool {
        self.edit_macros || self.anywhere().run_macros
    }

    /// Take away everything that needs the macro module.
    pub fn without_macros(&mut self) {
        self.run_macros = false;
        self.edit_macros = false;
        for host in self.hosts.values_mut() {
            host.run_macros = None;
        }
    }
}

/// Set the on/off key `key` of a table of the modules file, keeping what
/// is written around its value. A key that is absent stays absent when
/// it is to be off.
fn set_switch(table: &mut dyn toml_edit::TableLike, key: &str, on: bool) {
    match table.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
        Some(value) => {
            let decor = value.decor().clone();
            *value = on.into();
            *value.decor_mut() = decor;
        }
        None if on => {
            table.insert(key, toml_edit::value(true));
        }
        None => {}
    }
}

/// Create a new, uniquely named file next to `destination`. It is created
/// exclusively, so it is never a file that already existed.
fn draft_file(destination: &Path) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    loop {
        let draft = destination.with_file_name(format!(
            ".optivnc-modules.{}-{}-{nanos}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&draft)
        {
            Ok(file) => return Ok((draft, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Make `contents` the file at `path`, all of it or not at all: written to
/// a draft of this call's own beside the file, which is then moved over
/// it. A call that fails removes its draft.
fn publish(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let (draft, mut file) = draft_file(path)?;
    let moved = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&draft, path)
        });
    if moved.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    moved
}

impl Modules {
    /// Parse the text of a modules file. Unknown keys are errors, so a
    /// misspelled module is reported instead of staying off silently.
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    /// Read `path`. A missing file means no modules.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    /// `text`, the contents of a modules file, changed to ask for what
    /// `self` asks for: `macros` and the keys of `[mcp]`. Comments, the
    /// order of the keys and the `[mcp.hosts.…]` tables stay as they are
    /// (`self.mcp.hosts` is not written). A switch that is off and not in
    /// the file is left out.
    pub fn written_into(&self, text: &str) -> Result<String, String> {
        // Never rewrite a file that would not load: its problem is shown
        // to the user instead of being overwritten.
        let before = Self::parse(text)?;
        let mut file: toml_edit::DocumentMut = text.parse().map_err(|error| format!("{error}"))?;
        set_switch(file.as_table_mut(), "macros", self.macros);
        let mcp = [
            ("enabled", self.mcp.enabled),
            ("view_screens", self.mcp.view_screens),
            ("send_input", self.mcp.send_input),
            ("run_macros", self.mcp.run_macros),
            ("edit_macros", self.mcp.edit_macros),
            ("read_files", self.mcp.read_files),
            ("write_files", self.mcp.write_files),
        ];
        if file.contains_key("mcp") || mcp.iter().any(|(_, on)| *on) {
            let table = file
                .entry("mcp")
                .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
                .as_table_like_mut()
                .ok_or("mcp is not a table")?;
            for (key, on) in mcp {
                set_switch(table, key, on);
            }
        }
        let written = file.to_string();
        let mut wanted = self.clone();
        wanted.mcp.hosts = before.mcp.hosts;
        if Self::parse(&written).as_ref() != Ok(&wanted) {
            return Err("The modules file could not be rewritten.".into());
        }
        Ok(written)
    }

    /// Change the file at `path` to ask for what `self` asks for (see
    /// [`Self::written_into`]); a missing file and its folder are created.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
        };
        let written = self
            .written_into(&text)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let failed = |error: std::io::Error| format!("Cannot write {}: {error}", path.display());
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        // Written beside the file and moved over it, so `optivnc mcp`
        // starting meanwhile never reads half a file. The draft is this
        // save's alone: another one never writes to it or publishes it.
        publish(path, &written).map_err(failed)
    }

    /// Whether macros are both asked for and part of this build.
    pub fn macros_active(&self) -> bool {
        self.macros && cfg!(feature = "macros")
    }

    /// A module the file asks for that this build does not contain.
    pub fn unavailable(&self) -> Option<String> {
        (self.macros && !cfg!(feature = "macros")).then(|| {
            "modules.toml turns on macros, but this copy of OptiVNC was built without them."
                .to_string()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_on_without_a_file_or_with_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_{}", std::process::id()));
        assert_eq!(
            Modules::load(&dir.join(MODULES_FILE)),
            Ok(Modules::default())
        );
        assert_eq!(Modules::parse(""), Ok(Modules::default()));
        assert!(!Modules::default().macros_active());
        assert_eq!(Modules::default().unavailable(), None);
    }

    #[test]
    fn a_module_is_active_only_when_asked_for_and_built_in() {
        let on = Modules::parse("macros = true").unwrap();
        assert!(on.macros);
        assert_eq!(on.macros_active(), cfg!(feature = "macros"));
        assert_eq!(on.unavailable().is_some(), !cfg!(feature = "macros"));
        assert!(!Modules::parse("macros = false").unwrap().macros_active());
    }

    #[test]
    fn mcp_is_off_until_enabled_and_each_permission_is_separate() {
        assert_eq!(Modules::parse("macros = true").unwrap().mcp, McpSettings::default());
        let listing = Modules::parse("[mcp]\nenabled = true").unwrap().mcp;
        assert!(listing.enabled && !listing.view_screens);
        let viewing = Modules::parse("[mcp]\nenabled = true\nview_screens = true").unwrap();
        assert!(viewing.mcp.view_screens && !viewing.macros);
        let acting = Modules::parse("[mcp]\nenabled = true\nsend_input = true").unwrap().mcp;
        assert!(acting.send_input && !acting.view_screens && !acting.run_macros);
        assert!(Modules::parse("[mcp]\nrun_macros = true").unwrap().mcp.run_macros);
        let editing = Modules::parse("[mcp]\nedit_macros = true").unwrap().mcp;
        assert!(editing.edit_macros && !editing.run_macros && !editing.send_input);
        let reading = Modules::parse("[mcp]\nread_files = true").unwrap().mcp;
        assert!(reading.read_files && !reading.write_files);
        assert!(Modules::parse("[mcp]\nwrite_files = true").unwrap().mcp.write_files);
        assert!(Modules::parse("[mcp]\nenabled = true\ndelete_files = true").is_err());
        assert!(Modules::parse("mcp = true").is_err());
    }

    #[test]
    fn a_host_can_differ_from_the_rest_in_either_direction() {
        let mcp = Modules::parse(
            "[mcp]\nenabled = true\nview_screens = true\nsend_input = true\n\
             [mcp.hosts.Tower]\nsend_input = false\n\
             [mcp.hosts.\"Kerk Noord\"]\nread_files = true\nview_screens = false\n\
             [mcp.hosts.Safe]\nhidden = true\nwrite_files = true\n",
        )
        .unwrap()
        .mcp;
        let tower = mcp.on_host("tower", &[]);
        assert!(tower.view_screens && !tower.send_input && !tower.read_files);
        let kerk = mcp.on_host("Kerk Noord", &[]);
        assert!(!kerk.view_screens && kerk.send_input && kerk.read_files);
        let other = mcp.on_host("Desk", &[]);
        assert!(other.view_screens && other.send_input && !other.read_files);
        assert!(mcp.hides("Safe", &[]) && mcp.hides("SAFE", &[]) && !mcp.hides("Tower", &[]));

        let any = mcp.anywhere();
        assert!(any.view_screens && any.send_input && any.read_files);
        assert!(!any.write_files, "a hidden host allows nothing");
        assert!(!any.run_macros && !mcp.wants_macros());
    }

    #[test]
    fn the_exactly_spelled_host_table_wins() {
        let mcp = Modules::parse(
            "[mcp.hosts.tower]\nsend_input = true\n[mcp.hosts.Tower]\nview_screens = true\n",
        )
        .unwrap()
        .mcp;
        assert!(mcp.on_host("Tower", &[]).view_screens && !mcp.on_host("Tower", &[]).send_input);
        assert!(mcp.on_host("tower", &[]).send_input && !mcp.on_host("tower", &[]).view_screens);
    }

    /// A table with addresses follows the machine, not the nickname.
    #[test]
    fn a_table_with_addresses_follows_the_machine_under_any_nickname() {
        let mcp = Modules::parse(
            "[mcp]\nenabled = true\nview_screens = true\nsend_input = true\n\
             [mcp.hosts.Safe]\naddresses = [\"10.1.2.3:5900\"]\nhidden = true\n\
             [mcp.hosts.Testbox]\naddresses = [\"Test.example.com\"]\nread_files = true\n\
             [mcp.hosts.Quiet]\naddresses = [\"test.example.com:5901\"]\nsend_input = false\n\
             read_files = false\n",
        )
        .unwrap()
        .mcp;
        let at = |host: &str, port: u16| vec![(host.to_string(), port)];
        // The machine, saved under another nickname, and as a second address.
        assert!(mcp.hides("Safe (2)", &at("10.1.2.3", 5900)));
        assert!(mcp.hides("Other", &[("a.example.com".to_string(), 5900), ("10.1.2.3".into(), 5900)]));
        // Another machine that took the nickname, or sits on another port.
        assert!(!mcp.hides("Safe", &at("10.9.9.9", 5900)));
        assert!(!mcp.hides("Safe", &at("10.1.2.3", 5901)));
        assert!(!mcp.on_host("Testbox", &at("10.9.9.9", 5900)).read_files);

        // Without a port every port of the host is meant.
        let test = mcp.on_host("Anything", &at("test.example.com", 5900));
        assert!(test.read_files && test.send_input);
        // Two tables about one machine: the one that takes away wins.
        let both = mcp.on_host("Anything", &at("test.example.com", 5901));
        assert!(!both.read_files && !both.send_input && both.view_screens);
    }

    /// An IPv6 address without brackets is a host alone: its last group
    /// is not a port, so it never means another host on that port.
    #[test]
    fn listed_ipv6_addresses_are_not_mistaken_for_a_host_and_port() {
        let table = |entry: &str| HostPermissions {
            addresses: vec![entry.to_string()],
            ..Default::default()
        };
        let has = |entry: &str, host: &str, port: u16| table(entry).has_address_of(&[(host.to_string(), port)]);

        assert!(has("2001:db8::1:5900", "2001:db8::1:5900", 5901), "the host, on any port");
        assert!(!has("2001:db8::1:5900", "2001:db8::1", 5900), "not another host on port 5900");
        assert!(has("[2001:db8::1]:5900", "2001:db8::1", 5900));
        assert!(!has("[2001:db8::1]:5900", "2001:db8::1", 5901));
        assert!(!has("[2001:db8::1]:5900", "2001:db8::1:5900", 5900));
        assert!(has("[2001:db8::1]", "2001:db8::1", 5901));
        // The same address written another way, or saved in brackets.
        assert!(has("[2001:DB8:0:0::1]:5900", "2001:db8::1", 5900));
        assert!(has("2001:db8::1", "[2001:db8::1]", 5900));

        assert!(has("Tower.example.com:5900", "tower.example.com", 5900));
        assert!(!has("tower.example.com:5900", "tower.example.com", 5901));
        assert!(has(" 10.1.2.3 ", "10.1.2.3", 1));
        // What names no address covers nothing.
        for entry in ["", "tower:vnc", "tower:70000", "[2001:db8::1]x", "[2001:db8::1]:vnc"] {
            assert!(!has(entry, "tower", 5900) && !has(entry, "2001:db8::1", 5900), "{entry}");
        }
    }

    #[test]
    fn a_host_table_takes_only_per_host_keys() {
        for key in ["enabled", "edit_macros", "view_screen", "macros"] {
            let text = format!("[mcp.hosts.Tower]\n{key} = true");
            assert!(Modules::parse(&text).is_err(), "{key}");
        }
        assert!(Modules::parse("[mcp.hosts.Tower]\nsend_input = \"no\"").is_err());
        assert!(Modules::parse("[mcp]\nhosts = [\"Tower\"]").is_err());
        assert!(Modules::parse("[mcp.hosts.Tower]\naddresses = \"10.1.2.3:5900\"").is_err());
    }

    #[test]
    fn macros_can_be_taken_away_everywhere() {
        let mut mcp = Modules::parse(
            "[mcp]\nedit_macros = true\n[mcp.hosts.Tower]\nrun_macros = true\nsend_input = true",
        )
        .unwrap()
        .mcp;
        assert!(mcp.wants_macros());
        mcp.without_macros();
        assert!(!mcp.wants_macros() && !mcp.on_host("Tower", &[]).run_macros);
        assert!(mcp.on_host("Tower", &[]).send_input);
    }

    #[test]
    fn switches_are_written_into_an_empty_file() {
        assert_eq!(Modules::default().written_into(""), Ok(String::new()));
        let mut wanted = Modules {
            macros: true,
            ..Default::default()
        };
        assert_eq!(wanted.written_into("").unwrap(), "macros = true\n");
        wanted.mcp.enabled = true;
        wanted.mcp.read_files = true;
        let written = wanted.written_into("").unwrap();
        assert_eq!(Modules::parse(&written), Ok(wanted));
        assert!(!written.contains("send_input"), "{written}");
    }

    /// The file as the docs show it, with `macros` missing above `[mcp]`.
    #[test]
    fn writing_keeps_comments_and_host_tables() {
        let text = "# My modules.\n[mcp]\nenabled = true # the server\nsend_input = true\n\n\
                    # The tower is read-only.\n[mcp.hosts.Tower]\nsend_input = false\n";
        let mut wanted = Modules::parse(text).unwrap();
        wanted.macros = true;
        wanted.mcp.send_input = false;
        wanted.mcp.run_macros = true;
        // Not written: the tables in the file stay.
        wanted.mcp.hosts.clear();
        let written = wanted.written_into(text).unwrap();
        let read = Modules::parse(&written).unwrap();
        assert!(read.macros && read.mcp.enabled && read.mcp.run_macros && !read.mcp.send_input);
        assert_eq!(read.mcp.hosts["Tower"].send_input, Some(false));
        for kept in ["# My modules.", "enabled = true # the server", "# The tower is read-only."] {
            assert!(written.contains(kept), "{kept} in:\n{written}");
        }
        // Writing the same again changes nothing.
        assert_eq!(read.written_into(&written), Ok(written));
    }

    #[test]
    fn writing_handles_an_inline_table_and_refuses_a_broken_file() {
        let wanted = Modules::parse("[mcp]\nview_screens = true").unwrap();
        let written = wanted.written_into("mcp = { enabled = true }\n").unwrap();
        assert_eq!(Modules::parse(&written), Ok(wanted.clone()));
        assert!(wanted.written_into("macro = true").is_err());
        assert!(wanted.written_into("macros = maybe").is_err());
    }

    #[test]
    fn saving_creates_the_file_and_leaves_a_broken_one_alone() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_save_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("data").join(MODULES_FILE);
        let wanted = Modules::parse("macros = true\n[mcp]\nenabled = true").unwrap();
        wanted.save(&path).unwrap();
        assert_eq!(Modules::load(&path), Ok(wanted.clone()));
        Modules::default().save(&path).unwrap();
        assert_eq!(Modules::load(&path), Ok(Modules::default()));
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        std::fs::write(&path, "macros = maybe").unwrap();
        assert!(wanted.save(&path).unwrap_err().contains(MODULES_FILE));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "macros = maybe");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_save_writes_a_draft_of_its_own() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_draft_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MODULES_FILE);
        let (one, _) = draft_file(&path).unwrap();
        let (other, _) = draft_file(&path).unwrap();
        assert_ne!(one, other);
        assert!(one.exists() && other.exists() && !path.exists());
        assert_eq!(one.parent(), path.parent());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder with something in it cannot be replaced by a file, so the
    /// draft cannot be moved into place.
    #[test]
    fn a_save_that_fails_leaves_no_draft_behind() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_fail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(MODULES_FILE);
        std::fs::create_dir_all(path.join("in_the_way")).unwrap();
        assert!(publish(&path, "macros = true\n").is_err());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|entry| entry.path()).collect();
        assert_eq!(left, [path]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_misspelled_or_mistyped_module_is_an_error() {
        assert!(
            Modules::parse("macro = true")
                .unwrap_err()
                .contains("macro")
        );
        assert!(Modules::parse("macros = \"yes\"").is_err());
    }

    #[test]
    fn an_invalid_file_is_reported_with_its_path() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MODULES_FILE);
        std::fs::write(&path, "macros = maybe").unwrap();
        assert!(Modules::load(&path).unwrap_err().contains(MODULES_FILE));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
