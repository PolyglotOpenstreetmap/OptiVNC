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
    /// The machines the table is about, as `host:vnc_port` or just `host`.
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

impl HostPermissions {
    /// Whether the table lists one of `addresses`, each `host:vnc_port`.
    /// A listed address without a port stands for every port of that host.
    pub fn has_address_of(&self, addresses: &[String]) -> bool {
        self.addresses.iter().map(|listed| listed.trim()).any(|listed| {
            addresses.iter().any(|address| {
                address.eq_ignore_ascii_case(listed)
                    || address
                        .rsplit_once(':')
                        .is_some_and(|(host, _)| host.eq_ignore_ascii_case(listed))
            })
        })
    }
}

impl McpSettings {
    /// The tables about a saved host, given its nickname and its addresses
    /// as `host:vnc_port`: every table that lists one of its addresses,
    /// and of those without addresses the one named exactly like the host,
    /// or else one whose name differs only in case.
    fn exceptions(&self, nickname: &str, addresses: &[String]) -> Vec<&HostPermissions> {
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
    pub fn hides(&self, nickname: &str, addresses: &[String]) -> bool {
        self.exceptions(nickname, addresses).iter().any(|host| host.hidden)
    }

    /// What the assistant may do on a saved host: `[mcp]` with that host's
    /// exceptions applied. Where several tables are about the host, one
    /// that takes a permission away wins over one that gives it.
    pub fn on_host(&self, nickname: &str, addresses: &[String]) -> Self {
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
        let at = |address: &str| vec![address.to_string()];
        // The machine, saved under another nickname, and as a second address.
        assert!(mcp.hides("Safe (2)", &at("10.1.2.3:5900")));
        assert!(mcp.hides("Other", &["a.example.com:5900".to_string(), "10.1.2.3:5900".into()]));
        // Another machine that took the nickname, or sits on another port.
        assert!(!mcp.hides("Safe", &at("10.9.9.9:5900")));
        assert!(!mcp.hides("Safe", &at("10.1.2.3:5901")));
        assert!(!mcp.on_host("Testbox", &at("10.9.9.9:5900")).read_files);

        // Without a port every port of the host is meant.
        let test = mcp.on_host("Anything", &at("test.example.com:5900"));
        assert!(test.read_files && test.send_input);
        // Two tables about one machine: the one that takes away wins.
        let both = mcp.on_host("Anything", &at("test.example.com:5901"));
        assert!(!both.read_files && !both.send_input && both.view_screens);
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
