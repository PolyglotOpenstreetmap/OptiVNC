//! The one host list shared by the VNC and SFTP workspaces.
//!
//! Each host carries its VNC endpoint and the SFTP accounts used on it, so
//! either workspace can open the other on the same machine. Passwords never
//! live here: VNC passwords stay in the keyring under `optivnc` /
//! `host:port` and SFTP passwords under `optivnc_sftp` /
//! `user@host:port`, exactly as before the lists were merged.
//!
//! The list is stored in the eframe key [`HOSTS_KEY`]. The older
//! `saved_connections` key is still written after every change, derived
//! from the hosts, because embedding applications read it.

use serde::{Deserialize, Serialize};

use crate::connections::SavedConnection;
use crate::rules::{Port, Rules};

pub const HOSTS_KEY: &str = "hosts";
/// VNC-only list written by earlier versions and still read by embedders.
pub const SAVED_CONNECTIONS_KEY: &str = "saved_connections";
/// SFTP workspace preferences; earlier versions kept profiles there.
pub const SFTP_WORKSPACE_KEY: &str = "sftp_workspace";
pub const DEFAULT_VNC_PORT: u16 = 5900;
pub const DEFAULT_SFTP_PORT: u16 = 22;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpAccount {
    pub username: String,
    /// Remote folder opened after connecting, kept exactly as typed;
    /// blank means `/`.
    #[serde(default)]
    pub remote_dir: String,
    /// Local folder shown next to it; empty keeps the current one.
    #[serde(default)]
    pub local_dir: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProfile {
    pub nickname: String,
    pub host: String,
    pub vnc_port: u16,
    /// `None` takes the port from the rules, else [`DEFAULT_SFTP_PORT`].
    #[serde(default)]
    pub sftp_port: Option<u16>,
    #[serde(default)]
    pub accounts: Vec<SftpAccount>,
    /// The `saved_connections` nickname a migrated entry came from, before
    /// any renaming to avoid a clash. Only migration reads it.
    #[serde(skip)]
    legacy_nickname: Option<String>,
}

/// Host names compare case-insensitively, ignoring IPv6 brackets.
pub fn same_host(a: &str, b: &str) -> bool {
    fn bare(host: &str) -> &str {
        let host = host.trim();
        host.strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host)
    }
    bare(a).eq_ignore_ascii_case(bare(b))
}

impl HostProfile {
    pub fn new(nickname: impl Into<String>, host: impl Into<String>, vnc_port: u16) -> Self {
        Self {
            nickname: nickname.into(),
            host: host.into(),
            vnc_port,
            sftp_port: None,
            accounts: Vec::new(),
            legacy_nickname: None,
        }
    }

    /// The SFTP port: the explicit one, else the rules', else 22.
    pub fn effective_sftp_port(&self, rules: &Rules) -> u16 {
        self.sftp_port
            .or_else(|| {
                rules
                    .sftp_port_for_vnc(&self.host, self.vnc_port)
                    .map(|(port, _)| port)
            })
            .unwrap_or(DEFAULT_SFTP_PORT)
    }

    pub fn account(&self, username: &str) -> Option<&SftpAccount> {
        self.accounts.iter().find(|a| a.username == username)
    }

    /// The host's accounts, or the matching rule's defaults when it has
    /// none.
    pub fn accounts_or_defaults(&self, rules: &Rules) -> Vec<SftpAccount> {
        if self.accounts.is_empty() {
            rule_accounts(rules, &self.host, Port::Vnc(self.vnc_port))
        } else {
            self.accounts.clone()
        }
    }
}

