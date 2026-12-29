//! The server's own backend: a folder of its own, a small VNC server, and a
//! password store that says the host needs no password.

use super::*;
use std::io::Read;
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct NoPassword;

impl keyring::credential::CredentialApi for NoPassword {
    fn set_secret(&self, _: &[u8]) -> keyring::Result<()> {
        Ok(())
    }
    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        Ok(b"__no_auth__".to_vec())
    }
    fn delete_credential(&self) -> keyring::Result<()> {
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct Store;

impl keyring::credential::CredentialBuilderApi for Store {
    fn build(
        &self,
        _: Option<&str>,
        _: &str,
        _: &str,
    ) -> keyring::Result<Box<keyring::Credential>> {
        Ok(Box::new(NoPassword))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

type Keys = Arc<Mutex<Vec<u32>>>;

/// A grey 64×48 screen. Notes the keys pressed, and hangs up on Escape.
fn serve(mut s: std::net::TcpStream, keys: &Keys) -> std::io::Result<()> {
    s.write_all(b"RFB 003.008\n")?;
    s.read_exact(&mut [0; 12])?;
    s.write_all(&[1, 1])?;
    s.read_exact(&mut [0])?;
    s.write_all(&[0; 4])?;
    s.read_exact(&mut [0])?;
    s.write_all(&[
        0, 64, 0, 48, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
    ])?;
    loop {
        let mut kind = [0];
        s.read_exact(&mut kind)?;
        let mut take = |n: usize| {
            let mut bytes = vec![0; n];
            s.read_exact(&mut bytes).map(|()| bytes)
        };
        match kind[0] {
            0 => drop(take(19)?),
            2 => {
                let head = take(3)?;
                take(4 * u16::from_be_bytes([head[1], head[2]]) as usize)?;
            }
            3 => {
                if take(9)?[0] == 0 {
                    let mut update = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 64, 0, 48, 0, 0, 0, 0];
                    update.extend([90; 64 * 48 * 4]);
                    s.write_all(&update)?;
                }
            }
            4 => {
                let key = take(7)?;
                let sym = u32::from_be_bytes([key[3], key[4], key[5], key[6]]);
                if key[0] == 1 {
                    keys.lock().unwrap().push(sym);
                } else if sym == crate::input::keysym::ESCAPE {
                    return Ok(());
                }
            }
            5 => drop(take(5)?),
            other => panic!("unexpected message {other}"),
        }
    }
}

/// The real backend with one saved host, "Box".
struct Real {
    saved: Saved,
    port: u16,
}

impl Backend for Real {
    fn hosts(&self) -> Result<Vec<HostView>, String> {
        Ok(vec![HostView {
            nickname: "Box".into(),
            addresses: vec![AddressView {
                host: "127.0.0.1".into(),
                vnc_port: self.port,
                sftp_port: 22,
            }],
            accounts: vec![],
        }])
    }
    fn visit(
        &self,
        host: &str,
        port: u16,
        action: Option<&Action>,
        before: &mut dyn FnMut(&Screen) -> Result<(), String>,
    ) -> Result<Screen, Failed> {
        self.saved.visit(host, port, action, before)
    }
    fn macros(&self) -> Result<Vec<String>, String> {
        self.saved.macros()
    }
    fn macro_text(&self, name: &str) -> Result<String, String> {
        self.saved.macro_text(name)
    }
    fn write_macro(&self, name: &str, text: &str, replace: bool) -> Result<(), String> {
        self.saved.write_macro(name, text, replace)
    }
    fn files(&self, at: &FileTarget, job: &FileJob) -> Result<FileOutcome, String> {
        self.saved.files(at, job)
    }
}

/// An empty settings folder, removed at the end of the test.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let folder =
            std::env::temp_dir().join(format!("optivnc-mcp-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn real(folder: &Folder, view_screens: bool) -> (Server<Real>, Keys) {
    keyring::set_default_credential_builder(Box::new(Store));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let keys = Keys::default();
    let noted = keys.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            // Ends with an error once the client hangs up.
            let _ = serve(stream.unwrap(), &noted);
        }
    });
    std::fs::write(folder.0.join("app.ron"), "{\"tls_policy\": \"Off\"}").unwrap();
    let settings = McpSettings {
        enabled: true,
        view_screens,
        send_input: true,
        run_macros: true,
        ..Default::default()
    };
    let saved = Saved::new(folder.0.clone()).unwrap();
    (Server::new(Real { saved, port }, settings), keys)
}

