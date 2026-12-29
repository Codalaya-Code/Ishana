//! Tests of the real program: its options, config file and exit codes.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ishana-server"))
}

/// Writes a config file for one test.
fn config(name: &str, text: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.toml"));
    fs::write(&path, text).unwrap();
    path
}

/// Runs the program with a config that it should refuse.
fn refusal(name: &str, text: &str) -> String {
    let path = config(name, text);
    let output = program().arg("--config").arg(path).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn it_reports_its_version() {
    let output = program().arg("--version").output().unwrap();
    let expected = concat!("ishana-server ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn bad_config_files_are_explained() {
    let error = refusal("misspelled", "open = true\nlisen = \"127.0.0.1:0\"\n");
    assert!(error.contains("misspelled.toml"), "{error}");
    assert!(error.contains("unknown field `lisen`"), "{error}");

    let error = refusal("small", "open = true\n[limits]\nread_bytes = 0\n");
    assert!(error.contains("limits.read_bytes"), "{error}");

    let error = refusal("public", "open = true\nlisten = \"0.0.0.0:0\"\n");
    assert!(error.contains("only allows localhost"), "{error}");

    let error = refusal("no_mode", "listen = \"127.0.0.1:0\"\n");
    assert!(error.contains("nobody could connect"), "{error}");

    let missing = program().args(["--config", "missing.toml"]).output();
    let missing = missing.unwrap();
    assert_eq!(missing.status.code(), Some(1));
    let error = String::from_utf8(missing.stderr).unwrap();
    assert!(error.contains("cannot read missing.toml"), "{error}");
}

#[cfg(unix)]
#[test]
fn it_starts_and_stops() {
    let text = "open = true\nlisten = \"127.0.0.1:0\"\n[logs]\nformat = \"json\"\n";
    for signal in ["-TERM", "-INT"] {
        let mut server = program()
            .arg("--config")
            .arg(config("start", text))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut logs = BufReader::new(server.stderr.take().unwrap());
        let mut line = String::new();
        logs.read_line(&mut line).unwrap();
        let first: serde_json::Value = serde_json::from_str(&line).unwrap();
        let message = first["fields"]["message"].as_str().unwrap();
        assert!(
            message.starts_with("listening on ws://127.0.0.1:"),
            "{line}"
        );

        let id = server.id().to_string();
        let sent = Command::new("kill").args([signal, &id]).status().unwrap();
        assert!(sent.success());
        assert_eq!(server.wait().unwrap().code(), Some(0));
        let mut rest = String::new();
        logs.read_to_string(&mut rest).unwrap();
        assert!(rest.contains("\"stopped\""), "{rest}");
    }
}

/// Makes a key with the real command. Returns it, and its config lines with
/// access to everything.
#[cfg(unix)]
fn new_key(name: &str) -> (String, String) {
    let output = program().args(["new-key", name]).output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let key = text.lines().find(|line| line.starts_with("ishana_"));
    let entry = &text[text.find("[[keys]]").unwrap()..];
    let entry = entry.replace("= []", "= [\"/\"]");
    (key.unwrap().to_string(), entry)
}

/// Signs in, and returns whether that worked.
#[cfg(unix)]
async fn can_sign_in(address: &str, key: &str) -> bool {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let (mut socket, _) = tokio_tungstenite::connect_async(address).await.unwrap();
    let auth = serde_json::json!({ "id": 1, "op": "auth", "version": 1, "key": key });
    let auth = Message::text(auth.to_string());
    socket.send(auth).await.unwrap();
    let reply = socket.next().await.unwrap().unwrap();
    let reply: serde_json::Value = serde_json::from_str(reply.to_text().unwrap()).unwrap();
    reply["ok"].as_bool().unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn keys_can_change_while_it_runs_and_are_never_shown() {
    let (old, old_entry) = new_key("old");
    // Such a name must not break the file.
    let (new, new_entry) = new_key("the \"new\" one\n");
    assert_ne!(old, new);
    assert!(!old_entry.contains(&old));

    let start = "listen = \"127.0.0.1:0\"\n[logs]\nlevel = \"debug\"\n";
    let path = config("keys", &format!("{start}{old_entry}"));
    let mut server = program()
        .arg("--config")
        .arg(&path)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut logs = BufReader::new(server.stderr.take().unwrap());
    let mut all = String::new();
    let mut wait_for = |text: &str| {
        loop {
            let start = all.len();
            assert_ne!(logs.read_line(&mut all).unwrap(), 0, "no {text:?} in {all}");
            if all[start..].contains(text) {
                return all[start..].to_string();
            }
        }
    };
    let line = wait_for("listening on ");
    let address = line.trim().rsplit(' ').next().unwrap().to_string();
    wait_for("1 access keys");
    assert!(can_sign_in(&address, &old).await);
    assert!(!can_sign_in(&address, &new).await);

    let id = server.id().to_string();
    let reload = |text: &str| {
        config("keys", text);
        let sent = Command::new("kill").args(["-HUP", &id]).status().unwrap();
        assert!(sent.success());
    };
    reload(&format!("{start}{new_entry}"));
    wait_for("read the config file again");
    assert!(can_sign_in(&address, &new).await);
    assert!(!can_sign_in(&address, &old).await);

    // With a mistake in the file, the keys stay as they are.
    let hash = new_entry
        .split('"')
        .find(|text| text.starts_with("sha256:"));
    let pasted = new_entry.replace(hash.unwrap(), &new);
    for bad in [&pasted, "open = true\n", "", "keys = 5\n"] {
        reload(&format!("{bad}{start}"));
        wait_for("kept the old access keys");
        assert!(can_sign_in(&address, &new).await);
    }

    let sent = Command::new("kill").args(["-TERM", &id]).status().unwrap();
    assert!(sent.success());
    assert_eq!(server.wait().unwrap().code(), Some(0));
    wait_for("stopped");
    for key in [old, new] {
        // Not even a part of it.
        assert!(!all.contains(&key[..20]), "{all}");
    }
}