/// The default accounts the first matching rule offers for `host`.
pub fn rule_accounts(rules: &Rules, host: &str, port: Port) -> Vec<SftpAccount> {
    rules
        .accounts_for(host, port)
        .map(|rule| {
            rule.accounts
                .iter()
                .map(|account| SftpAccount {
                    username: account.username.clone(),
                    remote_dir: account.remote_dir.clone(),
                    local_dir: String::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// An SFTP profile as earlier versions stored it in [`SFTP_WORKSPACE_KEY`].
#[derive(Clone, Debug, Deserialize)]
pub struct LegacySftpProfile {
    pub host: String,
    pub username: String,
    pub port: u16,
    #[serde(default)]
    pub remote: String,
}

/// Only the part of the SFTP preferences migration needs; other fields
/// (host-key pins) are ignored here and stay where they are.
#[derive(Default, Deserialize)]
struct LegacySftpWorkspace {
    #[serde(default)]
    profiles: Vec<LegacySftpProfile>,
}

/// The shared host list. Every change goes through a method so the derived
/// `saved_connections` view and the change flag stay in step.
#[derive(Clone, Debug, Default)]
pub struct HostList {
    hosts: Vec<HostProfile>,
    connections: Vec<SavedConnection>,
    dirty: bool,
}

impl HostList {
    pub fn from_hosts(hosts: Vec<HostProfile>) -> Self {
        let mut list = Self {
            hosts,
            connections: Vec::new(),
            dirty: false,
        };
        list.refresh();
        list.dirty = false;
        list
    }

    /// Load the list, migrating the older separate VNC and SFTP lists the
    /// first time (when [`HOSTS_KEY`] does not exist yet).
    pub fn load(storage: Option<&dyn eframe::Storage>, rules: &Rules) -> Self {
        let Some(storage) = storage else {
            return Self::default();
        };
        if let Some(hosts) = eframe::get_value::<Vec<HostProfile>>(storage, HOSTS_KEY) {
            return Self::from_hosts(hosts);
        }
        let saved: Vec<SavedConnection> =
            eframe::get_value(storage, SAVED_CONNECTIONS_KEY).unwrap_or_default();
        let sftp = eframe::get_value::<LegacySftpWorkspace>(storage, SFTP_WORKSPACE_KEY)
            .unwrap_or_default()
            .profiles;
        let mut list = Self::default();
        list.migrate(&saved, &sftp, rules);
        list.dirty = false;
        list
    }

    /// Write the list and the derived `saved_connections`.
    pub fn store(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, HOSTS_KEY, &self.hosts);
        eframe::set_value(storage, SAVED_CONNECTIONS_KEY, &self.connections);
    }

    /// Merge the older lists in. Running it again with the same input adds
    /// nothing, and every old entry is represented afterwards.
    pub fn migrate(
        &mut self,
        saved: &[SavedConnection],
        sftp: &[LegacySftpProfile],
        rules: &Rules,
    ) {
        for connection in saved {
            // Identified by the nickname it was saved under, not the one it
            // may have been renamed to: a literal "Desk (2)" stays distinct.
            let present = self.hosts.iter().any(|host| {
                host.legacy_nickname.as_deref() == Some(connection.nickname.as_str())
                    && same_host(&host.host, &connection.host)
                    && host.vnc_port == connection.port
            });
            if !present {
                let nickname = self.unique_nickname(&connection.nickname);
                let mut host = HostProfile::new(nickname, &connection.host, connection.port);
                host.legacy_nickname = Some(connection.nickname.clone());
                self.hosts.push(host);
            }
        }
        for profile in sftp {
            let account = SftpAccount {
                username: profile.username.clone(),
                remote_dir: profile.remote.clone(),
                local_dir: String::new(),
            };
            let candidates: Vec<usize> = (0..self.hosts.len())
                .filter(|&i| same_host(&self.hosts[i].host, &profile.host))
                .collect();
            // A host on the same name that already reaches this SFTP port.
            // The rules only pick the host; the profile's own port is then
            // stored, so a later rules change cannot move the account.
            if let Some(&i) = candidates
                .iter()
                .find(|&&i| self.hosts[i].effective_sftp_port(rules) == profile.port)
            {
                let host = &mut self.hosts[i];
                host.sftp_port.get_or_insert(profile.port);
                if host.account(&account.username).is_none() {
                    host.accounts.push(account);
                }
                continue;
            }
            // The only host of that name, not yet used for SFTP: pin the
            // profile's port on it. With several hosts on one name (a relay)
            // there is no telling which device was meant.
            if let [i] = candidates[..] {
                let host = &mut self.hosts[i];
                if host.sftp_port.is_none() && host.accounts.is_empty() {
                    host.sftp_port = Some(profile.port);
                    host.accounts.push(account);
                    continue;
                }
            }
            let vnc_port = rules
                .vnc_port_for_sftp(&profile.host, profile.port)
                .map_or(DEFAULT_VNC_PORT, |(port, _)| port);
            let base = if profile.port == DEFAULT_SFTP_PORT {
                profile.host.clone()
            } else {
                format!("{}:{}", profile.host, profile.port)
            };
            let mut host = HostProfile::new(self.unique_nickname(&base), &profile.host, vnc_port);
            host.sftp_port = Some(profile.port);
            host.accounts.push(account);
            self.hosts.push(host);
        }
        self.refresh();
    }

    pub fn hosts(&self) -> &[HostProfile] {
        &self.hosts
    }

    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// The VNC view of the list, in the format embedders read.
    pub fn saved_connections(&self) -> &[SavedConnection] {
        &self.connections
    }

    /// True once after any change.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn get(&self, nickname: &str) -> Option<&HostProfile> {
        self.hosts.iter().find(|host| host.nickname == nickname)
    }

    /// The first host saved for this VNC endpoint.
    pub fn find_vnc(&self, host: &str, vnc_port: u16) -> Option<&HostProfile> {
        self.hosts
            .iter()
            .find(|profile| profile.vnc_port == vnc_port && same_host(&profile.host, host))
    }

    /// The first host whose SFTP port (explicit or from the rules) is this
    /// endpoint's.
    pub fn find_sftp(&self, host: &str, sftp_port: u16, rules: &Rules) -> Option<&HostProfile> {
        self.hosts.iter().find(|profile| {
            same_host(&profile.host, host) && profile.effective_sftp_port(rules) == sftp_port
        })
    }

    /// `base`, or `base (2)`, `base (3)`, … if taken.
    pub fn unique_nickname(&self, base: &str) -> String {
        let base = if base.trim().is_empty() {
            "Host"
        } else {
            base.trim()
        };
        if self.get(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} ({n})"))
            .find(|name| self.get(name).is_none())
            .unwrap_or_default()
    }

    /// Save a VNC endpoint under `nickname`, adding a host or changing an
    /// existing one's VNC address. An existing host keeps its SFTP port and
    /// accounts while its host name stays the same. When the host name
    /// changes, they stay with the old host name instead: they move to a new
    /// entry for the old endpoint, whose nickname is returned.
    pub fn save_vnc(&mut self, nickname: &str, host: &str, vnc_port: u16) -> Option<String> {
        let mut split_off = None;
        match self.hosts.iter().position(|h| h.nickname == nickname) {
            Some(index) => {
                let existing = &self.hosts[index];
                let has_sftp = existing.sftp_port.is_some() || !existing.accounts.is_empty();
                if has_sftp && !same_host(&existing.host, host) {
                    let mut old = existing.clone();
                    old.nickname = self.unique_nickname(nickname);
                    old.legacy_nickname = None;
                    let existing = &mut self.hosts[index];
                    existing.sftp_port = None;
                    existing.accounts.clear();
                    split_off = Some(old.nickname.clone());
                    self.hosts.insert(index + 1, old);
                }
                let existing = &mut self.hosts[index];
                existing.host = host.to_string();
                existing.vnc_port = vnc_port;
            }
            None => self.hosts.push(HostProfile::new(nickname, host, vnc_port)),
        }
        self.refresh();
        split_off
    }

    /// Save an SFTP account. It goes to `selected` when that host already
    /// reaches this SFTP endpoint (host name and port) or has no SFTP port
    /// and accounts yet, else to the host already reaching the endpoint,
    /// else to a new host. A host's port never changes under its existing
    /// accounts. Returns the nickname of the host saved to.
    pub fn save_sftp(
        &mut self,
        selected: Option<&str>,
        host: &str,
        sftp_port: u16,
        account: SftpAccount,
        rules: &Rules,
    ) -> String {
        let reaches =
            |h: &HostProfile| same_host(&h.host, host) && h.effective_sftp_port(rules) == sftp_port;
        let unused = |h: &HostProfile| {
            same_host(&h.host, host) && h.sftp_port.is_none() && h.accounts.is_empty()
        };
        let index = selected
            .and_then(|nickname| self.hosts.iter().position(|h| h.nickname == nickname))
            .filter(|&i| reaches(&self.hosts[i]) || unused(&self.hosts[i]))
            .or_else(|| self.hosts.iter().position(reaches));
        let index = index.unwrap_or_else(|| {
            let vnc_port = rules
                .vnc_port_for_sftp(host, sftp_port)
                .map_or(DEFAULT_VNC_PORT, |(port, _)| port);
            let nickname = self.unique_nickname(&if sftp_port == DEFAULT_SFTP_PORT {
                host.to_string()
            } else {
                format!("{host}:{sftp_port}")
            });
            self.hosts.push(HostProfile::new(nickname, host, vnc_port));
            self.hosts.len() - 1
        });
        let profile = &mut self.hosts[index];
        if profile.effective_sftp_port(rules) != sftp_port {
            profile.sftp_port = Some(sftp_port);
        }
        match profile
            .accounts
            .iter_mut()
            .find(|a| a.username == account.username)
        {
            Some(existing) => *existing = account,
            None => profile.accounts.push(account),
        }
        let nickname = profile.nickname.clone();
        self.refresh();
        nickname
    }

    /// Remove one account from a host. Returns whether it existed.
    pub fn remove_account(&mut self, nickname: &str, username: &str) -> bool {
        let Some(host) = self.hosts.iter_mut().find(|h| h.nickname == nickname) else {
            return false;
        };
        let before = host.accounts.len();
        host.accounts.retain(|a| a.username != username);
        let removed = host.accounts.len() != before;
        if removed {
            self.refresh();
        }
        removed
    }

    /// Remove a host from both workspaces. Keyring entries are left alone.
    pub fn remove(&mut self, nickname: &str) -> Option<HostProfile> {
        let index = self.hosts.iter().position(|h| h.nickname == nickname)?;
        let removed = self.hosts.remove(index);
        self.refresh();
        Some(removed)
    }

    fn refresh(&mut self) {
        self.connections = self
            .hosts
            .iter()
            .map(|host| SavedConnection {
                nickname: host.nickname.clone(),
                host: host.host.clone(),
                port: host.vnc_port,
            })
            .collect();
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use eframe::Storage as _;

    use super::*;

    fn saved(nickname: &str, host: &str, port: u16) -> SavedConnection {
        SavedConnection {
            nickname: nickname.into(),
            host: host.into(),
            port,
        }
    }

    fn sftp(host: &str, username: &str, port: u16, remote: &str) -> LegacySftpProfile {
        LegacySftpProfile {
            host: host.into(),
            username: username.into(),
            port,
            remote: remote.into(),
        }
    }

    fn relay_rules() -> Rules {
        Rules::parse(
            r#"
[[rule]]
name = "Example relay"
hosts = ["relay.example.com"]
vnc_port = "5####"
sftp_port = "4####"
[[rule.account]]
username = "user"
remote_dir = "/"
"#,
        )
        .unwrap()
    }

    #[derive(Default)]
    struct Memory(HashMap<String, String>);

    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn migration_merges_sftp_profiles_into_vnc_hosts() {
        let mut list = HostList::default();
        list.migrate(
            &[
                saved("Office", "Box.Example.com", 5900),
                saved("Lab", "lab.example.com", 5901),
            ],
            &[
                sftp("box.example.com", "alice", 22, "/srv"),
                sftp("box.example.com", "bob", 22, "/home/bob"),
                sftp("files.example.com", "carol", 2222, "/data"),
            ],
            &Rules::default(),
        );
        let hosts = list.hosts();
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0].nickname, "Office");
        // The legacy profiles' port is stored, not left to the defaults.
        assert_eq!(hosts[0].sftp_port, Some(22));
        let users: Vec<_> = hosts[0]
            .accounts
            .iter()
            .map(|a| a.username.as_str())
            .collect();
        assert_eq!(users, ["alice", "bob"]);
        assert_eq!(hosts[0].accounts[0].remote_dir, "/srv");
        assert!(hosts[1].accounts.is_empty());
        assert_eq!(hosts[2].nickname, "files.example.com:2222");
        assert_eq!(hosts[2].vnc_port, DEFAULT_VNC_PORT);
        assert_eq!(hosts[2].sftp_port, Some(2222));
        assert_eq!(hosts[2].accounts[0].username, "carol");
        assert_eq!(list.saved_connections().len(), 3);
    }

    #[test]
    fn migration_pins_an_unusual_port_on_the_single_match() {
        let mut list = HostList::default();
        list.migrate(
            &[saved("NAS", "nas.example.com", 5900)],
            &[sftp("nas.example.com", "admin", 2200, "/")],
            &Rules::default(),
        );
        assert_eq!(list.hosts().len(), 1);
        assert_eq!(list.hosts()[0].sftp_port, Some(2200));
    }

    #[test]
    fn migration_uses_rules_to_pick_the_relay_device() {
        let rules = relay_rules();
        let mut list = HostList::default();
        list.migrate(
            &[
                saved("Device A", "relay.example.com", 51111),
                saved("Device B", "relay.example.com", 52222),
            ],
            &[
                sftp("relay.example.com", "tech", 42222, "/opt"),
                sftp("relay.example.com", "tech", 43333, "/"),
            ],
            &rules,
        );
        let hosts = list.hosts();
        assert!(hosts[0].accounts.is_empty());
        assert_eq!(hosts[0].sftp_port, None);
        assert_eq!(hosts[1].accounts[0].username, "tech");
        // The rule picked the host; the profile's port is stored on it.
        assert_eq!(hosts[1].sftp_port, Some(42222));
        // No VNC entry for 43333: a new host whose VNC port the rule derives.
        assert_eq!(hosts[2].vnc_port, 53333);
        assert_eq!(hosts[2].sftp_port, Some(43333));
        // Without the rules the accounts keep their endpoints.
        assert_eq!(hosts[1].effective_sftp_port(&Rules::default()), 42222);
        assert_eq!(hosts[2].effective_sftp_port(&Rules::default()), 43333);
    }

    #[test]
    fn migration_is_idempotent() {
        let saved_list = [
            saved("Office", "box.example.com", 5900),
            saved("Office", "other.example.com", 5900),
        ];
        let sftp_list = [
            sftp("box.example.com", "alice", 22, "/"),
            sftp("new.example.com", "dave", 22, "/"),
        ];
        let mut once = HostList::default();
        once.migrate(&saved_list, &sftp_list, &Rules::default());
        let snapshot = once.hosts().to_vec();
        once.migrate(&saved_list, &sftp_list, &Rules::default());
        assert_eq!(once.hosts(), snapshot);
        // The clashing nickname was kept, renamed.
        assert_eq!(snapshot[1].nickname, "Office (2)");
        assert_eq!(snapshot.len(), 3);
    }

    #[test]
    fn migration_keeps_literal_numbered_nicknames() {
        // "Desk (2)" is a real nickname here, and the second "Desk" is renamed
        // to "Desk (3)" around it. Re-running must neither skip nor duplicate.
        let saved_list = [
            saved("Desk", "a.example.com", 5900),
            saved("Desk (2)", "b.example.com", 5900),
            saved("Desk", "c.example.com", 5900),
            saved("Desk (2)", "a.example.com", 5900),
        ];
        let mut list = HostList::default();
        list.migrate(&saved_list, &[], &Rules::default());
        let names: Vec<_> = list.hosts().iter().map(|h| h.nickname.as_str()).collect();
        assert_eq!(names, ["Desk", "Desk (2)", "Desk (3)", "Desk (2) (2)"]);
        let snapshot = list.hosts().to_vec();
        list.migrate(&saved_list, &[], &Rules::default());
        list.migrate(&saved_list, &[], &Rules::default());
        assert_eq!(list.hosts(), snapshot);
    }

    #[test]
    fn load_migrates_only_without_hosts_key_and_store_writes_both() {
        let mut storage = Memory::default();
        eframe::set_value(
            &mut storage,
            SAVED_CONNECTIONS_KEY,
            &vec![saved("A", "a.example.com", 5900)],
        );
        storage.set_string(
            SFTP_WORKSPACE_KEY,
            r#"(profiles: [(host: "a.example.com", username: "u", port: 22, remote: "/x")], host_keys: {})"#
                .into(),
        );
        let mut list = HostList::load(Some(&storage), &Rules::default());
        assert!(!list.take_dirty());
        assert_eq!(list.hosts()[0].accounts[0].remote_dir, "/x");

        list.save_vnc("B", "b.example.com", 5901);
        list.store(&mut storage);
        let written: Vec<SavedConnection> =
            eframe::get_value(&storage, SAVED_CONNECTIONS_KEY).unwrap();
        assert_eq!(written.len(), 2);
        assert_eq!(
            (written[1].host.as_str(), written[1].port),
            ("b.example.com", 5901)
        );

        // With the hosts key present, the legacy lists are not merged again:
        // a host deleted here must not come back from them.
        list.remove("A");
        list.store(&mut storage);
        let reloaded = HostList::load(Some(&storage), &Rules::default());
        assert_eq!(reloaded.hosts().len(), 1);
        assert_eq!(reloaded.hosts()[0].nickname, "B");
    }

    #[test]
    fn saving_vnc_on_another_host_name_leaves_sftp_accounts_behind() {
        let mut host = HostProfile::new("Office", "box.example.com", 5900);
        host.accounts.push(SftpAccount {
            username: "alice".into(),
            ..Default::default()
        });
        host.sftp_port = Some(2222);
        let mut list = HostList::from_hosts(vec![host]);
        assert_eq!(
            list.save_vnc("Office", "box2.example.com", 5901).as_deref(),
            Some("Office (2)")
        );
        let host = list.get("Office").unwrap();
        assert_eq!(
            (host.host.as_str(), host.vnc_port),
            ("box2.example.com", 5901)
        );
        assert_eq!(host.sftp_port, None);
        assert!(host.accounts.is_empty());
        // The accounts stayed with the old host name, on their own entry.
        let old = list.get("Office (2)").unwrap();
        assert_eq!((old.host.as_str(), old.vnc_port), ("box.example.com", 5900));
        assert_eq!(old.sftp_port, Some(2222));
        assert_eq!(old.accounts.len(), 1);
        assert_eq!(list.saved_connections().len(), 2);
        assert!(list.take_dirty());
        assert!(!list.take_dirty());
    }

    #[test]
    fn saving_vnc_on_the_same_host_name_keeps_sftp_accounts() {
        let mut host = HostProfile::new("Office", "box.example.com", 5900);
        host.accounts.push(SftpAccount {
            username: "alice".into(),
            ..Default::default()
        });
        host.sftp_port = Some(2222);
        let mut list = HostList::from_hosts(vec![host]);
        assert_eq!(list.save_vnc("Office", "BOX.example.com", 5901), None);
        assert_eq!(list.hosts().len(), 1);
        let host = list.get("Office").unwrap();
        assert_eq!((host.vnc_port, host.sftp_port), (5901, Some(2222)));
        assert_eq!(host.accounts.len(), 1);
        // A host without SFTP data is simply overwritten.
        let mut list = HostList::from_hosts(vec![HostProfile::new("A", "a.example.com", 5900)]);
        assert_eq!(list.save_vnc("A", "b.example.com", 5900), None);
        assert_eq!(list.hosts().len(), 1);
    }

    #[test]
    fn save_sftp_updates_or_adds() {
        let rules = relay_rules();
        let mut list =
            HostList::from_hosts(vec![HostProfile::new("Dev", "relay.example.com", 51234)]);
        let account = |name: &str, dir: &str| SftpAccount {
            username: name.into(),
            remote_dir: dir.into(),
            local_dir: "/tmp".into(),
        };
        // Reaches the host through the rule-derived port: no explicit port.
        let saved_to = list.save_sftp(None, "RELAY.example.com", 41234, account("u", "/a"), &rules);
        assert_eq!(saved_to, "Dev");
        assert_eq!(list.get("Dev").unwrap().sftp_port, None);
        // Same user again replaces the account.
        list.save_sftp(
            Some("Dev"),
            "relay.example.com",
            41234,
            account("u", "/b"),
            &rules,
        );
        let dev = list.get("Dev").unwrap();
        assert_eq!(dev.accounts.len(), 1);
        assert_eq!(dev.accounts[0].remote_dir, "/b");
        // Another port is another endpoint: the selected host's accounts
        // keep their port, and the account goes to a host of its own.
        let saved_to = list.save_sftp(
            Some("Dev"),
            "relay.example.com",
            2222,
            account("v", "/"),
            &rules,
        );
        assert_eq!(saved_to, "relay.example.com:2222");
        assert_eq!(list.get("Dev").unwrap().sftp_port, None);
        assert_eq!(list.get("Dev").unwrap().accounts.len(), 1);
        assert_eq!(list.get(&saved_to).unwrap().sftp_port, Some(2222));
        // Saving there again finds that host by its endpoint.
        let again = list.save_sftp(None, "relay.example.com", 2222, account("x", "/"), &rules);
        assert_eq!(again, saved_to);
        assert_eq!(list.get(&saved_to).unwrap().accounts.len(), 2);
        // A selected host not used for SFTP yet takes the port.
        list.save_vnc("Spare", "relay.example.com", 5900);
        let spare = list.save_sftp(
            Some("Spare"),
            "relay.example.com",
            2200,
            account("y", "/"),
            &rules,
        );
        assert_eq!(spare, "Spare");
        assert_eq!(list.get("Spare").unwrap().sftp_port, Some(2200));
        // An unknown endpoint becomes a new host.
        let saved_to = list.save_sftp(
            None,
            "files.example.com",
            22,
            account("w", "/"),
            &Rules::default(),
        );
        assert_eq!(saved_to, "files.example.com");
        assert_eq!(list.get("files.example.com").unwrap().sftp_port, None);
        assert!(list.remove_account("Dev", "u"));
        assert!(!list.remove_account("Dev", "u"));
    }

    #[test]
    fn lookups_and_defaults() {
        let rules = relay_rules();
        let list = HostList::from_hosts(vec![
            HostProfile::new("A", "relay.example.com", 51111),
            HostProfile::new("B", "relay.example.com", 52222),
        ]);
        assert_eq!(
            list.find_vnc("Relay.Example.com", 52222).unwrap().nickname,
            "B"
        );
        assert!(list.find_vnc("relay.example.com", 5900).is_none());
        assert_eq!(
            list.find_sftp("relay.example.com", 42222, &rules)
                .unwrap()
                .nickname,
            "B"
        );
        let defaults = list.get("A").unwrap().accounts_or_defaults(&rules);
        assert_eq!(defaults[0].username, "user");
        assert!(rule_accounts(&rules, "relay.example.com", Port::Sftp(22)).is_empty());
    }

    #[test]
    fn removal_and_nicknames() {
        let mut list = HostList::from_hosts(vec![HostProfile::new("A", "a.example.com", 5900)]);
        assert_eq!(list.unique_nickname("A"), "A (2)");
        assert_eq!(list.unique_nickname(" "), "Host");
        assert!(list.remove("A").is_some());
        assert!(list.remove("A").is_none());
        assert!(list.saved_connections().is_empty());
    }
}