fn answer(server: &Server<Real>, tool: &str, arguments: Value) -> Value {
    server
        .call(&json!({"name": tool, "arguments": arguments}))
        .unwrap()
}

#[test]
fn typed_line_breaks_and_tabs_are_keys() {
    use crate::input::keysym::{RETURN, TAB};
    let folder = Folder::new("typed");
    let (server, keys) = real(&folder, true);
    let typed = answer(
        &server,
        "type_text",
        json!({"host": "Box", "text": "a\tb\r\nc"}),
    );
    assert_eq!(typed["isError"], false, "{}", said(&typed));
    assert_eq!(*keys.lock().unwrap(), [0x61, TAB, 0x62, RETURN, 0x63]);
    let refused = answer(
        &server,
        "type_text",
        json!({"host": "Box", "text": "a\u{1b}"}),
    );
    assert_eq!(refused["isError"], true);
    assert_eq!(keys.lock().unwrap().len(), 5);
}

#[test]
fn a_connection_lost_after_input_is_said() {
    let folder = Folder::new("lost");
    let (server, keys) = real(&folder, true);
    let lost = answer(
        &server,
        "press_key",
        json!({"host": "Box", "key": "Escape"}),
    );
    assert_eq!(lost["isError"], true);
    assert!(
        said(&lost).contains("was sent") && said(&lost).contains("was lost"),
        "{}",
        said(&lost)
    );
    assert_eq!(keys.lock().unwrap().len(), 1);
}

#[test]
fn the_longest_text_has_the_time_it_takes_to_type() {
    // Typing one character takes 30 ms and some time to send.
    let longest = Action::Type("é".repeat(MAX_TYPED));
    assert!(patience(Some(&longest)) > std::time::Duration::from_millis(45) * MAX_TYPED as u32);
    assert_eq!(patience(None), SCREEN_TIMEOUT);
}

#[test]
fn a_macro_with_a_long_name_can_be_replaced() {
    let folder = Folder::new("long");
    let saved = Saved::new(folder.0.clone()).unwrap();
    let name = "\u{1F600}".repeat(62);
    assert_eq!(macro_name(&json!({"name": name})), Ok(name.clone()));
    saved.write_macro(&name, "one", false).unwrap();
    saved.write_macro(&name, "two", true).unwrap();
    assert_eq!(saved.macro_text(&name).unwrap(), "two");
}

#[cfg(feature = "macros")]
#[test]
fn why_a_macro_stopped_is_only_told_where_the_screen_may_be_seen() {
    for view_screens in [true, false] {
        let folder = Folder::new(if view_screens { "seen" } else { "private" });
        let (server, _) = real(&folder, view_screens);
        let wait = r#"{"name":"Wait","steps":[{"type":"wait_for_pixel","x":1,"y":1,
            "r":255,"g":0,"b":0,"tolerance":0,"timeout_ms":50}]}"#;
        let macros = folder.0.join(MACROS_FOLDER);
        std::fs::create_dir_all(&macros).unwrap();
        std::fs::write(macros.join("Wait.json"), wait).unwrap();
        std::fs::write(macros.join("Broken.json"), "{").unwrap();
        let run = |name: &str| answer(&server, "run_macro", json!({"host": "Box", "macro": name}));
        let stopped = run("Wait");
        assert_eq!(stopped["isError"], true);
        assert_eq!(
            said(&stopped).contains("looking at screens is turned off"),
            !view_screens,
            "{}",
            said(&stopped)
        );
        assert_eq!(
            said(&stopped).contains("Macro \"Wait\" stopped: "),
            view_screens,
            "{}",
            said(&stopped)
        );
        // A problem with the file says nothing about the screen.
        assert!(said(&run("Broken")).contains("could not be read"));
    }
}
