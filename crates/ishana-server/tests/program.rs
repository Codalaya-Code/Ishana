//! Tests of the real program: its options, config file and exit codes.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, ChildStderr};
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
    let text =
        "open = true\nlisten = \"127.0.0.1:0\"\n[data]\nsave = false\n[logs]\nformat = \"json\"\n";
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

    let start = "listen = \"127.0.0.1:0\"\n[data]\nsave = false\n[logs]\nlevel = \"debug\"\n";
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

/// A connection in open mode that sends requests and waits for the answers.
#[cfg(unix)]
struct Connection(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
);

#[cfg(unix)]
impl Connection {
    async fn open(address: &str) -> Self {
        let (socket, _) = tokio_tungstenite::connect_async(address).await.unwrap();
        let mut connection = Self(socket);
        let auth = serde_json::json!({ "op": "auth", "version": 1 });
        connection.ask(auth).await.unwrap();
        connection
    }

    /// `None` if the server is gone.
    async fn ask(&mut self, request: serde_json::Value) -> Option<serde_json::Value> {
        let reply = self.try_to(request).await?;
        assert_eq!(reply["ok"], serde_json::json!(true), "{reply}");
        Some(reply)
    }

    /// Like `ask`, but the server can also refuse.
    async fn try_to(&mut self, mut request: serde_json::Value) -> Option<serde_json::Value> {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        request["id"] = 1.into();
        self.0.send(Message::text(request.to_string())).await.ok()?;
        loop {
            match self.0.next().await?.ok()? {
                Message::Text(text) => return Some(serde_json::from_str(&text).unwrap()),
                Message::Ping(_) => {}
                _ => return None,
            }
        }
    }
}

/// Starts the server and waits until it is ready. Returns its address too.
#[cfg(unix)]
fn start(mut command: Command) -> (Child, BufReader<ChildStderr>, String) {
    let mut server = command.stderr(Stdio::piped()).spawn().unwrap();
    let mut logs = BufReader::new(server.stderr.take().unwrap());
    let mut line = String::new();
    while !line.contains("listening on ") {
        line.clear();
        assert_ne!(logs.read_line(&mut line).unwrap(), 0, "it did not start");
    }
    let address = line.trim().rsplit(' ').next().unwrap().to_string();
    (server, logs, address)
}

/// Kills the server again and again while a client writes. Set `ISHANA_KILLS`
/// to test for longer.
#[cfg(unix)]
#[tokio::test]
async fn nothing_is_damaged_when_the_server_is_killed() {
    use serde_json::json;
    use std::time::Duration;

    let kills = std::env::var("ISHANA_KILLS").map_or(8, |kills| kills.parse().unwrap());
    // Several of these can run at once.
    let name = format!("killed-{}", std::process::id());
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&name);
    let text = format!("open = true\nlisten = \"127.0.0.1:0\"\n[data]\nfolder = {folder:?}\n");
    let path = config(&name, &text);
    // What was found after the last kill, and the last number sent since then.
    let (mut found, mut sent) = (0_u64, 0_u64);

    for kill in 0..=kills {
        let mut command = program();
        command.arg("--config").arg(&path);
        let (mut server, _logs, address) = start(command);

        let mut client = Connection::open(&address).await;
        let get = json!({ "op": "get", "path": "/" });
        let value = client.ask(get).await.unwrap()["value"].clone();
        let count = value["count"].as_u64().unwrap_or(0);
        assert!((found..=sent).contains(&count), "{found} {count} {sent}");
        // Each write also puts its number in one of 50 places, in turn. All of
        // them must be from the same moment as the count.
        for place in 0..50 {
            let last = (1..=count).rev().take(50).find(|n| n % 50 == place);
            let item = &value[format!("item {place}")]["n"];
            assert_eq!(item.as_u64(), last, "kill {kill}, item {place}");
        }
        // The client was cut off, so it must not look online.
        assert_ne!(value["online"], json!(true), "kill {kill}");
        (found, sent) = (count, count);
        if kill == kills {
            server.kill().unwrap();
            server.wait().unwrap();
            break;
        }

        for request in [
            json!({ "op": "onDisconnect", "action": "set", "path": "/online", "value": false }),
            json!({ "op": "set", "path": "/online", "value": true }),
        ] {
            client.ask(request).await.unwrap();
        }
        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(kill * 137 % 400));
            server.kill().unwrap();
            server.wait().unwrap();
        });
        loop {
            sent += 1;
            let text = "x".repeat(sent as usize % 500);
            let mut values = json!({ "count": sent });
            values[format!("item {}", sent % 50)] = json!({ "n": sent, "text": text });
            let update = json!({ "op": "update", "path": "/", "values": values });
            if client.ask(update).await.is_none() {
                break;
            }
        }
        killer.join().unwrap();
    }
    assert!(found > 0, "nothing was ever saved");
    fs::remove_dir_all(folder).unwrap();
    fs::remove_file(path).unwrap();
}

