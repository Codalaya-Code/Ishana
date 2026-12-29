//! Checks the message types against the example files, and the example files
//! against docs/protocol.md.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use ishana_protocol::{
    Change, ErrorCode, Event, Message, Operation, Reply, Request, Success, close,
};
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
struct Example {
    from: String,
    message: Value,
}

#[derive(serde::Deserialize)]
struct RefusedExample {
    why: String,
    text: String,
    id: Option<u64>,
    code: ErrorCode,
}

fn read(path: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn examples() -> Vec<Example> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/examples");
    let mut examples = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".json") && name != "refused.json" {
            let text = read(&format!("tests/examples/{name}"));
            let file: Vec<Example> =
                serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name}: {error}"));
            examples.extend(file);
        }
    }
    examples
}

fn messages_from(sender: &str) -> Vec<Value> {
    let messages: Vec<Value> = examples()
        .into_iter()
        .filter(|example| example.from == sender)
        .map(|example| example.message)
        .collect();
    assert!(!messages.is_empty());
    messages
}

fn document() -> String {
    read("../../docs/protocol.md")
}

/// The first column, without backquotes, and the last column
/// of the table under a heading.
fn table(document: &str, heading: &str) -> Vec<(String, String)> {
    let start = document.find(heading).expect("the heading is missing") + heading.len();
    let section = &document[start..];
    let section = &section[..section.find("\n#").unwrap_or(section.len())];
    let rows: Vec<_> = section
        .lines()
        .filter(|line| line.starts_with("| ") && !line.starts_with("| Code"))
        .filter(|line| !line.starts_with("| Operation"))
        .map(|line| {
            let mut cells = line.trim_matches('|').split('|').map(str::trim);
            let first = cells.next().unwrap().trim_matches('`').to_string();
            (first, cells.next_back().unwrap().to_string())
        })
        .collect();
    assert!(!rows.is_empty(), "no table under {heading}");
    rows
}

#[test]
fn requests_survive_a_round_trip() {
    for message in messages_from("client") {
        let request = Request::parse(&message.to_string()).unwrap();
        assert_eq!(serde_json::to_value(&request).unwrap(), message);
    }
}

#[test]
fn replies_and_events_survive_a_round_trip() {
    for message in messages_from("server") {
        let read = Message::parse(&message.to_string())
            .unwrap_or_else(|error| panic!("{message}: {error}"));
        assert_eq!(serde_json::to_value(&read).unwrap(), message);
    }
}

