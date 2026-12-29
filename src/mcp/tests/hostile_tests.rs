//! Calls no sensible program makes: each is answered with an error, does
//! nothing, and leaves the server working.

use super::*;
use optivnc_core::hostile::damaged;

/// Everything is allowed.
fn open(fake: &Fake) -> Server<&Fake> {
    Server::new(
        fake,
        McpSettings {
            enabled: true,
            view_screens: true,
            send_input: true,
            run_macros: true,
            edit_macros: true,
            read_files: true,
            write_files: true,
            ..Default::default()
        },
    )
}

/// Valid values for the arguments a tool needs.
fn valid(tool: &str) -> Value {
    let mut arguments = match tool {
        "list_hosts" | "list_macros" => return json!({}),
        "read_macro" => return json!({"name": "Reboot"}),
        "save_macro" => return json!({"name": "New", "steps": [{"type": "wait_ms", "ms": 1}]}),
        "save_recording" => json!({"name": "New"}),
        "click" => json!({"x": 1, "y": 2}),
        "type_text" => json!({"text": "abc"}),
        "press_key" => json!({"key": "Enter"}),
        "run_macro" => json!({"macro": "Reboot"}),
        "list_files" | "read_text_file" | "download_file" => json!({"path": "/x"}),
        "upload_file" => json!({"file": "a", "remote_path": "/x"}),
        "screenshot" | "screen_info" => json!({}),
        new => panic!("give {new} valid arguments here, so that it is swept too"),
    };
    arguments["host"] = json!("Tower");
    arguments
}

/// Values of every JSON type, most of them absurd.
fn absurd() -> Vec<Value> {
    vec![
        json!(true),
        json!(-1),
        json!(0),
        json!(65536),
        json!(u64::MAX),
        json!(1e300),
        json!(0.5),
        json!(""),
        json!(" \u{0}\r\n"),
        json!("../../etc/passwd"),
        json!("é日本\u{1F600}".repeat(5000)),
        json!([]),
        json!([null, [["Tower"]]]),
        json!({}),
        json!({"host": "Tower"}),
    ]
}

fn json_type(value: &Value) -> &str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// What reached a host or a file.
fn done(fake: &Fake) -> usize {
    fake.done.borrow().len() + fake.file_jobs.borrow().len() + fake.written.borrow().len()
}

fn tools(server: &Server<&Fake>) -> Vec<Value> {
    let list = ask(
        server,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    );
    list["result"]["tools"].as_array().unwrap().clone()
}

#[test]
fn every_tool_refuses_absurd_arguments() {
    let fake = Fake::default();
    let server = open(&fake);
    for tool in tools(&server) {
        let name = tool["name"].as_str().unwrap();
        // Saving a recording needs something that was recorded, each time.
        let record = || {
            if name == "save_recording" {
                call(&server, "click", json!({"host": "Tower", "x": 1, "y": 2}));
            }
        };
        record();
        let good = call(&server, name, valid(name));
        if cfg!(not(feature = "macros")) && said(&good).contains("built without macros") {
            continue;
        }
        assert_eq!(good["isError"], false, "{name}: {good}");
        for (argument, schema) in tool["inputSchema"]["properties"].as_object().unwrap() {
            let wanted = schema["type"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}.{argument} has no type"));
            for value in absurd() {
                let mut arguments = valid(name);
                arguments[argument] = value.clone();
                record();
                let before = done(&fake);
                let answer = call(&server, name, arguments);
                let fits = json_type(&value) == wanted.replace("integer", "number")
                    && (wanted != "integer" || value.is_i64() || value.is_u64());
                let shown = value.to_string().chars().take(60).collect::<String>();
                if !fits {
                    assert_eq!(
                        answer["isError"], true,
                        "{name}.{argument} = {shown}: {answer}"
                    );
                }
                if answer["isError"] == true {
                    assert_eq!(
                        done(&fake),
                        before,
                        "{name}.{argument} = {shown} was refused but done"
                    );
                }
            }
        }
        for arguments in absurd() {
            let answer = ask(
                &server,
                json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                       "params": {"name": name, "arguments": arguments}}),
            );
            assert!(
                answer.get("error").is_some() || answer["result"]["content"].is_array(),
                "{answer}"
            );
        }
    }
}

