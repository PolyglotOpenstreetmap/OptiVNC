//! Hosts supplied by another program (`hosts.toml`, see `docs/HOSTS.md`).
//!
//! A program that manages a site's machines can tell OptiVNC about them:
//! a name for each and every address it is reached at. OptiVNC only reads
//! the file and merges it into its own saved hosts; it never writes it. No
//! password belongs in it.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::hosts::HostAddress;

/// File name of the hosts file inside OptiVNC's configuration directory.
pub const HOSTS_FILE: &str = "hosts.toml";

/// One machine: a name and its addresses, the main one first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvidedHost {
    pub name: String,
    #[serde(rename = "address", deserialize_with = "strict_addresses")]
    pub addresses: Vec<HostAddress>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HostsFile {
    #[serde(default, rename = "host")]
    hosts: Vec<ProvidedHost>,
}

/// An address as read from the file: unknown keys (a password, say) are
/// errors here, which the stored [`HostAddress`] does not check.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictAddress {
    host: String,
    vnc_port: u16,
    #[serde(default)]
    sftp_port: Option<u16>,
}

fn strict_addresses<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<HostAddress>, D::Error> {
    let addresses = Vec::<StrictAddress>::deserialize(deserializer)?;
    Ok(addresses
        .into_iter()
        .map(|address| HostAddress {
            host: address.host,
            vnc_port: address.vnc_port,
            sftp_port: address.sftp_port,
            vnc_guessed: false,
        })
        .collect())
}

/// Parse and validate the text of a hosts file.
pub fn parse(text: &str) -> Result<Vec<ProvidedHost>, String> {
    let file: HostsFile = toml::from_str(text).map_err(|error| error.to_string())?;
    for (index, host) in file.hosts.iter().enumerate() {
        let label = format!("host {} (\"{}\")", index + 1, host.name);
        if host.name.trim().is_empty() {
            return Err(format!("{label}: the name is empty"));
        }
        if host.addresses.is_empty() {
            return Err(format!("{label}: it has no address"));
        }
        for address in &host.addresses {
            let name = address.host.trim();
            if name.is_empty() || name.chars().any(char::is_whitespace) {
                return Err(format!("{label}: \"{}\" is not a host name", address.host));
            }
            if address.vnc_port == 0 || address.sftp_port == Some(0) {
                return Err(format!("{label}: {name} has port 0"));
            }
        }
    }
    Ok(file.hosts)
}

/// Load the hosts file at `path`. A missing file means no hosts.
pub fn load(path: &Path) -> Result<Vec<ProvidedHost>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
    }
}

/// The text of a hosts file holding `hosts`, for the program that writes
/// it. `Err` when they would not pass [`parse`].
pub fn to_text(hosts: &[ProvidedHost]) -> Result<String, String> {
    let text = toml::to_string(&HostsFile {
        hosts: hosts.to_vec(),
    })
    .map_err(|error| error.to_string())?;
    parse(&text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"
[[host]]
name = "Tower \"north\""

[[host.address]]
host = "relay.example.com"
vnc_port = 50306
sftp_port = 40306

[[host.address]]
host = "10.1.2.3"
vnc_port = 5900
"#;

    #[test]
    fn a_hosts_file_reads_back_as_written() {
        let hosts = parse(TEXT).unwrap();
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "Tower \"north\"");
        assert_eq!(hosts[0].addresses[0].sftp_port, Some(40306));
        assert_eq!(hosts[0].addresses[1].sftp_port, None);
        assert_eq!(parse(&to_text(&hosts).unwrap()).unwrap(), hosts);
        assert_eq!(parse("").unwrap(), Vec::new());
        assert_eq!(to_text(&[]).map(|text| parse(&text)), Ok(Ok(Vec::new())));
    }

    #[test]
    fn unusable_entries_are_refused_with_the_host_named() {
        let bad = |text: &str| parse(text).unwrap_err();
        assert!(bad("[[host]]\nname = \"A\"\n").contains("missing field"));
        assert!(bad("[[host]]\nname = \"A\"\naddress = []\n").contains("no address"));
        let with = |address: &str| format!("[[host]]\nname = \"A\"\n[[host.address]]\n{address}\n");
        assert!(bad(&with("host = \" \"\nvnc_port = 5900")).contains("host 1 (\"A\")"));
        assert!(bad(&with("host = \"a\"\nvnc_port = 0")).contains("port 0"));
        assert!(bad(&with("host = \"a\"\nvnc_port = 5900\npassword = \"x\"")).contains("password"));
        assert!(
            bad("[[host]]\nname = \"\"\n[[host.address]]\nhost = \"a\"\nvnc_port = 1\n")
                .contains("name is empty")
        );
    }
}
