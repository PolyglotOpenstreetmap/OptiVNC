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

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::connections::SavedConnection;
use crate::rules::{Port, Rules};

pub const HOSTS_KEY: &str = "hosts";
/// The last stored list that could not be read in full, as it was.
pub const DAMAGED_KEY: &str = "hosts_damaged";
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

/// One address of a saved host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostAddress {
    pub host: String,
    pub vnc_port: u16,
    /// `None` takes the port from the rules, else [`DEFAULT_SFTP_PORT`].
    #[serde(default)]
    pub sftp_port: Option<u16>,
    /// The VNC port is only a guess: the address came from a host created
    /// from SFTP and no VNC connection was ever saved for it. For the main
    /// address this mirrors [`HostProfile::vnc_saved`]; it stays with the
    /// address when another one is made the main one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vnc_guessed: bool,
}

impl HostAddress {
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

    fn is_vnc(&self, host: &str, vnc_port: u16) -> bool {
        self.vnc_port == vnc_port && same_host(&self.host, host)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProfile {
    /// Stable identity, kept through renames and when a host name change
    /// splits the record. 0 (records stored without one) is replaced by a
    /// fresh id when the list is loaded; [`HostList`] assigns all ids.
    #[serde(default)]
    pub id: u64,
    pub nickname: String,
    pub host: String,
    pub vnc_port: u16,
    /// Whether a VNC connection was saved for this host (a VNC save, or a
    /// `saved_connections` entry migrated in). Only such hosts are exported
    /// to `saved_connections`; for the others `vnc_port` is just the port
    /// the rules or the default gave when the host was created from SFTP.
    /// Records stored without the flag count as VNC hosts, as they were all
    /// exported when they were written.
    #[serde(default = "vnc_saved_default")]
    pub vnc_saved: bool,
    /// `None` takes the port from the rules, else [`DEFAULT_SFTP_PORT`].
    #[serde(default)]
    pub sftp_port: Option<u16>,
    #[serde(default)]
    pub accounts: Vec<SftpAccount>,
    /// Other addresses the same machine is reached at (another network, a
    /// relay, a local name). `host`, `vnc_port` and `sftp_port` above are
    /// its main address; the accounts belong to the machine, whichever
    /// address is used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_addresses: Vec<HostAddress>,
    /// The `saved_connections` nickname a migrated entry came from, before
    /// any renaming to avoid a clash. Only migration reads it.
    #[serde(skip)]
    legacy_nickname: Option<String>,
}

/// The host a delete prompt was opened for, as it was then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownHost {
    pub id: u64,
    pub nickname: String,
    host: String,
    vnc_port: u16,
}

fn vnc_saved_default() -> bool {
    true
}

/// `host` without the brackets an IPv6 address may be written in.
pub(crate) fn bare(host: &str) -> &str {
    let host = host.trim();
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

/// Whether two hosts are the same: the same IP address however it is
/// written, with or without brackets, or the same name apart from case.
pub fn same_host(a: &str, b: &str) -> bool {
    let (a, b) = (bare(a), bare(b));
    match (a.parse::<IpAddr>(), b.parse::<IpAddr>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

impl HostProfile {
    /// A host with a saved VNC connection; see [`Self::vnc_saved`].
    pub fn new(nickname: impl Into<String>, host: impl Into<String>, vnc_port: u16) -> Self {
        Self {
            id: 0,
            nickname: nickname.into(),
            host: host.into(),
            vnc_port,
            vnc_saved: true,
            sftp_port: None,
            accounts: Vec::new(),
            other_addresses: Vec::new(),
            legacy_nickname: None,
        }
    }

    /// The main address.
    pub fn main_address(&self) -> HostAddress {
        HostAddress {
            host: self.host.clone(),
            vnc_port: self.vnc_port,
            sftp_port: self.sftp_port,
            vnc_guessed: !self.vnc_saved,
        }
    }

    /// Every address of the machine, the main one first.
    pub fn addresses(&self) -> impl Iterator<Item = HostAddress> + '_ {
        std::iter::once(self.main_address()).chain(self.other_addresses.iter().cloned())
    }

    /// The address with this VNC endpoint, if the machine has one.
    pub fn vnc_address(&self, host: &str, vnc_port: u16) -> Option<HostAddress> {
        self.addresses()
            .find(|address| address.is_vnc(host, vnc_port))
    }

    /// The address with this VNC endpoint, when a VNC connection was saved
    /// for it: not the address of a host created from SFTP, whose VNC port
    /// is only a guess, wherever that address stands now.
    pub fn saved_vnc_address(&self, host: &str, vnc_port: u16) -> Option<HostAddress> {
        self.vnc_address(host, vnc_port)
            .filter(|address| !address.vnc_guessed)
    }

    /// What a delete prompt shows of this host (see [`HostList::remove_exact`]).
    pub fn shown(&self) -> ShownHost {
        ShownHost {
            id: self.id,
            nickname: self.nickname.clone(),
            host: self.host.clone(),
            vnc_port: self.vnc_port,
        }
    }

    /// The address whose SFTP port (explicit or from the rules) is this
    /// endpoint's, if the machine has one.
    pub fn sftp_address(&self, host: &str, sftp_port: u16, rules: &Rules) -> Option<HostAddress> {
        self.addresses().find(|address| {
            same_host(&address.host, host) && address.effective_sftp_port(rules) == sftp_port
        })
    }

    /// The SFTP port of the main address: the explicit one, else the
    /// rules', else 22.
    pub fn effective_sftp_port(&self, rules: &Rules) -> u16 {
        self.main_address().effective_sftp_port(rules)
    }

    /// The SFTP port that goes with the VNC endpoint `host:vnc_port` of
    /// this machine; the main address's when it has no such endpoint.
    pub fn sftp_port_at(&self, host: &str, vnc_port: u16, rules: &Rules) -> u16 {
        self.vnc_address(host, vnc_port)
            .unwrap_or_else(|| self.main_address())
            .effective_sftp_port(rules)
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
                    local_dir: crate::rules::expand_home(&account.local_dir),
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
    /// Next id to hand out; never reuses one of this run.
    next_id: u64,
    /// The stored text, when not all of it could be read.
    damaged: Option<String>,
    /// What to tell the user about that.
    problem: Option<String>,
}

impl HostList {
    /// Missing (0) or duplicate ids get fresh ones.
    pub fn from_hosts(hosts: Vec<HostProfile>) -> Self {
        let mut list = Self {
            next_id: hosts.iter().map(|host| host.id).max().unwrap_or(0) + 1,
            hosts: Vec::new(),
            connections: Vec::new(),
            dirty: false,
            damaged: None,
            problem: None,
        };
        for host in hosts {
            list.push_host(host);
        }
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
        if let Some(text) = storage.get_string(HOSTS_KEY) {
            return Self::salvage(text, &saved, &sftp, rules);
        }
        let mut list = Self::default();
        list.migrate(&saved, &sftp, rules);
        list.dirty = false;
        list
    }

    /// The readable hosts of a stored list, and of the others the VNC
    /// connections, which are stored a second time as `saved`.
    fn salvage(
        text: String,
        saved: &[SavedConnection],
        sftp: &[LegacySftpProfile],
        rules: &Rules,
    ) -> Self {
        let entries: Vec<Box<ron::value::RawValue>> = ron::from_str(&text).unwrap_or_default();
        let hosts: Vec<HostProfile> = entries
            .iter()
            .filter_map(|entry| ron::from_str(entry.get_ron()).ok())
            .collect();
        let lost = entries.len() - hosts.len();
        let none_readable = hosts.is_empty();
        let mut list = Self::from_hosts(hosts);
        for connection in saved {
            // By nickname too: one server can be saved under two.
            let present = list.hosts.iter().any(|host| {
                host.nickname == connection.nickname
                    && same_host(&host.host, &connection.host)
                    && host.vnc_port == connection.port
            });
            if !present {
                let nickname = list.unique_nickname(&connection.nickname);
                list.push_host(HostProfile::new(nickname, &connection.host, connection.port));
            }
        }
        // Not beside readable hosts: it could bring deleted accounts back.
        if none_readable {
            list.migrate(&[], sftp, rules);
        }
        list.refresh();
        list.dirty = false;
        let what = if entries.is_empty() {
            "The list of saved servers".to_string()
        } else {
            format!("{lost} of the {} saved servers", entries.len())
        };
        list.problem = Some(format!(
            "{what} could not be read. Check the list: SFTP accounts and other addresses may be \
             missing. The old list is kept in the settings file as \"{DAMAGED_KEY}\"."
        ));
        list.damaged = Some(text);
        list
    }

    /// What the user should know about how the list was loaded.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Write the list and the derived `saved_connections`.
    pub fn store(&self, storage: &mut dyn eframe::Storage) {
        if let Some(text) = &self.damaged {
            storage.set_string(DAMAGED_KEY, text.clone());
        }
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
                self.push_host(host);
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
            // Created from SFTP: its VNC port is a guess, not a saved one.
            host.vnc_saved = false;
            host.sftp_port = Some(profile.port);
            host.accounts.push(account);
            self.push_host(host);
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

    pub fn get_id(&self, id: u64) -> Option<&HostProfile> {
        self.hosts.iter().find(|host| host.id == id)
    }

    /// Append `host`, giving it a fresh id unless it has an unused one.
    fn push_host(&mut self, mut host: HostProfile) -> usize {
        if host.id == 0 || self.get_id(host.id).is_some() {
            host.id = self.fresh_id();
        }
        self.next_id = self.next_id.max(host.id + 1);
        self.hosts.push(host);
        self.hosts.len() - 1
    }

    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// The first host with a VNC connection saved for this endpoint, at any
    /// of its addresses. A host created from SFTP is not one: its VNC port
    /// is a guess (see [`HostProfile::vnc_saved`]).
    pub fn find_vnc(&self, host: &str, vnc_port: u16) -> Option<&HostProfile> {
        self.hosts
            .iter()
            .find(|profile| profile.saved_vnc_address(host, vnc_port).is_some())
    }

    /// The host to take SFTP settings from for this VNC endpoint: the one
    /// saved for it, else the first created from SFTP whose guessed VNC
    /// port is this one. A guess never comes before a saved connection.
    pub fn find_vnc_or_guessed(&self, host: &str, vnc_port: u16) -> Option<&HostProfile> {
        self.find_vnc(host, vnc_port).or_else(|| {
            self.hosts
                .iter()
                .find(|profile| profile.vnc_address(host, vnc_port).is_some())
        })
    }

    /// The first host one of whose addresses has this SFTP endpoint (the
    /// port explicit or from the rules).
    pub fn find_sftp(&self, host: &str, sftp_port: u16, rules: &Rules) -> Option<&HostProfile> {
        self.hosts
            .iter()
            .find(|profile| profile.sftp_address(host, sftp_port, rules).is_some())
    }

    /// The saved host a `.vnc` file with this name belongs to: the first
    /// one with an address that a rule's file-name marker points at (see
    /// [`crate::rules::Rule::vnc_port_for_file`]).
    pub fn find_for_vnc_file(&self, file_name: &str, rules: &Rules) -> Option<&HostProfile> {
        rules.vnc_ports_for_file(file_name).find_map(|(rule, port)| {
            self.hosts.iter().find(|profile| {
                profile
                    .addresses()
                    .any(|address| address.vnc_port == port && rule.matches_host(&address.host))
            })
        })
    }

    /// The SFTP port of the first saved address on the host name `host`.
    pub fn sftp_port_on(&self, host: &str, rules: &Rules) -> Option<u16> {
        self.hosts
            .iter()
            .flat_map(HostProfile::addresses)
            .find(|address| same_host(&address.host, host))
            .map(|address| address.effective_sftp_port(rules))
    }

    /// Record `host:vnc_port` as another address of the machine saved as
    /// host `id`. Nothing changes when it already is one of its addresses.
    /// Refused when the endpoint is an address of another saved host: one
    /// endpoint names one machine.
    pub fn add_address(
        &mut self,
        id: u64,
        host: &str,
        vnc_port: u16,
        sftp_port: Option<u16>,
    ) -> Result<(), String> {
        let host = host.trim();
        if host.is_empty() {
            return Err("An address needs a host name.".into());
        }
        if let Some(owner) = self.find_vnc(host, vnc_port) {
            return if owner.id == id {
                Ok(())
            } else {
                Err(format!(
                    "{host}:{vnc_port} is already an address of \"{}\".",
                    owner.nickname
                ))
            };
        }
        let Some(profile) = self.hosts.iter_mut().find(|h| h.id == id) else {
            return Err("That host is no longer in the list.".into());
        };
        // Its main address, whose port was only a guess: saved from now on.
        // Earlier versions listed it a second time instead.
        if profile.main_address().is_vnc(host, vnc_port) {
            profile.vnc_saved = true;
            let (same, others) = std::mem::take(&mut profile.other_addresses)
                .into_iter()
                .partition::<Vec<_>, _>(|address| address.is_vnc(host, vnc_port));
            profile.other_addresses = others;
            // An SFTP port of its own is kept: as the main address's when
            // nothing uses that yet, else beside it, as the saved accounts
            // belong to the port they were saved with.
            for port in same.iter().filter_map(|address| address.sftp_port).chain(sftp_port) {
                if profile.sftp_port.is_none() && profile.accounts.is_empty() {
                    profile.sftp_port = Some(port);
                }
                let known = profile
                    .addresses()
                    .any(|address| address.is_vnc(host, vnc_port) && address.sftp_port == Some(port));
                if !known {
                    profile.other_addresses.push(HostAddress {
                        host: host.to_string(),
                        vnc_port,
                        sftp_port: Some(port),
                        vnc_guessed: false,
                    });
                }
            }
            self.refresh();
            return Ok(());
        }
        // One of its other addresses whose port was only a guess (the
        // former main address of a host created from SFTP): added on
        // purpose now, so it counts as saved.
        match profile
            .other_addresses
            .iter_mut()
            .find(|address| address.is_vnc(host, vnc_port))
        {
            Some(guessed) => guessed.vnc_guessed = false,
            None => profile.other_addresses.push(HostAddress {
                host: host.to_string(),
                vnc_port,
                sftp_port,
                vnc_guessed: false,
            }),
        }
        self.refresh();
        Ok(())
    }

    /// Take in hosts another program supplied. A supplied host that shares
    /// an address with a saved one is that saved host: it keeps its
    /// nickname and gains the addresses it lacks. One that shares none is
    /// added under its name (made unique). An address that already belongs
    /// to a different saved host stays there. Nothing is ever removed or
    /// renamed, so merging the same hosts again changes nothing. Returns
    /// how many hosts and how many addresses of existing hosts were added.
    pub fn merge_provided(&mut self, provided: &[crate::provided_hosts::ProvidedHost]) -> (usize, usize) {
        let (mut hosts, mut addresses) = (0, 0);
        for host in provided {
            let owner = host
                .addresses
                .iter()
                .find_map(|a| self.find_vnc(&a.host, a.vnc_port))
                .map(|profile| profile.id);
            let (id, created) = match owner {
                Some(id) => (id, false),
                None => {
                    let Some(first) = host.addresses.first() else {
                        continue;
                    };
                    let nickname = self.unique_nickname(&host.name);
                    let mut profile = HostProfile::new(nickname, first.host.trim(), first.vnc_port);
                    profile.sftp_port = first.sftp_port;
                    let index = self.push_host(profile);
                    hosts += 1;
                    (self.hosts[index].id, true)
                }
            };
            for address in &host.addresses {
                if self.find_vnc(&address.host, address.vnc_port).is_none()
                    && self
                        .add_address(id, &address.host, address.vnc_port, address.sftp_port)
                        .is_ok()
                    && !created
                {
                    addresses += 1;
                }
            }
        }
        if hosts + addresses > 0 {
            self.refresh();
        }
        (hosts, addresses)
    }

    /// Forget one of the other addresses of host `id` (never the main one).
    /// Returns whether it existed.
    pub fn remove_address(&mut self, id: u64, host: &str, vnc_port: u16) -> bool {
        let Some(profile) = self.hosts.iter_mut().find(|h| h.id == id) else {
            return false;
        };
        let before = profile.other_addresses.len();
        profile
            .other_addresses
            .retain(|address| !address.is_vnc(host, vnc_port));
        let removed = profile.other_addresses.len() != before;
        if removed {
            self.refresh();
        }
        removed
    }

    /// Make one of the other addresses of host `id` its main address; the
    /// previous main address becomes one of the others. Whether a VNC
    /// connection was saved goes with each address: a promoted address that
    /// was added on purpose is found as saved, and a guessed one that moves
    /// to the others stays a guess. Returns whether it was one of them.
    pub fn make_main_address(&mut self, id: u64, host: &str, vnc_port: u16) -> bool {
        let Some(profile) = self.hosts.iter_mut().find(|h| h.id == id) else {
            return false;
        };
        let Some(index) = profile
            .other_addresses
            .iter()
            .position(|address| address.is_vnc(host, vnc_port))
        else {
            return false;
        };
        let previous = profile.main_address();
        let chosen = std::mem::replace(&mut profile.other_addresses[index], previous);
        profile.host = chosen.host;
        profile.vnc_port = chosen.vnc_port;
        profile.sftp_port = chosen.sftp_port;
        profile.vnc_saved = !chosen.vnc_guessed;
        self.refresh();
        true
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
    /// existing one's VNC address. An existing host keeps its SFTP port,
    /// accounts and other addresses while its host name stays the same. When the host name
    /// changes, they stay with the old host name instead: they move to a new
    /// entry for the old endpoint, whose nickname is returned. That entry
    /// keeps the record's id, so SFTP tabs associated with it still find
    /// it; the overwritten nickname gets a new id.
    pub fn save_vnc(&mut self, nickname: &str, host: &str, vnc_port: u16) -> Option<String> {
        let mut split_off = None;
        match self.hosts.iter().position(|h| h.nickname == nickname) {
            Some(index) => {
                let existing = &self.hosts[index];
                // One of the machine's other addresses: it is the same
                // machine, so that address just becomes the main one.
                if existing.other_addresses.iter().any(|a| a.is_vnc(host, vnc_port)) {
                    let id = existing.id;
                    self.make_main_address(id, host, vnc_port);
                    self.hosts[index].vnc_saved = true;
                    self.refresh();
                    return None;
                }
                let has_more = existing.sftp_port.is_some()
                    || !existing.accounts.is_empty()
                    || !existing.other_addresses.is_empty();
                if has_more && !same_host(&existing.host, host) {
                    let mut old = existing.clone();
                    old.nickname = self.unique_nickname(nickname);
                    old.legacy_nickname = None;
                    let id = self.fresh_id();
                    let existing = &mut self.hosts[index];
                    existing.id = id;
                    existing.sftp_port = None;
                    existing.accounts.clear();
                    // The other addresses stay with the machine they were
                    // recorded for, like its accounts.
                    existing.other_addresses.clear();
                    split_off = Some(old.nickname.clone());
                    self.hosts.insert(index + 1, old);
                }
                let existing = &mut self.hosts[index];
                existing.host = host.to_string();
                existing.vnc_port = vnc_port;
                existing.vnc_saved = true;
                // The new main address is no longer one of the others.
                existing
                    .other_addresses
                    .retain(|address| !address.is_vnc(host, vnc_port));
            }
            None => {
                self.push_host(HostProfile::new(nickname, host, vnc_port));
            }
        }
        self.refresh();
        split_off
    }

    /// Save an SFTP account. It goes to `selected` when that host already
    /// reaches this SFTP endpoint (host name and port) or has no SFTP port
    /// and accounts yet, else to the host already reaching the endpoint,
    /// else to a new host. A host's port never changes under its existing
    /// accounts, and the port saved to is stored with the address, so a
    /// later change of the rules cannot move the account to another port.
    /// Returns the id of the host saved to.
    pub fn save_sftp(
        &mut self,
        selected: Option<u64>,
        host: &str,
        sftp_port: u16,
        account: SftpAccount,
        rules: &Rules,
    ) -> u64 {
        let reaches = |h: &HostProfile| h.sftp_address(host, sftp_port, rules).is_some();
        let unused = |h: &HostProfile| {
            same_host(&h.host, host) && h.sftp_port.is_none() && h.accounts.is_empty()
        };
        let index = selected
            .and_then(|id| self.hosts.iter().position(|h| h.id == id))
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
            let mut created = HostProfile::new(nickname, host, vnc_port);
            // Created from SFTP: its VNC port is a guess, not a saved one.
            created.vnc_saved = false;
            self.push_host(created)
        });
        let profile = &mut self.hosts[index];
        // Reached through one of its addresses already: that address keeps
        // its port, now stored if it came from the rules. Else the main one
        // takes it.
        let reached = profile
            .sftp_address(host, sftp_port, rules)
            .filter(|address| *address != profile.main_address());
        match reached {
            Some(reached) => {
                for address in &mut profile.other_addresses {
                    if *address == reached {
                        address.sftp_port = Some(sftp_port);
                    }
                }
            }
            None => profile.sftp_port = Some(sftp_port),
        }
        match profile
            .accounts
            .iter_mut()
            .find(|a| a.username == account.username)
        {
            Some(existing) => *existing = account,
            None => profile.accounts.push(account),
        }
        let id = profile.id;
        self.refresh();
        id
    }

    /// Remove one account from a host. Returns whether it existed.
    pub fn remove_account(&mut self, id: u64, username: &str) -> bool {
        let Some(host) = self.hosts.iter_mut().find(|h| h.id == id) else {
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

    /// Remove exactly the record a confirmation prompt showed: the host with
    /// that id, while it still has that nickname and VNC endpoint. Nothing
    /// is removed if it was replaced, renamed, pointed at another endpoint
    /// or deleted in the meantime.
    pub fn remove_exact(&mut self, shown: &ShownHost) -> Option<HostProfile> {
        let index = self.hosts.iter().position(|h| h.shown() == *shown)?;
        let removed = self.hosts.remove(index);
        self.refresh();
        Some(removed)
    }

    fn refresh(&mut self) {
        self.connections = self
            .hosts
            .iter()
            .filter(|host| host.vnc_saved)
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
        // Created from SFTP: listed, but its VNC port is not exported.
        assert!(!hosts[2].vnc_saved);
        assert_eq!(list.saved_connections().len(), 2);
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
    fn one_unreadable_host_does_not_cost_the_others() {
        let mut list = HostList::default();
        list.save_vnc("Desk", "desk.example.com", 5900);
        list.save_vnc("Tower", "tower.example.com", 5907);
        let account = SftpAccount {
            username: "u".into(),
            remote_dir: "/x".into(),
            local_dir: String::new(),
        };
        list.save_sftp(None, "files.example.com", 2222, account, &Rules::default());
        let mut storage = Memory::default();
        list.store(&mut storage);
        assert!(HostList::load(Some(&storage), &Rules::default()).problem().is_none());

        let good = storage.get_string(HOSTS_KEY).unwrap();
        let bad = good.replace("5907", "59070000");
        assert_ne!(good, bad);
        for (text, count) in [(bad.as_str(), 3), (&good[..good.len() / 2], 2)] {
            storage.set_string(HOSTS_KEY, text.into());
            let mut loaded = HostList::load(Some(&storage), &Rules::default());
            assert!(!loaded.take_dirty());
            assert_eq!(loaded.hosts().len(), count);
            assert!(loaded.find_vnc("tower.example.com", 5907).is_some());
            assert!(loaded.problem().unwrap().contains("could not be read"));
            let sftp = loaded.find_sftp("files.example.com", 2222, &Rules::default());
            assert_eq!(sftp.is_some(), count == 3);
            let mut after = Memory::default();
            loaded.store(&mut after);
            assert_eq!(after.get_string(DAMAGED_KEY).as_deref(), Some(text));
        }
    }

    #[test]
    fn a_server_saved_under_two_names_comes_back_under_both() {
        let mut list = HostList::default();
        list.save_vnc("Office", "box.example.com", 5900);
        list.save_vnc("Work", "box.example.com", 5900);
        let mut storage = Memory::default();
        list.store(&mut storage);
        let good = storage.get_string(HOSTS_KEY).unwrap();
        // Neither can be read, or only the second cannot.
        let second = good.rfind("5900").unwrap();
        let one = format!("{}59000000{}", &good[..second], &good[second + 4..]);
        for text in [&good[..good.len() / 3], &one] {
            storage.set_string(HOSTS_KEY, text.into());
            let loaded = HostList::load(Some(&storage), &Rules::default());
            let names: Vec<_> = loaded.hosts().iter().map(|h| h.nickname.as_str()).collect();
            assert_eq!(names, ["Office", "Work"]);
        }
    }

    #[test]
    fn older_sftp_accounts_come_back_only_when_no_host_is_readable() {
        let mut list = HostList::default();
        list.save_vnc("Tower", "tower.example.com", 5907);
        let mut storage = Memory::default();
        for (others, expected) in [(false, true), (true, false)] {
            if others {
                list.save_vnc("Desk", "desk.example.com", 5900);
            }
            list.store(&mut storage);
            let bad = storage.get_string(HOSTS_KEY).unwrap().replace("5907", "59070000");
            storage.set_string(HOSTS_KEY, bad);
            storage.set_string(
                SFTP_WORKSPACE_KEY,
                r#"(profiles: [(host: "a.example.com", username: "u", port: 22, remote: "/x")], host_keys: {})"#
                    .into(),
            );
            let loaded = HostList::load(Some(&storage), &Rules::default());
            let account = loaded.find_sftp("a.example.com", 22, &Rules::default());
            assert_eq!(account.is_some(), expected);
        }
    }

    #[test]
    fn overwriting_a_host_leaves_no_address_of_the_old_machine() {
        let mut list = HostList::default();
        list.save_vnc("Desk", "old.example.com", 5900);
        let id = list.get("Desk").unwrap().id;
        list.add_address(id, "10.0.0.1", 5900, None).unwrap();
        assert_eq!(list.save_vnc("Desk", "new.example.com", 5900).as_deref(), Some("Desk (2)"));
        assert!(list.get("Desk").unwrap().other_addresses.is_empty());
        let old = list.get("Desk (2)").unwrap();
        assert_eq!((old.id, old.host.as_str()), (id, "old.example.com"));
        assert!(old.vnc_address("10.0.0.1", 5900).is_some());
    }

    #[test]
    fn a_guessed_main_address_that_is_added_counts_as_saved() {
        let mut list = HostList::default();
        let account = SftpAccount {
            username: "u".into(),
            remote_dir: String::new(),
            local_dir: String::new(),
        };
        let id = list.save_sftp(None, "10.1.2.3", 22, account, &Rules::default());
        assert!(list.find_vnc("10.1.2.3", 5900).is_none());
        // As an earlier version left it.
        list.hosts[0].other_addresses.push(HostAddress {
            host: "10.1.2.3".into(),
            vnc_port: 5900,
            sftp_port: None,
            vnc_guessed: false,
        });
        list.add_address(id, "10.1.2.3", 5900, None).unwrap();
        assert_eq!(list.hosts()[0].addresses().count(), 1);
        assert_eq!(list.find_vnc("10.1.2.3", 5900).map(|host| host.id), Some(id));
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
    fn an_ipv6_host_is_found_however_its_address_is_written() {
        let hosts = HostList::from_hosts(vec![HostProfile::new("Lab", "2001:DB8:0::1", 5900)]);
        for address in ["2001:db8::1", "[2001:db8:0:0::1]", " 2001:DB8:0::1 "] {
            assert!(hosts.find_vnc(address, 5900).is_some(), "{address}");
        }
        assert!(hosts.find_vnc("2001:db8::2", 5900).is_none());
        assert!(same_host("Box.example.com", "box.EXAMPLE.com"));
        assert!(!same_host("fe80::1%1", "fe80::1%2"));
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
        let name = |list: &HostList, id| list.get_id(id).unwrap().nickname.clone();
        let dev = list.get("Dev").unwrap().id;
        // Reaches the host through the rule-derived port, which is stored:
        // other rules later leave the account on the port it was saved for.
        let saved_to = list.save_sftp(None, "RELAY.example.com", 41234, account("u", "/a"), &rules);
        assert_eq!(saved_to, dev);
        assert_eq!(list.get("Dev").unwrap().sftp_port, Some(41234));
        assert_eq!(list.get("Dev").unwrap().effective_sftp_port(&Rules::default()), 41234);
        // Same user again replaces the account.
        list.save_sftp(
            Some(dev),
            "relay.example.com",
            41234,
            account("u", "/b"),
            &rules,
        );
        let host = list.get("Dev").unwrap();
        assert_eq!(host.accounts.len(), 1);
        assert_eq!(host.accounts[0].remote_dir, "/b");
        // Another port is another endpoint: the selected host's accounts
        // keep their port, and the account goes to a host of its own.
        let saved_to = list.save_sftp(
            Some(dev),
            "relay.example.com",
            2222,
            account("v", "/"),
            &rules,
        );
        assert_eq!(name(&list, saved_to), "relay.example.com:2222");
        assert_eq!(list.get("Dev").unwrap().sftp_port, Some(41234));
        assert_eq!(list.get("Dev").unwrap().accounts.len(), 1);
        assert_eq!(list.get_id(saved_to).unwrap().sftp_port, Some(2222));
        // Saving there again finds that host by its endpoint.
        let again = list.save_sftp(None, "relay.example.com", 2222, account("x", "/"), &rules);
        assert_eq!(again, saved_to);
        assert_eq!(list.get_id(saved_to).unwrap().accounts.len(), 2);
        // A selected host not used for SFTP yet takes the port.
        list.save_vnc("Spare", "relay.example.com", 5900);
        let spare = list.get("Spare").unwrap().id;
        assert_eq!(
            list.save_sftp(
                Some(spare),
                "relay.example.com",
                2200,
                account("y", "/"),
                &rules
            ),
            spare
        );
        assert_eq!(list.get("Spare").unwrap().sftp_port, Some(2200));
        // An unknown endpoint becomes a new host.
        let saved_to = list.save_sftp(
            None,
            "files.example.com",
            22,
            account("w", "/"),
            &Rules::default(),
        );
        assert_eq!(name(&list, saved_to), "files.example.com");
        assert_eq!(list.get("files.example.com").unwrap().sftp_port, Some(22));
        assert!(list.remove_account(dev, "u"));
        assert!(!list.remove_account(dev, "u"));
    }

    #[test]
    fn only_saved_vnc_connections_are_exported() {
        let rules = relay_rules();
        let mut list = HostList::default();
        list.migrate(
            &[saved("Office", "box.example.com", 5900)],
            &[
                sftp("box.example.com", "alice", 22, "/"),
                sftp("files.example.com", "carol", 2222, "/"),
            ],
            &rules,
        );
        let exported = |list: &HostList| -> Vec<String> {
            list.saved_connections()
                .iter()
                .map(|c| c.nickname.clone())
                .collect()
        };
        // The SFTP-only host is listed, but not exported with a guessed port.
        assert_eq!(list.hosts().len(), 2);
        assert!(!list.get("files.example.com:2222").unwrap().vnc_saved);
        assert_eq!(exported(&list), ["Office"]);
        // Nor is a host created by an SFTP save.
        let account = SftpAccount {
            username: "dave".into(),
            ..Default::default()
        };
        list.save_sftp(None, "relay.example.com", 41234, account, &rules);
        assert_eq!(list.hosts().len(), 3);
        assert_eq!(exported(&list), ["Office"]);
        // Saving a VNC connection under its nickname makes it a VNC host.
        list.save_vnc("relay.example.com:41234", "relay.example.com", 51234);
        assert_eq!(list.hosts().len(), 3);
        assert_eq!(exported(&list), ["Office", "relay.example.com:41234"]);
        // Migration stays idempotent with the flag.
        let mut again = HostList::default();
        let legacy = [saved("Office", "box.example.com", 5900)];
        let profiles = [sftp("files.example.com", "carol", 2222, "/")];
        again.migrate(&legacy, &profiles, &rules);
        let snapshot = again.hosts().to_vec();
        again.migrate(&legacy, &profiles, &rules);
        assert_eq!(again.hosts(), snapshot);
    }

    #[test]
    fn records_stored_without_id_or_vnc_flag_load() {
        let mut storage = Memory::default();
        storage.set_string(
            HOSTS_KEY,
            r#"[(nickname: "A", host: "a.example.com", vnc_port: 5900), (nickname: "B", host: "b.example.com", vnc_port: 5901, sftp_port: Some(2222), accounts: [(username: "u")])]"#
                .into(),
        );
        let list = HostList::load(Some(&storage), &Rules::default());
        let hosts = list.hosts();
        assert_eq!(hosts.len(), 2);
        assert!(hosts.iter().all(|h| h.vnc_saved && h.id != 0));
        assert_ne!(hosts[0].id, hosts[1].id);
        assert_eq!(list.saved_connections().len(), 2);
        // Ids survive a store and load.
        list.store(&mut storage);
        let reloaded = HostList::load(Some(&storage), &Rules::default());
        assert_eq!(reloaded.hosts(), list.hosts());
    }

    #[test]
    fn ids_are_stable_and_unique() {
        let mut list = HostList::from_hosts(vec![
            HostProfile::new("A", "a.example.com", 5900),
            HostProfile::new("B", "b.example.com", 5900),
        ]);
        let b = list.get("B").unwrap().id;
        list.remove("B");
        list.save_vnc("C", "c.example.com", 5900);
        assert_ne!(list.get("C").unwrap().id, b, "an id is not reused in a run");
        // A host name change splits the record: the part with the SFTP
        // accounts keeps the id that associations hold.
        let mut office = HostProfile::new("Office", "box.example.com", 5900);
        office.accounts.push(SftpAccount {
            username: "alice".into(),
            ..Default::default()
        });
        let mut list = HostList::from_hosts(vec![office]);
        let id = list.get("Office").unwrap().id;
        list.save_vnc("Office", "new.example.com", 5900);
        assert_eq!(list.get_id(id).unwrap().nickname, "Office (2)");
        assert_ne!(list.get("Office").unwrap().id, id);
    }

    #[test]
    fn remove_exact_deletes_only_the_record_shown() {
        let mut list = HostList::from_hosts(vec![HostProfile::new("A", "a.example.com", 5900)]);
        let shown = list.get("A").unwrap().shown();
        // "A" was deleted and saved again: a replacement, not the record shown.
        list.remove("A");
        list.save_vnc("A", "other.example.com", 5900);
        assert!(list.remove_exact(&shown).is_none());
        assert_eq!(list.hosts().len(), 1);
        // Overwritten with another endpoint: same id and nickname, but no
        // longer what the prompt showed.
        let shown = list.get("A").unwrap().shown();
        list.save_vnc("A", "b.example.com", 5900);
        assert_eq!(list.get("A").unwrap().id, shown.id);
        assert!(list.remove_exact(&shown).is_none());
        let mut renamed = list.get("A").unwrap().shown();
        renamed.nickname = "B".into();
        assert!(list.remove_exact(&renamed).is_none());
        let current = list.get("A").unwrap().shown();
        assert!(list.remove_exact(&current).is_some());
        assert!(list.is_empty());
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

    /// A relay device that is also reached at a private address.
    fn two_address_list() -> (HostList, u64) {
        let mut list = HostList::from_hosts(vec![
            HostProfile::new("Tower", "relay.example.com", 51234),
            HostProfile::new("Other", "relay.example.com", 52222),
        ]);
        let id = list.get("Tower").unwrap().id;
        list.add_address(id, "10.1.2.3", 5900, None).unwrap();
        (list, id)
    }

    #[test]
    fn any_address_finds_the_one_host_with_its_own_ports() {
        let rules = relay_rules();
        let (list, id) = two_address_list();
        assert_eq!(list.hosts().len(), 2, "an address is not a second host");
        assert_eq!(list.find_vnc("10.1.2.3", 5900).unwrap().id, id);
        assert_eq!(list.find_vnc("relay.example.com", 51234).unwrap().id, id);
        // Each address has its own SFTP port: the relay's from the rules,
        // the private one's the default.
        let tower = list.get_id(id).unwrap();
        assert_eq!(tower.sftp_port_at("relay.example.com", 51234, &rules), 41234);
        assert_eq!(tower.sftp_port_at("10.1.2.3", 5900, &rules), 22);
        assert_eq!(list.find_sftp("10.1.2.3", 22, &rules).unwrap().id, id);
        assert_eq!(list.find_sftp("relay.example.com", 41234, &rules).unwrap().id, id);
        assert!(list.find_sftp("10.1.2.3", 41234, &rules).is_none());
        assert_eq!(list.sftp_port_on("10.1.2.3", &rules), Some(22));
        // Embedders still see one saved connection per host, its main one.
        assert_eq!(list.saved_connections().len(), 2);
        assert_eq!(list.saved_connections()[0].host, "relay.example.com");
    }

    #[test]
    fn saving_the_guessed_main_address_keeps_another_sftp_port() {
        let rules = Rules::default();
        let duplicate = |sftp_port| HostAddress {
            host: "box".into(),
            vnc_port: 5900,
            sftp_port,
            vnc_guessed: false,
        };
        // (accounts saved, listed before, supplied) -> main port, others
        for (account, before, supplied, main, others) in [
            (true, None, Some(2222), 22, 1),
            (true, Some(2222), None, 22, 1),
            (true, Some(2222), Some(2222), 22, 1),
            (true, None, None, 22, 0),
            (false, None, Some(2222), 2222, 0),
        ] {
            let mut profile = HostProfile::new("Box", "box", 5900);
            profile.vnc_saved = false;
            profile.other_addresses.push(duplicate(before));
            if account {
                profile.accounts.push(SftpAccount { username: "u".into(), ..Default::default() });
            }
            let mut list = HostList::from_hosts(vec![profile]);
            let id = list.get("Box").unwrap().id;
            list.add_address(id, "box", 5900, supplied).unwrap();
            let host = list.get_id(id).unwrap();
            assert!(host.vnc_saved);
            assert_eq!(host.effective_sftp_port(&rules), main);
            assert_eq!(host.other_addresses.len(), others);
            if before.or(supplied).is_some() {
                assert!(list.find_sftp("box", 2222, &rules).is_some());
            }
        }
    }

    #[test]
    fn an_endpoint_belongs_to_one_host_only() {
        let (mut list, id) = two_address_list();
        let other = list.get("Other").unwrap().id;
        // Adding it again changes nothing.
        list.take_dirty();
        assert_eq!(list.add_address(id, "10.1.2.3", 5900, None), Ok(()));
        assert!(!list.take_dirty());
        assert_eq!(list.get_id(id).unwrap().other_addresses.len(), 1);
        // Another host cannot claim it, nor another host's main address.
        assert!(list.add_address(other, "10.1.2.3", 5900, None).unwrap_err().contains("Tower"));
        assert!(list.add_address(id, "relay.example.com", 52222, None).is_err());
        assert!(list.add_address(id, " ", 5900, None).is_err());
        assert!(list.add_address(999, "10.9.9.9", 5900, None).is_err());
    }

    #[test]
    fn an_account_saved_at_another_address_goes_to_the_same_host() {
        let rules = relay_rules();
        let (mut list, id) = two_address_list();
        let account = SftpAccount {
            username: "technician".into(),
            ..Default::default()
        };
        assert_eq!(list.save_sftp(None, "10.1.2.3", 22, account, &rules), id);
        let tower = list.get_id(id).unwrap();
        assert_eq!(tower.accounts.len(), 1);
        assert_eq!(tower.sftp_port, None, "the main address keeps its own port");
        assert_eq!(list.hosts().len(), 2);
    }

    #[test]
    fn other_addresses_can_be_promoted_forgotten_and_stored() {
        let (mut list, id) = two_address_list();
        assert!(list.make_main_address(id, "10.1.2.3", 5900));
        let tower = list.get_id(id).unwrap();
        assert_eq!((tower.host.as_str(), tower.vnc_port), ("10.1.2.3", 5900));
        assert_eq!(tower.other_addresses[0].host, "relay.example.com");
        assert_eq!(list.saved_connections()[0].host, "10.1.2.3");
        assert!(!list.make_main_address(id, "10.1.2.3", 5900), "already the main one");

        // Stored and read back; a host without other addresses is written
        // exactly as before.
        let mut storage = Memory::default();
        list.store(&mut storage);
        let text = storage.get_string(HOSTS_KEY).unwrap();
        assert_eq!(text.matches("other_addresses").count(), 1, "{text}");
        let loaded = HostList::load(Some(&storage), &Rules::default());
        assert_eq!(loaded.find_vnc("relay.example.com", 51234).unwrap().id, id);

        assert!(list.remove_address(id, "relay.example.com", 51234));
        assert!(!list.remove_address(id, "relay.example.com", 51234));
        assert!(!list.remove_address(id, "10.1.2.3", 5900), "never the main address");
        assert!(list.find_vnc("relay.example.com", 51234).is_none());
    }

    #[test]
    fn a_promoted_address_is_saved_and_the_guess_it_replaces_is_not() {
        let rules = Rules::default();
        let mut list = HostList::default();
        // Created from SFTP: its VNC port (5900) is only a guess.
        let id = list.save_sftp(None, "files.example.com", 2222, SftpAccount::default(), &rules);
        assert!(list.find_vnc("files.example.com", 5900).is_none());
        list.add_address(id, "10.1.2.3", 5901, None).unwrap();
        assert_eq!(list.find_vnc("10.1.2.3", 5901).unwrap().id, id);

        assert!(list.make_main_address(id, "10.1.2.3", 5901));
        assert_eq!(list.find_vnc("10.1.2.3", 5901).unwrap().id, id, "still found as main");
        assert!(list.find_vnc("files.example.com", 5900).is_none(), "still a guess");
        assert_eq!(list.find_vnc_or_guessed("files.example.com", 5900).unwrap().id, id);
        assert_eq!(list.saved_connections().len(), 1);
        assert_eq!(list.saved_connections()[0].host, "10.1.2.3");
        // The SFTP endpoint of the former main address is kept.
        assert_eq!(list.find_sftp("files.example.com", 2222, &rules).unwrap().id, id);

        // Stored and read back, the guess is still one.
        let mut storage = Memory::default();
        list.store(&mut storage);
        let loaded = HostList::load(Some(&storage), &rules);
        assert!(loaded.find_vnc("files.example.com", 5900).is_none());
        assert_eq!(loaded.find_vnc("10.1.2.3", 5901).unwrap().id, id);

        // And back again: the guess is the main address once more.
        assert!(list.make_main_address(id, "files.example.com", 5900));
        assert!(list.find_vnc("files.example.com", 5900).is_none());
        assert_eq!(list.find_vnc("10.1.2.3", 5901).unwrap().id, id);
        assert!(list.saved_connections().is_empty());

        // Added on purpose while it is one of the others, a guess is saved.
        assert!(list.make_main_address(id, "10.1.2.3", 5901));
        list.add_address(id, "files.example.com", 5900, None).unwrap();
        assert_eq!(list.find_vnc("files.example.com", 5900).unwrap().id, id);
        assert_eq!(list.get_id(id).unwrap().other_addresses.len(), 1);
    }

    #[test]
    fn saving_an_other_address_as_the_vnc_endpoint_does_not_keep_it_twice() {
        let (mut list, id) = two_address_list();
        // With accounts, a changed host name normally splits the entry; one
        // of its own addresses is the same machine and must not.
        list.save_sftp(Some(id), "relay.example.com", 41234, SftpAccount::default(), &relay_rules());
        assert_eq!(list.save_vnc("Tower", "10.1.2.3", 5900), None);
        let tower = list.get_id(id).unwrap();
        assert_eq!(tower.host, "10.1.2.3");
        assert_eq!(tower.accounts.len(), 1);
        assert_eq!(tower.other_addresses.len(), 1);
        assert_eq!(tower.other_addresses[0].host, "relay.example.com");
        assert_eq!(list.hosts().len(), 2);
    }

    #[test]
    fn a_vnc_file_name_finds_the_saved_host_its_number_points_at() {
        let rules = Rules::parse(
            "[[rule]]\nname = \"Relay\"\nhosts = [\"relay.example.com\"]\n\
             vnc_port = \"5####\"\nvnc_file_marker = \"SN\"\n",
        )
        .unwrap();
        let (mut list, id) = two_address_list();
        let found = |list: &HostList, name: &str| {
            list.find_for_vnc_file(name, &rules).map(|host| host.id)
        };
        assert_eq!(found(&list, "Tower SN1234.vnc"), Some(id));
        assert_eq!(found(&list, "SN-9999.vnc"), None, "no such saved host");
        assert_eq!(found(&list, "Tower.vnc"), None);
        // The same port on a host the rule does not cover is another machine.
        list.save_vnc("Elsewhere", "other.example.com", 59999);
        assert_eq!(found(&list, "SN-9999.vnc"), None);
        // Still found once the relay address is no longer the main one.
        list.make_main_address(id, "10.1.2.3", 5900);
        assert_eq!(found(&list, "Tower SN1234.vnc"), Some(id));
        assert_eq!(list.find_for_vnc_file("Tower SN1234.vnc", &Rules::default()), None);
    }

    #[test]
    fn supplied_hosts_join_the_saved_ones_without_duplicates() {
        use crate::provided_hosts::ProvidedHost;
        let address = |host: &str, vnc_port, sftp_port| HostAddress {
            host: host.into(),
            vnc_port,
            sftp_port,
            vnc_guessed: false,
        };
        let provided = vec![
            // Known by its relay address under another nickname.
            ProvidedHost {
                name: "Tower (managed)".into(),
                addresses: vec![
                    address("relay.example.com", 51234, None),
                    address("10.1.2.3", 5900, None),
                    address("tower.local", 5900, Some(2222)),
                    // Belongs to "Other": stays there.
                    address("relay.example.com", 52222, None),
                ],
            },
            ProvidedHost {
                name: "Other".into(),
                addresses: vec![address("10.7.7.7", 5901, Some(22)), address("new.local", 5900, None)],
            },
        ];
        let (mut list, id) = two_address_list();
        assert_eq!(list.merge_provided(&provided), (1, 1));
        let tower = list.get_id(id).unwrap();
        assert_eq!(tower.nickname, "Tower", "a saved host keeps its nickname");
        assert_eq!(tower.other_addresses.len(), 2);
        assert_eq!(tower.sftp_port_at("tower.local", 5900, &Rules::default()), 2222);
        // The name was taken, so the new host gets a unique one.
        let added = list.find_vnc("new.local", 5900).unwrap();
        assert_eq!(added.nickname, "Other (2)");
        assert_eq!((added.host.as_str(), added.sftp_port), ("10.7.7.7", Some(22)));
        assert_eq!(list.hosts().len(), 3);
        assert!(list.take_dirty());

        assert_eq!(list.merge_provided(&provided), (0, 0), "merging again adds nothing");
        assert!(!list.take_dirty());
        assert_eq!(list.hosts().len(), 3);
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

    #[test]
    fn a_guessed_vnc_port_never_hides_a_saved_connection() {
        let account = SftpAccount {
            username: "u".into(),
            ..SftpAccount::default()
        };
        let mut list = HostList::default();
        // Created from SFTP: 5900 is only the default, not a saved endpoint.
        let guessed = list.save_sftp(None, "box.example.com", 2222, account, &Rules::default());
        assert!(list.find_vnc("box.example.com", 5900).is_none());
        assert_eq!(
            list.find_vnc_or_guessed("box.example.com", 5900).map(|h| h.id),
            Some(guessed)
        );
        list.save_vnc("Box", "box.example.com", 5900);
        let saved = list.get("Box").unwrap().id;
        assert_ne!(saved, guessed);
        assert_eq!(list.find_vnc("box.example.com", 5900).map(|h| h.id), Some(saved));
        assert_eq!(
            list.find_vnc_or_guessed("box.example.com", 5900).map(|h| h.id),
            Some(saved)
        );
    }
}
