//! Damaged files: reading one gives an error or something usable, never a
//! panic.

use optivnc_core::hostile::{damaged, within};

/// Give `read` every damaged version of `valid` that can be a text file.
fn sweep(valid: &'static str, read: fn(&str)) {
    within(60, move |now| {
        read(valid);
        for bytes in damaged(valid.as_bytes(), 3000) {
            let text = String::from_utf8_lossy(&bytes);
            now(format!("{text:?}"));
            read(&text);
        }
    });
}

#[test]
fn damaged_vnc_files() {
    use crate::vnc_file::{parse_vnc_file, write_vnc_file};
    sweep(
        "[connection]\nHost=[fe80::1]:5901\nPort=5902\nPassword=dbd83cfd727a1458\nx=é\n",
        |text| {
            if let Some(file) = parse_vnc_file(text) {
                assert!(!file.host.is_empty());
                write_vnc_file(&file.host, file.port, file.password.as_deref());
            }
        },
    );
}

#[test]
fn damaged_modules_files() {
    use crate::modules::Modules;
    let valid = "# mine\nmacros = true\n[mcp]\nenabled = true\nkeep_connected = 60\n\
        [mcp.hosts.\"Kerk Noord\"]\nsend_input = true\naddresses = [\"10.1.2.3:5900\"]\n";
    sweep(valid, |text| {
        if let Ok(modules) = Modules::parse(text) {
            // Saving the settings again keeps them, or refuses.
            if let Ok(written) = modules.written_into(text) {
                assert_eq!(Modules::parse(&written), Ok(modules));
            }
        }
    });
    assert!(Modules::parse(valid).is_ok());
}

#[test]
fn damaged_rules_files() {
    use crate::rules::Rules;
    let valid = "[[rule]]\nname = \"Relay\"\nhosts = [\"relay*.example.com\"]\nvnc_port = \"5####\"\n\
        sftp_port = \"4####\"\n[[rule.account]]\nusername = \"user\"\nremote_dir = \"/\"\n";
    sweep(valid, |text| {
        if let Ok(rules) = Rules::parse(text) {
            let host = crate::hosts::HostProfile::new("Desk", "relay1.example.com", 50306);
            for address in host.addresses() {
                address.effective_sftp_port(&rules);
            }
            host.accounts_or_defaults(&rules);
        }
    });
    assert!(Rules::parse(valid).is_ok());
}

#[test]
fn damaged_host_files() {
    let valid = "[[host]]\nname = \"Desk\"\n[[host.address]]\nhost = \"10.1.2.3\"\n\
        vnc_port = 5900\nsftp_port = 22\n";
    sweep(valid, |text| {
        if let Ok(hosts) = crate::provided_hosts::parse(text) {
            let mut list = crate::hosts::HostList::default();
            list.merge_provided(&hosts);
            crate::provided_hosts::to_text(&hosts).expect("what was read can be written");
        }
    });
    assert!(crate::provided_hosts::parse(valid).is_ok());
}

#[cfg(feature = "macros")]
#[test]
fn damaged_macro_files() {
    use crate::macro_engine::Macro;
    let valid = r#"{"name":"M","record_w":800,"record_h":480,"steps":[
        {"type":"click","x":1,"y":2},{"type":"type_text","text":"é"},
        {"type":"repeat","count":2,"steps":[{"type":"wait_ms","ms":5}]},
        {"type":"if_pixel_match","x":1,"y":2,"r":0,"g":0,"b":0,"tolerance":5,
         "on_pass":[{"type":"key_combo","modifiers":[65507],"key":99}]}],
        "subs":[{"name":"S","steps":[{"type":"label","name":"again"}]}]}"#;
    sweep(valid, |text| {
        if let Ok(read) = serde_json::from_str::<Macro>(text) {
            let written = serde_json::to_string(&read).unwrap();
            serde_json::from_str::<Macro>(&written).expect("what was read can be written");
        }
    });
    assert!(serde_json::from_str::<Macro>(valid).is_ok());
    let deep = "[".repeat(100_000);
    assert!(serde_json::from_str::<Macro>(&format!("{{\"steps\":{deep}")).is_err());
}
