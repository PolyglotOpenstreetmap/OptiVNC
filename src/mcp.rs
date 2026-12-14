//! The MCP server behind `optivnc mcp` (see `docs/MCP.md`).
//!
//! The Model Context Protocol lets an AI assistant call tools a program
//! offers. This server speaks it over standard input and output, one JSON
//! message per line, and is started by the assistant's host program. It is
//! an optional module: nothing runs unless the user's `modules.toml` has
//! `[mcp] enabled = true`, and each further permission is its own key.
//!
//! What it never does: it never returns a password, never accepts one, and
//! only ever connects to hosts the user saved, at addresses saved for them.

use std::io::{BufRead, Write};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::modules::McpSettings;

/// The protocol revisions this server answers to, newest first.
const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// One address of a saved host, as shown to the assistant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressView {
    pub host: String,
    pub vnc_port: u16,
    pub sftp_port: u16,
}

/// A saved host, as shown to the assistant: no passwords.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostView {
    pub nickname: String,
    /// The main address first.
    pub addresses: Vec<AddressView>,
    /// User names of its SFTP accounts.
    pub accounts: Vec<String>,
}

/// What a host's screen showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    pub width: u16,
    pub height: u16,
    pub png: Vec<u8>,
}

/// Where the server gets its answers; the real one is [`Saved`].
pub trait Backend {
    /// The saved hosts, read afresh so changes made in the GUI show up.
    fn hosts(&self) -> Result<Vec<HostView>, String>;
    /// Connect to `host:vnc_port` with its stored password and look.
    fn screen(&self, host: &str, vnc_port: u16) -> Result<Screen, String>;
}

pub struct Server<B> {
    backend: B,
    settings: McpSettings,
}

/// A tool's answer: content blocks, or a message for the assistant.
type ToolResult = Result<Vec<Value>, String>;

fn text(text: impl Into<String>) -> Value {
    json!({ "type": "text", "text": text.into() })
}

impl<B: Backend> Server<B> {
    pub fn new(backend: B, settings: McpSettings) -> Self {
        Self { backend, settings }
    }

    /// Answer messages from `input` on `output` until the input ends.
    pub fn serve(&self, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if let Some(reply) = self.handle_line(&line) {
                output.write_all(reply.as_bytes())?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }

    /// The reply to one message, as one line of JSON; `None` for blank
    /// lines, notifications and replies, which get no answer.
    pub fn handle_line(&self, line: &str) -> Option<String> {
        if line.trim().is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(message) => self.handle(&message)?,
            Err(error) => failure(Value::Null, -32700, &format!("Not JSON: {error}")),
        };
        Some(reply.to_string())
    }