#[test]
fn replies_are_read_as_the_right_kind() {
    let kind = |text: &str| match Message::parse(text).unwrap() {
        Message::Reply(reply) => reply.result.unwrap(),
        Message::Event(_) => panic!("expected a reply"),
    };
    let value = Value::Null;
    assert_eq!(
        kind(r#"{"id":1,"ok":true,"sub":1,"rev":2,"value":null}"#),
        Success::Subscribed {
            sub: 1,
            rev: 2,
            value: value.clone()
        }
    );
    assert_eq!(
        kind(r#"{"id":1,"ok":true,"rev":2,"value":null}"#),
        Success::Read { rev: 2, value }
    );
    assert_eq!(
        kind(r#"{"id":1,"ok":true,"rev":2}"#),
        Success::Written { rev: 2 }
    );
    assert_eq!(
        kind(r#"{"id":1,"ok":true,"version":1,"time":2}"#),
        Success::Welcome {
            version: 1,
            time: 2
        }
    );
    assert_eq!(
        kind(r#"{"id":1,"ok":true,"time":2}"#),
        Success::Pong { time: 2 }
    );
    assert_eq!(kind(r#"{"id":1,"ok":true}"#), Success::Done {});
}

#[test]
fn bad_requests_get_the_right_error() {
    let refused: Vec<RefusedExample> =
        serde_json::from_str(&read("tests/examples/refused.json")).unwrap();
    assert!(!refused.is_empty());
    for example in refused {
        let refused = Request::parse(&example.text).expect_err(&example.why);
        assert_eq!(refused.id, example.id, "{}", example.why);
        assert_eq!(refused.error.code, example.code, "{}", example.why);

        let reply = serde_json::to_value(Reply::<Value>::from(refused)).unwrap();
        assert_eq!(reply["id"], json!(example.id));
        assert_eq!(reply["ok"], json!(false));
    }
}

#[test]
fn a_request_cut_short_is_refused() {
    for message in messages_from("client") {
        let text = message.to_string();
        for (end, _) in text.char_indices() {
            let refused = Request::parse(&text[..end]).unwrap_err();
            assert_eq!(refused.error.code, ErrorCode::BadRequest);
        }
    }
}

#[test]
fn deep_nesting_is_refused_safely() {
    let deep = format!(
        r#"{{"id":1,"op":"set","path":"/a","value":{}"#,
        "[".repeat(500_000)
    );
    assert!(Request::parse(&deep).is_err());
    let deep = format!("{deep}{}}}", "]".repeat(500_000));
    assert!(Request::parse(&deep).is_err());
}

#[test]
fn newer_messages_can_be_read() {
    let request = Request::parse(r#"{"id":1,"op":"ping","new":true}"#).unwrap();
    assert_eq!(request.operation, Operation::Ping);

    // A later version may give `key` another form.
    let request = Request::parse(r#"{"id":1,"op":"auth","version":2,"key":{}}"#).unwrap();
    assert_eq!(
        request.operation,
        Operation::Auth {
            version: 2,
            key: None
        }
    );

    let message = Message::parse(r#"{"id":1,"ok":true,"rev":5,"new":true}"#).unwrap();
    let written = Reply::success(1, Success::Written { rev: 5 });
    assert_eq!(message, Message::Reply(written));

    let message = r#"{"id":1,"ok":false,"error":{"code":"brand_new","message":"?"}}"#;
    let Message::Reply(reply) = Message::parse(message).unwrap() else {
        panic!("expected a reply");
    };
    assert_eq!(reply.result.unwrap_err().code, ErrorCode::Internal);
}

#[test]
fn incomplete_server_messages_are_refused() {
    for text in [
        "[]",
        r#"{"ok":true}"#,
        r#"{"id":1}"#,
        r#"{"id":1,"ok":false}"#,
        r#"{"event":"put","path":"/","value":1,"rev":1}"#,
        r#"{"sub":1,"event":"put","path":"/","rev":1}"#,
        r#"{"sub":1,"event":"merge","path":"/","values":[],"rev":1}"#,
    ] {
        assert!(Message::parse(text).is_err(), "{text}");
    }
}

#[test]
fn merged_children_are_sent_in_the_order_given() {
    let values = [("9", 1), ("10", 2), ("a", 3)];
    let event = Event {
        sub: 1,
        change: Change::Merge {
            path: "/".into(),
            values: values.map(|(key, value)| (key.to_string(), value)).into(),
        },
        rev: 3,
    };
    assert_eq!(
        serde_json::to_string(&event).unwrap(),
        r#"{"sub":1,"event":"merge","path":"/","values":{"9":1,"10":2,"a":3},"rev":3}"#
    );
}

#[test]
fn every_message_in_the_document_is_an_example() {
    let examples: Vec<(String, Value)> = examples()
        .into_iter()
        .map(|example| (example.from, example.message))
        .collect();
    let mut count = 0;
    for line in document().lines() {
        let Some((from, message)) = line.split_once("  {") else {
            continue;
        };
        if from != "client" && from != "server" {
            continue;
        }
        let message: Value = serde_json::from_str(&format!("{{{message}")).unwrap();
        let example = (from.to_string(), message);
        assert!(examples.contains(&example), "not in the examples: {line}");
        count += 1;
    }
    assert!(count > 20, "found only {count} messages in the document");
}

#[test]
fn every_operation_has_an_example() {
    let shown: BTreeSet<String> = messages_from("client")
        .iter()
        .map(|message| message["op"].as_str().unwrap().to_string())
        .collect();
    let mut listed: BTreeSet<String> = table(&document(), "\n## Operations\n")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    listed.insert("auth".into());
    assert_eq!(shown, listed);
}

#[test]
fn error_codes_match_the_document() {
    let mut listed = BTreeSet::new();
    for (name, connection) in table(&document(), "\n## Errors\n") {
        let code: ErrorCode = serde_json::from_value(json!(name)).unwrap();
        // A code the crate does not know would come back as "internal".
        assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
        let closes = match connection.as_str() {
            "Closes" => true,
            "Stays open" => false,
            other => panic!("unexpected: {other}"),
        };
        assert_eq!(code.close_code().is_some(), closes, "{name}");
        listed.insert(name);
    }
    let shown: BTreeSet<String> = messages_from("server")
        .iter()
        .filter_map(|message| Some(message["error"]["code"].as_str()?.to_string()))
        .collect();
    assert_eq!(shown, listed);
}

#[test]
fn close_codes_match_the_document() {
    let listed: Vec<u16> = table(&document(), "\n### Close codes\n")
        .into_iter()
        .map(|(code, _)| code.parse().unwrap())
        .collect();
    let known = [
        close::SHUTTING_DOWN,
        close::BINARY_FRAME,
        close::MESSAGE_TOO_LARGE,
        close::AUTH,
        close::UNSUPPORTED_VERSION,
        close::TOO_SLOW,
        close::ACCESS_CHANGED,
    ];
    assert_eq!(listed, known);
}
