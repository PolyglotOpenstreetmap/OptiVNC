//! What OptiVNC is started on: a `.vnc` file, or a `vnc://` / `sftp://` link.
//!
//! Links are how other programs (and Windows, through the registered URL
//! protocol) hand a host to OptiVNC without embedding it. They never carry a
//! password: OptiVNC takes it from the keyring or asks for it.

/// A parsed `sftp://[user@]host[:port][/path]` link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpLaunch {
    pub username: Option<String>,
    pub host: String,
    /// `None` takes the port from the saved host or the rules, else 22.
    pub port: Option<u16>,
    /// Absolute remote folder to open instead of the account's own.
    pub path: Option<String>,
}

/// A parsed `vnc://host[:port]` link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VncLaunch {
    pub host: String,
    pub port: Option<u16>,
}

/// The part of `url` after `scheme://`, compared without regard to case.
fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let prefix_len = scheme.len() + 3;
    // Checked slices: any of these places may fall inside a character.
    let name = url.get(..scheme.len())?;
    let slashes = url.get(scheme.len()..prefix_len)?;
    (name.eq_ignore_ascii_case(scheme) && slashes == "://").then(|| &url[prefix_len..])
}

/// Split `host[:port]` or `host::port`. An IPv6 literal with a port needs
/// brackets; without them, its last group is never taken for one. `None` for an empty
/// host or a port that is not a number.
fn split_host_port(text: &str) -> Option<(String, Option<u16>)> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (address, tail) = rest.split_once(']')?;
        (address, tail.strip_prefix(':'))
    } else {
        let address = text.split('%').next().unwrap_or(text);
        match text.rsplit_once(':') {
            _ if address.parse::<std::net::Ipv6Addr>().is_ok() => (text, None),
            Some((host, port)) => match host.strip_suffix(':') {
                Some(name) if !name.contains(':') => (name, Some(port)),
                _ => (host, Some(port)),
            },
            None => (text, None),
        }
    };
    let port = match port {
        Some("") | None => None,
        Some(port) => Some(port.parse::<u16>().ok().filter(|port| *port != 0)?),
    };
    let host = percent_decode(host);
    (!host.trim().is_empty()).then_some((host, port))
}

/// `%XX` decoding; malformed escapes are kept as written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Escape everything but unreserved characters (and `/` when `keep_slash`).
fn percent_encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        let plain = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~')
            || (keep_slash && byte == b'/');
        if plain {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `host`, in brackets when it is an IPv6 literal. The `%` before a zone
/// (`fe80::1%12`) is escaped, or reading the link back would take it and
/// what follows for an escape; the colons stay as they are.
fn url_host(host: &str) -> String {
    if host.contains(':') {
        format!("[{}]", host.replace('%', "%25"))
    } else {
        percent_encode(host, false)
    }
}

/// Parse an `sftp://` link. `None` for another scheme, an empty host or a
/// bad port. A password in the link (`user:password@`) is dropped.
pub fn parse_sftp_url(url: &str) -> Option<SftpLaunch> {
    let rest = strip_scheme(url.trim(), "sftp")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], Some(&rest[i..])),
        None => (rest, None),
    };
    // Userinfo ends at the last '@': a host never contains one.
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
        None => (None, authority),
    };
    let username = userinfo
        .map(|info| info.split_once(':').map_or(info, |(user, _)| user))
        .map(percent_decode)
        .filter(|user| !user.is_empty());
    let (host, port) = split_host_port(hostport)?;
    let path = path.map(percent_decode).filter(|path| path != "/");
    Some(SftpLaunch {
        username,
        host,
        port,
        path,
    })
}

/// Parse a `vnc://host[:port]` link; anything after the host is ignored.
pub fn parse_vnc_url(url: &str) -> Option<VncLaunch> {
    let rest = strip_scheme(url.trim(), "vnc")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    // Userinfo is not used for VNC; a password there is dropped.
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = split_host_port(hostport)?;
    Some(VncLaunch { host, port })
}

/// `target` without the password of a `scheme://user:password@…` link, for
/// messages and logs. Text that is no such link is returned as it is. This
/// cuts at the last `@`, so it errs towards removing too much.
pub fn without_password(target: &str) -> String {
    let Some((scheme, rest)) = target.split_once("://") else {
        return target.to_string();
    };
    let Some(at) = rest.rfind('@') else {
        return target.to_string();
    };
    match rest[..at].split_once(':') {
        Some((user, _)) => format!("{scheme}://{user}{}", &rest[at..]),
        None => target.to_string(),
    }
}