/// Asks for `/health`. Returns the status code and the text.
#[cfg(target_os = "linux")]
fn health(address: &str) -> (u16, String) {
    use std::io::Write;

    let address = address.strip_prefix("ws://").unwrap();
    let address = address.strip_suffix("/ws").unwrap();
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    let request = format!("GET /health HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, text) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, text.to_string())
}

/// Linux can limit how large the files of a program get, also while it runs. To
/// the server, that is a disk that gets full, and later has space again.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn it_keeps_answering_reads_when_the_disk_is_full() {
    use serde_json::json;
    use std::time::{Duration, Instant};

    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("full");
    let text = format!("open = true\nlisten = \"127.0.0.1:0\"\n[data]\nfolder = {folder:?}\n");
    let path = config("full", &text);
    // 6 MiB, in blocks of 512 bytes.
    let script = "trap '' XFSZ; ulimit -S -f 12288; exec \"$@\"";
    let limited = || {
        let mut command = Command::new("sh");
        command.args(["-c", script, "sh", env!("CARGO_BIN_EXE_ishana-server")]);
        command.arg("--config").arg(&path);
        command
    };
    let stop = |server: &Child| {
        let id = server.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &id]).status();
        assert!(sent.unwrap().success());
    };
    let set = |path: &str, value| json!({ "op": "set", "path": path, "value": value });
    let get = |path: &str| json!({ "op": "get", "path": path });
    let online =
        json!({ "op": "onDisconnect", "action": "set", "path": "/online", "value": false });

    // Once it is stopped while the disk is full, and once there is space again.
    for recovers in [false, true] {
        let _ = fs::remove_dir_all(&folder);
        let (mut server, mut logs, address) = start(limited());
        let mut guest = Connection::open(&address).await;
        guest.ask(online.clone()).await.unwrap();
        guest.ask(set("/online", json!(true))).await.unwrap();
        let mut client = Connection::open(&address).await;
        client.ask(set("/kept", json!(recovers))).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(health(&address), (200, "ok".into()));

        let mut written = 0;
        let refused = loop {
            let text = "x".repeat(300_000);
            let request = set(&format!("/large/{written}"), json!(text));
            let reply = client.try_to(request).await.unwrap();
            if reply["ok"] == json!(false) {
                break reply;
            }
            written += 1;
            assert!(written < 1000, "it never noticed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(refused["error"]["code"], json!("cannot_save"), "{refused}");
        let (status, text) = health(&address);
        assert_eq!((status, text.contains("cannot save")), (503, true));
        let cancel = json!({ "op": "onDisconnect", "action": "cancel", "path": "/online" });
        for request in [online.clone(), cancel] {
            let reply = client.try_to(request).await.unwrap();
            assert_eq!(reply["error"]["code"], json!("cannot_save"), "{reply}");
        }
        // Everything else goes on, also what was registered before.
        let reply = client.ask(get("/kept")).await.unwrap();
        assert_eq!(reply["value"], json!(recovers));
        drop(guest);
        let patience = Instant::now() + Duration::from_secs(10);
        while client.ask(get("/online")).await.unwrap()["value"] != json!(false) {
            assert!(Instant::now() < patience, "the guest still looks online");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        if recovers {
            let id = server.id().to_string();
            let freed = Command::new("prlimit")
                .args(["--pid", &id, "--fsize=unlimited"])
                .status();
            assert!(freed.unwrap().success());
            let patience = Instant::now() + Duration::from_secs(30);
            let after = set("/after", json!(written));
            while client.try_to(after.clone()).await.unwrap()["ok"] == json!(false) {
                assert!(Instant::now() < patience, "it did not recover");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(health(&address), (200, "ok".into()));
        }
        stop(&server);
        let code = server.wait().unwrap().code();
        assert_eq!(code, Some(i32::from(!recovers)));
        let mut rest = String::new();
        logs.read_to_string(&mut rest).unwrap();
        assert!(rest.contains("ERROR cannot save"), "{rest}");
        let expected = if recovers {
            "saving works again"
        } else {
            "the last changes could not be saved"
        };
        assert!(rest.contains(expected), "{rest}");

        let mut command = program();
        command.arg("--config").arg(&path);
        let (mut server, _logs, address) = start(command);
        let mut client = Connection::open(&address).await;
        let all = client.ask(get("/")).await.unwrap()["value"].clone();
        let small = (&all["kept"], &all["online"]);
        assert_eq!(small, (&json!(recovers), &json!(false)));
        if recovers {
            // Everything that was accepted is there.
            assert_eq!(all["after"], json!(written));
            assert_eq!(all["large"].as_object().unwrap().len(), written);
        }
        stop(&server);
        assert_eq!(server.wait().unwrap().code(), Some(0));
    }
    fs::remove_dir_all(folder).unwrap();
    fs::remove_file(path).unwrap();
}