    fn handle(&self, message: &Value) -> Option<Value> {
        let method = message.get("method").and_then(Value::as_str);
        // No id: a notification. No method: a reply to something we never
        // asked. Neither is answered.
        let id = message.get("id").filter(|id| !id.is_null())?.clone();
        let Some(method) = method else {
            return Some(failure(id, -32600, "The message names no method."));
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.tools() })),
            "tools/call" => self.call(&params),
            _ => Err((-32601, format!("Unknown method \"{method}\"."))),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => failure(id, code, &message),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str);
        let version = asked
            .filter(|asked| PROTOCOL_VERSIONS.contains(asked))
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "optivnc", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "OptiVNC holds the user's saved VNC and SFTP hosts. Call \
                list_hosts first; the other tools take a nickname from that list. \
                Passwords are never shown and cannot be supplied.",
        })
    }

    fn tools(&self) -> Vec<Value> {
        let host_arguments = json!({
            "type": "object",
            "properties": {
                "host": {
                    "type": "string",
                    "description": "Nickname of a saved host, from list_hosts."
                },
                "address": {
                    "type": "string",
                    "description": "Optional: one of that host's addresses as \
                        \"name:vnc_port\", when it has several. Defaults to the main one."
                }
            },
            "required": ["host"],
            "additionalProperties": false
        });
        let read_only = json!({ "readOnlyHint": true });
        let mut tools = vec![json!({
            "name": "list_hosts",
            "description": "List the hosts saved in OptiVNC: nickname, addresses \
                (VNC and SFTP port of each) and SFTP account names. No passwords.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": read_only,
        })];
        if self.settings.view_screens {
            tools.push(json!({
                "name": "screen_info",
                "description": "Connect to a saved host over VNC with its stored password \
                    and report the desktop name and resolution. Sends no input.",
                "inputSchema": host_arguments,
                "annotations": read_only,
            }));
            tools.push(json!({
                "name": "screenshot",
                "description": "Connect to a saved host over VNC with its stored password \
                    and return its screen as a PNG image. Sends no input.",
                "inputSchema": host_arguments,
                "annotations": read_only,
            }));
        }
        tools
    }

    fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or((-32602, "tools/call needs a tool name.".to_string()))?;
        let empty = json!({});
        let arguments = params.get("arguments").unwrap_or(&empty);
        let outcome: ToolResult = match name {
            "list_hosts" => self.list_hosts(),
            "screen_info" | "screenshot" if !self.settings.view_screens => Err(format!(
                "Looking at screens is turned off. The user can allow it with \
                 `view_screens = true` under `[mcp]` in {}.",
                crate::modules::MODULES_FILE
            )),
            "screen_info" => self.screen(arguments).map(|(shown, at)| {
                vec![text(format!(
                    "{at}: desktop \"{}\", {}×{} pixels",
                    shown.name, shown.width, shown.height
                ))]
            }),
            "screenshot" => self.screen(arguments).map(|(shown, at)| {
                vec![
                    text(format!(
                        "{at}: desktop \"{}\", {}×{} pixels",
                        shown.name, shown.width, shown.height
                    )),
                    json!({
                        "type": "image",
                        "data": base64::engine::general_purpose::STANDARD.encode(&shown.png),
                        "mimeType": "image/png",
                    }),
                ]
            }),
            _ => return Err((-32602, format!("Unknown tool \"{name}\"."))),
        };
        // A tool that could not do its work still answers, flagged, so the
        // assistant can read why and try something else.
        Ok(match outcome {
            Ok(content) => json!({ "content": content, "isError": false }),
            Err(message) => json!({ "content": [text(message)], "isError": true }),
        })
    }

    fn list_hosts(&self) -> ToolResult {
        let hosts = self.backend.hosts()?;
        if hosts.is_empty() {
            return Ok(vec![text("No hosts are saved in OptiVNC.")]);
        }
        let listed: Vec<Value> = hosts
            .iter()
            .map(|host| {
                json!({
                    "nickname": host.nickname,
                    "addresses": host.addresses.iter().map(|a| json!({
                        "host": a.host,
                        "vnc_port": a.vnc_port,
                        "sftp_port": a.sftp_port,
                    })).collect::<Vec<_>>(),
                    "sftp_accounts": host.accounts,
                })
            })
            .collect();
        let pretty = serde_json::to_string_pretty(&listed).map_err(|e| e.to_string())?;
        Ok(vec![text(pretty)])
    }

    /// The screen of the saved host the arguments name, and "nickname
    /// (host:port)" for the answer.
    fn screen(&self, arguments: &Value) -> Result<(Screen, String), String> {
        let wanted = arguments
            .get("host")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .ok_or("Give the nickname of a saved host as \"host\".")?;
        let hosts = self.backend.hosts()?;
        let host = hosts
            .iter()
            .find(|host| host.nickname == wanted)
            .or_else(|| {
                hosts
                    .iter()
                    .find(|host| host.nickname.eq_ignore_ascii_case(wanted))
            })
            .ok_or_else(|| {
                format!("No saved host is called \"{wanted}\". Use a nickname from list_hosts.")
            })?;
        let spelled = |a: &AddressView| format!("{}:{}", a.host, a.vnc_port);
        let address = match arguments.get("address").and_then(Value::as_str) {
            None => host.addresses.first(),
            Some(asked) => host
                .addresses
                .iter()
                .find(|a| spelled(a).eq_ignore_ascii_case(asked.trim())),
        }
        .ok_or_else(|| {
            format!(
                "\"{}\" has no such address. Its addresses: {}.",
                host.nickname,
                host.addresses
                    .iter()
                    .map(spelled)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        let shown = self.backend.screen(&address.host, address.vnc_port)?;
        Ok((shown, format!("{} ({})", host.nickname, spelled(address))))
    }
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

// ── The real backend ─────────────────────────────────────────────────────────

/// A read-only view of the settings the GUI stored, enough for
/// [`crate::hosts::HostList::load`].
struct StoredSettings(std::collections::HashMap<String, String>);

impl eframe::Storage for StoredSettings {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, _key: &str, _value: String) {}
    fn remove_string(&mut self, _key: &str) {}
    fn flush(&mut self) {}
}

/// The user's saved hosts and their screens. Reads OptiVNC's settings
/// folder; writes nothing.
pub struct Saved {
    folder: std::path::PathBuf,
    runtime: tokio::runtime::Runtime,
}

/// How long a host gets to connect and send its first picture.
const SCREEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);

impl Saved {
    pub fn new(folder: std::path::PathBuf) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        Ok(Self { folder, runtime })
    }

    fn settings(&self) -> Result<StoredSettings, String> {
        let path = self.folder.join("app.ron");
        match std::fs::read_to_string(&path) {
            Ok(text) => ron::from_str(&text)
                .map(StoredSettings)
                .map_err(|error| format!("Cannot read {}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(StoredSettings(Default::default()))
            }
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }
}

impl Backend for Saved {
    fn hosts(&self) -> Result<Vec<HostView>, String> {
        // Rules that cannot be read only cost the derived SFTP ports.
        let rules = crate::rules::Rules::load(&self.folder.join(crate::rules::RULES_FILE))
            .unwrap_or_default();
        let settings = self.settings()?;
        let mut list = crate::hosts::HostList::load(Some(&settings), &rules);
        let supplied = self.folder.join(crate::provided_hosts::HOSTS_FILE);
        if let Ok(supplied) = crate::provided_hosts::load(&supplied) {
            list.merge_provided(&supplied);
        }
        Ok(list
            .hosts()
            .iter()
            .map(|host| HostView {
                nickname: host.nickname.clone(),
                addresses: host
                    .addresses()
                    .map(|address| AddressView {
                        sftp_port: address.effective_sftp_port(&rules),
                        host: address.host,
                        vnc_port: address.vnc_port,
                    })
                    .collect(),
                accounts: host
                    .accounts_or_defaults(&rules)
                    .into_iter()
                    .map(|account| account.username)
                    .collect(),
            })
            .collect())
    }

    fn screen(&self, host: &str, vnc_port: u16) -> Result<Screen, String> {
        let at = format!("{host}:{vnc_port}");
        let stored = keyring::Entry::new("optivnc", &at)
            .and_then(|entry| entry.get_password())
            .map_err(|_| {
                format!(
                    "No password is stored for {at}. The user has to connect to it once in \
                     OptiVNC first."
                )
            })?;
        // The viewer's marker for a server that needs no password.
        let password = (stored != "__no_auth__").then_some(stored);
        let policy = eframe::get_value(&self.settings()?, "tls_policy").unwrap_or_default();
        self.runtime.block_on(async {
            let look = async {
                let session = crate::automation::VncSession::connect_with_policy(
                    host,
                    vnc_port,
                    password.as_deref(),
                    policy,
                )
                .await
                .map_err(|error| format!("Could not connect to {at}: {error}"))?;
                let picture = session.screenshot().await.to_image();
                let mut png = std::io::Cursor::new(Vec::new());
                picture
                    .write_to(&mut png, image::ImageFormat::Png)
                    .map_err(|error| format!("Could not encode the screen: {error}"))?;
                Ok(Screen {
                    name: session.name().to_string(),
                    width: session.width(),
                    height: session.height(),
                    png: png.into_inner(),
                })
            };
            tokio::time::timeout(SCREEN_TIMEOUT, look)
                .await
                .unwrap_or_else(|_| Err(format!("{at} did not answer in time.")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Two hosts; records which endpoints were looked at.
    #[derive(Default)]
    struct Fake {
        looked_at: RefCell<Vec<(String, u16)>>,
    }

    impl Backend for &Fake {
        fn hosts(&self) -> Result<Vec<HostView>, String> {
            let address = |host: &str, vnc_port, sftp_port| AddressView {
                host: host.into(),
                vnc_port,
                sftp_port,
            };
            Ok(vec![
                HostView {
                    nickname: "Tower".into(),
                    addresses: vec![
                        address("relay.example.com", 50306, 40306),
                        address("10.1.2.3", 5900, 22),
                    ],
                    accounts: vec!["user".into()],
                },
                HostView {
                    nickname: "Desk".into(),
                    addresses: vec![address("desk.example.com", 5900, 22)],
                    accounts: vec![],
                },
            ])
        }

        fn screen(&self, host: &str, vnc_port: u16) -> Result<Screen, String> {
            self.looked_at.borrow_mut().push((host.into(), vnc_port));
            if host == "desk.example.com" {
                return Err("No password is stored for desk.example.com:5900.".into());
            }
            Ok(Screen {
                name: "tower desktop".into(),
                width: 800,
                height: 480,
                png: vec![1, 2, 3],
            })
        }
    }

    fn server(fake: &Fake, view_screens: bool) -> Server<&Fake> {
        Server::new(
            fake,
            McpSettings {
                enabled: true,
                view_screens,
            },
        )
    }

    fn ask(server: &Server<&Fake>, message: Value) -> Value {
        let reply = server.handle_line(&message.to_string()).expect("a reply");
        assert!(!reply.contains('\n'), "one message per line");
        serde_json::from_str(&reply).unwrap()
    }

    fn call(server: &Server<&Fake>, name: &str, arguments: Value) -> Value {
        let reply = ask(
            server,
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}),
        );
        assert_eq!(reply["id"], 7);
        reply["result"].clone()
    }

    #[test]
    fn the_handshake_agrees_on_a_version_and_offers_tools() {
        let fake = Fake::default();
        let server = server(&fake, false);
        let hello = |version: &str| {
            ask(
                &server,
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                       "params": {"protocolVersion": version, "capabilities": {},
                                  "clientInfo": {"name": "test", "version": "0"}}}),
            )
        };
        let reply = hello("2024-11-05");
        assert_eq!(reply["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(reply["result"]["serverInfo"]["name"], "optivnc");
        assert!(reply["result"]["capabilities"]["tools"].is_object());
        // A version this server does not know gets its newest instead.
        assert_eq!(
            hello("2099-01-01")["result"]["protocolVersion"],
            PROTOCOL_VERSIONS[0]
        );

        // Notifications and blank lines get no answer.
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert_eq!(server.handle_line(&note.to_string()), None);
        assert_eq!(server.handle_line("  "), None);
        assert_eq!(
            ask(
                &server,
                json!({"jsonrpc": "2.0", "id": "a", "method": "ping"})
            )["result"],
            json!({})
        );
    }

    #[test]
    fn screen_tools_exist_only_with_the_permission() {
        let fake = Fake::default();
        let names = |view_screens| -> Vec<String> {
            let reply = ask(
                &server(&fake, view_screens),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            );
            reply["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| {
                    assert_eq!(tool["annotations"]["readOnlyHint"], true);
                    assert_eq!(tool["inputSchema"]["type"], "object");
                    tool["name"].as_str().unwrap().to_string()
                })
                .collect()
        };
        assert_eq!(names(false), ["list_hosts"]);
        assert_eq!(names(true), ["list_hosts", "screen_info", "screenshot"]);

        // Calling one anyway is refused without touching any host.
        let refused = call(
            &server(&fake, false),
            "screenshot",
            json!({"host": "Tower"}),
        );
        assert_eq!(refused["isError"], true);
        assert!(
            refused["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("view_screens")
        );
        assert!(fake.looked_at.borrow().is_empty());
    }

    #[test]
    fn hosts_are_listed_with_addresses_and_account_names() {
        let fake = Fake::default();
        let result = call(&server(&fake, false), "list_hosts", json!({}));
        assert_eq!(result["isError"], false);
        let listed: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(listed[0]["nickname"], "Tower");
        assert_eq!(listed[0]["addresses"][1]["host"], "10.1.2.3");
        assert_eq!(listed[0]["addresses"][0]["sftp_port"], 40306);
        assert_eq!(listed[0]["sftp_accounts"][0], "user");
        assert!(!result.to_string().to_lowercase().contains("password"));
    }

    #[test]
    fn a_screen_is_only_looked_at_on_a_saved_hosts_own_address() {
        let fake = Fake::default();
        let server = server(&fake, true);
        let shot = call(&server, "screenshot", json!({"host": "tower"}));
        assert_eq!(shot["isError"], false);
        assert!(
            shot["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("800×480")
        );
        assert_eq!(shot["content"][1]["type"], "image");
        assert_eq!(shot["content"][1]["mimeType"], "image/png");
        assert_eq!(shot["content"][1]["data"], "AQID");

        let info = call(
            &server,
            "screen_info",
            json!({"host": "Tower", "address": "10.1.2.3:5900"}),
        );
        assert_eq!(info["content"].as_array().unwrap().len(), 1);
        assert_eq!(
            *fake.looked_at.borrow(),
            [
                ("relay.example.com".to_string(), 50306),
                ("10.1.2.3".to_string(), 5900)
            ]
        );

        // Not a saved host, an address of another host, a raw address, or
        // no host at all: an error for the assistant, and nothing contacted.
        for arguments in [
            json!({"host": "Nowhere"}),
            json!({"host": "Tower", "address": "desk.example.com:5900"}),
            json!({"host": "192.0.2.1"}),
            json!({}),
        ] {
            let refused = call(&server, "screenshot", arguments);
            assert_eq!(refused["isError"], true);
        }
        assert_eq!(fake.looked_at.borrow().len(), 2);

        // A host that cannot be shown says why.
        let failed = call(&server, "screen_info", json!({"host": "Desk"}));
        assert_eq!(failed["isError"], true);
        assert!(
            failed["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("No password")
        );
    }

    /// The real backend on a settings folder as the GUI leaves it: saved
    /// hosts, the rules' ports and accounts, and supplied hosts merged in.
    #[test]
    fn saved_hosts_are_read_from_the_settings_folder_without_writing_to_it() {
        let folder = std::env::temp_dir().join(format!("optivnc_mcp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let saved = Saved::new(folder.clone()).unwrap();
        assert_eq!(saved.hosts(), Ok(Vec::new()), "no settings yet: no hosts");

        std::fs::write(
            folder.join("app.ron"),
            "{\n    \"tls_policy\": \"Prefer\",\n    \"hosts\": \"[(id:1,nickname:\\\"Tower\\\",\
             host:\\\"relay.example.com\\\",vnc_port:50306,vnc_saved:true,sftp_port:None,\
             accounts:[],other_addresses:[(host:\\\"10.1.2.3\\\",vnc_port:5900,sftp_port:None)])]\",\n}\n",
        )
        .unwrap();
        std::fs::write(
            folder.join(crate::rules::RULES_FILE),
            "[[rule]]\nname = \"Relay\"\nhosts = [\"relay.example.com\"]\nvnc_port = \"5####\"\n\
             sftp_port = \"4####\"\n[[rule.account]]\nusername = \"user\"\n",
        )
        .unwrap();
        std::fs::write(
            folder.join(crate::provided_hosts::HOSTS_FILE),
            "[[host]]\nname = \"Desk\"\n[[host.address]]\nhost = \"desk.example.com\"\nvnc_port = 5901\n",
        )
        .unwrap();
        let before = std::fs::read_to_string(folder.join("app.ron")).unwrap();

        let hosts = saved.hosts().unwrap();
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].nickname, "Tower");
        let ports: Vec<_> = hosts[0]
            .addresses
            .iter()
            .map(|a| (a.host.as_str(), a.vnc_port, a.sftp_port))
            .collect();
        assert_eq!(ports, [("relay.example.com", 50306, 40306), ("10.1.2.3", 5900, 22)]);
        assert_eq!(hosts[0].accounts, ["user"]);
        assert_eq!(hosts[1].nickname, "Desk");

        // Reading changed nothing on disk.
        assert_eq!(std::fs::read_to_string(folder.join("app.ron")).unwrap(), before);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3);

        std::fs::write(folder.join("app.ron"), "not ron").unwrap();
        assert!(saved.hosts().unwrap_err().contains("app.ron"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn broken_and_unknown_requests_get_protocol_errors() {
        let fake = Fake::default();
        let server = server(&fake, true);
        let garbage: Value = serde_json::from_str(&server.handle_line("{nope").unwrap()).unwrap();
        assert_eq!(garbage["error"]["code"], -32700);
        assert!(garbage["id"].is_null());
        let unknown = ask(
            &server,
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
        );
        assert_eq!(unknown["error"]["code"], -32601);
        let tool = ask(
            &server,
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "format_disk"}}),
        );
        assert_eq!(tool["error"]["code"], -32602);
    }

    #[test]
    fn serving_answers_line_by_line_until_the_input_ends() {
        let fake = Fake::default();
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
            "\n\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n"
        );
        let mut output = Vec::new();
        server(&fake, false)
            .serve(input.as_bytes(), &mut output)
            .unwrap();
        let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains(r#""id":1"#) && lines[1].contains("list_hosts"));
    }
}