#[test]
fn damaged_lines_get_one_line_of_json_or_none() {
    let fake = Fake::default();
    let server = server(&fake, false);
    for line in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"list_hosts","arguments":{}}}"#,
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"note"}]"#,
    ] {
        let mut input = Vec::new();
        for damaged in damaged(line.as_bytes(), 2000) {
            input.extend(damaged);
            input.push(b'\n');
        }
        input.extend(br#"{"jsonrpc":"2.0","id":"last","method":"ping"}"#);
        let mut output = Vec::new();
        server.serve(&input[..], &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        for reply in output.lines() {
            serde_json::from_str::<Value>(reply).unwrap();
        }
        assert!(
            output.lines().last().unwrap().contains("\"last\""),
            "still answering at the end"
        );
    }
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(server.handle_line(&deep).unwrap().contains("-32700"));
}

#[test]
fn a_batch_is_answered_as_one() {
    let fake = Fake::default();
    let server = server(&fake, false);
    let ping = |id: u8| json!({"jsonrpc": "2.0", "id": id, "method": "ping"});
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let replies = ask(&server, json!([ping(1), note, 5, ping(2)]));
    let ids: Vec<&Value> = replies
        .as_array()
        .unwrap()
        .iter()
        .map(|reply| &reply["id"])
        .collect();
    assert_eq!(ids, [&json!(1), &Value::Null, &json!(2)]);
    assert_eq!(replies[1]["error"]["code"], -32600);
    assert_eq!(server.handle_line(&json!([note]).to_string()), None);
    assert_eq!(ask(&server, json!([]))["error"]["code"], -32600);
}

#[test]
fn a_message_without_a_method_is_an_error_even_without_an_id() {
    let fake = Fake::default();
    let server = server(&fake, false);
    let invalid = [json!({}), json!({"method": 1}), json!({"id": null})];
    for message in &invalid {
        let reply = ask(&server, message.clone());
        assert_eq!(reply["error"]["code"], -32600, "{message}");
        assert_eq!(reply["id"], Value::Null);
    }
    let replies = ask(&server, json!(invalid));
    assert_eq!(replies.as_array().unwrap().len(), 3);
}

#[test]
fn a_line_that_is_not_utf8_is_refused_and_the_next_is_answered() {
    let fake = Fake::default();
    let server = acting(&fake, false);
    let mut input = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"type_text","arguments":{"host":"Tower","text":"a"#.to_vec();
    input.push(0xFF);
    input.extend(b"\"}}}\n{\"id\":2,\"method\":\"ping\"}\n");
    let mut output = Vec::new();
    server.serve(&input[..], &mut output).unwrap();
    let replies: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], 2);
    assert!(fake.done.borrow().is_empty(), "nothing was typed");
}

#[test]
fn replies_get_no_answer() {
    let fake = Fake::default();
    let server = server(&fake, false);
    for reply in [
        json!({"id": 1, "result": {}}),
        json!({"id": 1, "error": {"code": 1}}),
    ] {
        assert_eq!(server.handle_line(&reply.to_string()), None);
    }
    assert_eq!(ask(&server, json!({"id": 1}))["error"]["code"], -32600);
}

#[test]
fn a_flickering_picture_is_the_same_screen_and_another_is_not() {
    let fake = Fake::default();
    let server = acting(&fake, true);
    call(&server, "screenshot", json!({"host": "Tower"}));
    let guarded = json!({"host": "Tower", "x": 5, "y": 5, "only_if_unchanged": true});
    fake.lighter.set(6);
    assert_eq!(call(&server, "click", guarded.clone())["isError"], false);
    fake.lighter.set(20);
    assert_eq!(call(&server, "click", guarded)["isError"], true);
}

#[test]
fn an_absent_address_may_also_be_null() {
    let fake = Fake::default();
    let clicked = call(
        &acting(&fake, false),
        "click",
        json!({"host": "Tower", "x": 1, "y": 1, "address": null, "button": null}),
    );
    assert_eq!(clicked["isError"], false, "{clicked}");
}