impl SftpLaunch {
    /// The link that [`parse_sftp_url`] reads back as `self`.
    pub fn url(&self) -> String {
        let mut url = String::from("sftp://");
        if let Some(user) = self.username.as_deref().filter(|user| !user.is_empty()) {
            url.push_str(&percent_encode(user, false));
            url.push('@');
        }
        url.push_str(&url_host(&self.host));
        if let Some(port) = self.port {
            url.push_str(&format!(":{port}"));
        }
        if let Some(path) = &self.path {
            if !path.starts_with('/') {
                url.push('/');
            }
            url.push_str(&percent_encode(path, true));
        }
        url
    }
}

impl VncLaunch {
    /// The link that [`parse_vnc_url`] reads back as `self`.
    pub fn url(&self) -> String {
        match self.port {
            Some(port) => format!("vnc://{}:{port}", url_host(&self.host)),
            None => format!("vnc://{}", url_host(&self.host)),
        }
    }
}

/// Make this executable the Windows handler for `scheme://` links, for the
/// current user (HKCU, no administrator rights needed).
#[cfg(target_os = "windows")]
fn register_url_protocol(scheme: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy();
    let class = format!(r"HKCU\Software\Classes\{scheme}");
    let description = format!("URL:{scheme} Protocol");
    let icon = format!("\"{exe}\",0");
    let command = format!("\"{exe}\" \"%1\"");
    let icon_key = format!(r"{class}\DefaultIcon");
    let command_key = format!(r"{class}\shell\open\command");
    let commands: [&[&str]; 4] = [
        &["add", &class, "/ve", "/d", &description, "/f"],
        // The empty "URL Protocol" value is what marks the class as a protocol.
        &["add", &class, "/v", "URL Protocol", "/d", "", "/f"],
        &["add", &icon_key, "/ve", "/d", &icon, "/f"],
        &["add", &command_key, "/ve", "/d", &command, "/f"],
    ];
    for args in commands {
        let status = std::process::Command::new("reg")
            .args(args)
            .stdout(std::process::Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("reg add failed for {}", args[1]));
        }
    }
    Ok(())
}

/// Open `sftp://` links with this executable.
#[cfg(target_os = "windows")]
pub fn register_sftp_protocol() -> Result<(), String> {
    register_url_protocol("sftp")
}

/// Open `vnc://` links with this executable.
#[cfg(target_os = "windows")]
pub fn register_vnc_protocol() -> Result<(), String> {
    register_url_protocol("vnc")
}

/// Register everything OptiVNC can be started from: `.vnc` files and
/// `vnc://` and `sftp://` links.
#[cfg(target_os = "windows")]
pub fn register_associations() -> Result<(), String> {
    crate::vnc_file::register_file_association()?;
    register_vnc_protocol()?;
    register_sftp_protocol()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sftp(url: &str) -> SftpLaunch {
        parse_sftp_url(url).unwrap_or_else(|| panic!("{url} should parse"))
    }

    #[test]
    fn sftp_links_give_user_host_port_and_path() {
        let launch = sftp("sftp://technician@relay.example.com:41234/home/technician");
        assert_eq!(launch.username.as_deref(), Some("technician"));
        assert_eq!(launch.host, "relay.example.com");
        assert_eq!(launch.port, Some(41234));
        assert_eq!(launch.path.as_deref(), Some("/home/technician"));
    }

    #[test]
    fn sftp_links_may_leave_everything_but_the_host_out() {
        for url in ["sftp://box.example.com", "SFTP://box.example.com/", "sftp://box.example.com:"] {
            let launch = sftp(url);
            assert_eq!(launch.host, "box.example.com", "{url}");
            assert_eq!((launch.username, launch.port, launch.path), (None, None, None), "{url}");
        }
    }

    #[test]
    fn an_ipv6_link_without_brackets_is_an_address_alone() {
        for address in ["2001:db8::1:5900", "fe80::1%2512", "::1"] {
            let link = parse_vnc_url(&format!("vnc://{address}")).unwrap();
            let shown = address.replace("%25", "%");
            assert_eq!((link.host, link.port), (shown, None));
        }
        for (link, host) in [("[2001:db8::1]:5901", "2001:db8::1"), ("box.lan::5901", "box.lan")] {
            let link = parse_vnc_url(&format!("vnc://{link}")).unwrap();
            assert_eq!((link.host.as_str(), link.port), (host, Some(5901)));
        }
    }

    #[test]
    fn a_password_in_a_link_is_dropped() {
        let launch = sftp("sftp://user:secret@box.example.com/srv");
        assert_eq!(launch.username.as_deref(), Some("user"));
        assert!(!launch.url().contains("secret"));
    }

    #[test]
    fn a_password_is_left_out_of_what_is_shown() {
        for (link, shown) in [
            ("sftp://user:secret@:22", "sftp://user@:22"),
            ("vnc://:secret@", "vnc://@"),
            ("sftp://user:se/cr@et@host/srv", "sftp://user@host/srv"),
            ("sftp://user@host/srv", "sftp://user@host/srv"),
            ("device.vnc", "device.vnc"),
        ] {
            assert_eq!(without_password(link), shown);
        }
    }

    #[test]
    fn escapes_are_decoded_and_written_back() {
        let launch = sftp("sftp://a%40b@box.example.com/My%20Music/x");
        assert_eq!(launch.username.as_deref(), Some("a@b"));
        assert_eq!(launch.path.as_deref(), Some("/My Music/x"));
        assert_eq!(launch.url(), "sftp://a%40b@box.example.com/My%20Music/x");
        assert_eq!(sftp(&launch.url()), launch);
    }

    #[test]
    fn ipv6_hosts_use_brackets() {
        let launch = sftp("sftp://user@[fe80::1]:2222/srv");
        assert_eq!((launch.host.as_str(), launch.port), ("fe80::1", Some(2222)));
        assert_eq!(launch.url(), "sftp://user@[fe80::1]:2222/srv");
        let vnc = parse_vnc_url("vnc://[::1]").unwrap();
        assert_eq!((vnc.host.as_str(), vnc.port), ("::1", None));
        assert_eq!(vnc.url(), "vnc://[::1]");
    }

    #[test]
    fn a_scoped_ipv6_host_survives_being_written_and_read_back() {
        // "%12" and "%ab" would be read back as escapes if left as they are.
        for host in ["fe80::1%12", "fe80::1%abc", "fe80::1%eth0"] {
            let vnc = VncLaunch {
                host: host.into(),
                port: Some(5901),
            };
            assert!(vnc.url().starts_with("vnc://[fe80::1%25"), "{}", vnc.url());
            assert_eq!(parse_vnc_url(&vnc.url()), Some(vnc));
            let sftp = SftpLaunch {
                username: Some("user".into()),
                host: host.into(),
                port: None,
                path: Some("/srv".into()),
            };
            assert_eq!(parse_sftp_url(&sftp.url()), Some(sftp));
        }
    }

    #[test]
    fn text_that_is_no_link_is_refused_without_panicking() {
        // The scheme's length falls inside "é" in each of these.
        for text in ["aaéxx", "aaaéxx", "é", "", "vnc:/é"] {
            assert_eq!(parse_vnc_url(text), None, "{text}");
            assert_eq!(parse_sftp_url(text), None, "{text}");
        }
    }

    #[test]
    fn links_that_name_no_usable_host_are_refused() {
        for url in [
            "sftp://",
            "sftp:///srv",
            "sftp://user@",
            "sftp://box.example.com:notaport",
            "sftp://box.example.com:0",
            "sftp://box.example.com:70000",
            "http://box.example.com",
            "box.example.com",
        ] {
            assert_eq!(parse_sftp_url(url), None, "{url}");
        }
        assert_eq!(parse_vnc_url("vnc://"), None);
        assert_eq!(parse_vnc_url("sftp://box.example.com"), None);
    }

    #[test]
    fn vnc_links_give_host_and_port() {
        let launch = parse_vnc_url("vnc://relay.example.com:51234").unwrap();
        assert_eq!((launch.host.as_str(), launch.port), ("relay.example.com", Some(51234)));
        assert_eq!(launch.url(), "vnc://relay.example.com:51234");
        let launch = parse_vnc_url("VNC://ignored@box.example.com/anything").unwrap();
        assert_eq!((launch.host.as_str(), launch.port), ("box.example.com", None));
    }
}
