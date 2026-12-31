//! Access keys: signing in, and what each key can read and write.

use futures_util::StreamExt;
use ishana_protocol::close;
use ishana_server::{Config, Server};
use serde_json::{Value, json};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::common::{Client, TestKey, TestServer, error_code, follow};
use crate::live::Numbers;

#[tokio::test]
async fn only_a_valid_key_can_sign_in() {
    let key = TestKey::new("web", &["/a"], &["/a"]);
    let other = TestKey::new("web", &["/a"], &["/a"]);
    assert_ne!(key.secret, other.secret);
    let server = TestServer::start_with_keys(&[&key]).await;
    let hash = key
        .entry
        .split('"')
        .find(|text| text.starts_with("sha256:"));

    let mut client = server.client_with(&key).await;
    assert_eq!(client.set("/a", json!(1)).await, 1);
    for (wrong, code) in [
        (json!(other.secret), "auth_failed"),
        (json!(hash.unwrap()), "auth_failed"),
        (json!(key.secret.to_uppercase()), "auth_failed"),
        (json!(format!("{} ", key.secret)), "auth_failed"),
        (json!("web"), "auth_failed"),
        (json!(""), "auth_failed"),
        (Value::Null, "auth_failed"),
        (json!(5), "auth_required"),
    ] {
        let mut client = server.connect().await;
        let mut auth = json!({ "op": "auth", "version": 1 });
        if !wrong.is_null() {
            auth["key"] = wrong.clone();
        }
        // Sent before the answer to `auth`, so it must not be carried out.
        client.send(auth).await;
        client
            .send(json!({ "op": "set", "path": "/a", "value": 2 }))
            .await;
        let reply = client.receive().await;
        assert_eq!(error_code(&reply), code, "{wrong}");
        assert_eq!(client.closed().await, Some(close::AUTH), "{wrong}");
    }
    assert_eq!(client.get("/a").await, json!(1));
}

/// Every operation, at the path a key has and at those around it.
#[tokio::test]
async fn each_operation_needs_access_to_its_path() {
    let all = TestKey::new("all", &["/"], &["/"]);
    let reader = TestKey::new("reader", &["/users/user_1"], &[]);
    let writer = TestKey::new("writer", &[], &["/users/user_1"]);
    let server = TestServer::start_with_keys(&[&all, &reader, &writer]).await;
    let mut all = server.client_with(&all).await;
    all.set("/users/user_1/name", json!("John")).await;

    let read = |op: &str| json!({ "op": op });
    let on_disconnect = |action: &str| json!({ "op": "onDisconnect", "action": action });
    let requests = [
        (read("get"), "read"),
        (read("subscribe"), "read"),
        (json!({ "op": "set", "value": { "x": 1 } }), "write"),
        (json!({ "op": "set", "value": null }), "write"),
        (json!({ "op": "update", "values": { "x": 1 } }), "write"),
        (json!({ "op": "update", "values": {} }), "write"),
        (json!({ "op": "delete" }), "write"),
        (on_disconnect("delete"), "write"),
    ];
    for (key, kind) in [(&reader, "read"), (&writer, "write")] {
        for (request, needs) in &requests {
            for (path, inside) in [
                ("/users/user_1", true),
                ("/users/user_1/name", true),
                ("/users/user_1/new/deep", true),
                ("/", false),
                ("/users", false),
                ("/users/user_10", false),
                ("/users/user_2", false),
                ("/user_1", false),
                ("/nothing", false),
            ] {
                // A new client each time, so its limits and writes start fresh.
                let mut client = server.client_with(key).await;
                let mut request = request.clone();
                request["path"] = json!(path);
                let reply = client.ask(request.clone()).await;
                if inside && kind == *needs {
                    assert_eq!(reply["ok"], json!(true), "{kind} {request} {reply}");
                } else {
                    assert_eq!(error_code(&reply), "forbidden", "{kind} {request}");
                    // It names the path that was asked for, and no data.
                    let message = reply["error"]["message"].as_str().unwrap();
                    assert_eq!(message, format!("no {needs} access to {path}"));
                }
            }
        }
    }

    // These need no access, because they only undo.
    let mut client = server.client_with(&reader).await;
    let mut cancel = on_disconnect("cancel");
    cancel["path"] = json!("/anything");
    assert_eq!(client.ask(cancel).await["ok"], json!(true));
    let (sub, _) = client.subscribe("/users/user_1").await;
    let reply = client.ask(json!({ "op": "unsubscribe", "sub": sub })).await;
    assert_eq!(reply["ok"], json!(true));
}

/// Whether a path is one of `allowed` or below it, judged by the text alone.
fn covered(allowed: &[String], path: &str) -> bool {
    let full = |text: &str| format!("{}/", text.trim_end_matches('/'));
    let mut allowed = allowed.iter();
    allowed.any(|allowed| full(path).starts_with(&full(allowed)))
}

/// Calls `visit` with the path of every plain value.
fn leaves(path: &str, value: &Value, visit: &mut impl FnMut(&str, &Value)) {
    match value {
        Value::Object(children) => {
            for (key, child) in children {
                let path = format!("{}/{key}", path.trim_end_matches('/'));
                leaves(&path, child, visit);
            }
        }
        Value::Null => {}
        plain => visit(path, plain),
    }
}

/// All plain values, except those at the given paths and below.
fn outside(value: &Value, allowed: &[String]) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    leaves("/", value, &mut |path, value| {
        if !covered(allowed, path) {
            found.push((path.to_string(), value.clone()));
        }
    });
    found
}

struct Guest {
    client: Client,
    read: Vec<String>,
    write: Vec<String>,
    sub: Option<(u64, String, Value)>,
}

/// Clients with random keys do random things. None of them may ever see or
/// change anything that its key does not open.
#[tokio::test(flavor = "multi_thread")]
async fn no_key_reaches_outside_its_paths() {
    for seed in 1..=8 {
        let mut numbers = Numbers(seed);
        let all = TestKey::new("all", &["/"], &["/"]);
        let mut keys = Vec::new();
        for number in 0..4 {
            let mut paths = || -> Vec<String> {
                let count = 1 + numbers.below(2);
                (0..count).map(|_| numbers.path()).collect()
            };
            let (read, write) = (paths(), paths());
            let texts = |paths: &[String]| paths.to_vec();
            let key = {
                let read: Vec<&str> = read.iter().map(String::as_str).collect();
                let write: Vec<&str> = write.iter().map(String::as_str).collect();
                TestKey::new(&format!("key {number}"), &read, &write)
            };
            keys.push((key, texts(&read), texts(&write)));
        }
        let mut listed: Vec<&TestKey> = keys.iter().map(|(key, ..)| key).collect();
        listed.push(&all);
        let server = TestServer::start_with_keys(&listed).await;
        let mut all = server.client_with(&all).await;
        let mut guests = Vec::new();
        for (key, read, write) in &keys {
            guests.push(Guest {
                client: server.client_with(key).await,
                read: read.clone(),
                write: write.clone(),
                sub: None,
            });
        }

        let mut data = Value::Null;
        for round in 0..250 {
            // Every value is different, so it cannot be mistaken for another.
            let value = match numbers.below(4) {
                0 => json!({ "k0": round, "k1": { "k2": format!("{round}") } }),
                1 => Value::Null,
                _ => json!(round),
            };
            let path = numbers.path();
            // Now and then, someone with full access changes something.
            if numbers.below(4) == 0 {
                all.set(&path, value).await;
                data = all.get("/").await;
            } else {
                let guest = &mut guests[numbers.below(4) as usize];
                data = act(guest, &mut all, &mut numbers, data, path, value).await;
            }
            for guest in &mut guests {
                catch_up(guest, &data).await;
            }
        }
    }
}

/// One guest does something. Returns the data after it.
async fn act(
    guest: &mut Guest,
    all: &mut Client,
    numbers: &mut Numbers,
    before: Value,
    path: String,
    value: Value,
) -> Value {
    let place = if path == "/" { "" } else { &path };
    let current = before.pointer(place).cloned().unwrap_or(Value::Null);
    let request = match numbers.below(5) {
        0 => {
            let reply = guest.client.ask(json!({ "op": "get", "path": path })).await;
            if covered(&guest.read, &path) {
                assert_eq!(reply["value"], current);
            } else {
                assert_eq!(error_code(&reply), "forbidden");
            }
            return before;
        }
        1 => {
            if let Some((sub, ..)) = guest.sub.take() {
                let request = json!({ "op": "unsubscribe", "sub": sub });
                guest.client.ask(request).await;
            }
            let request = json!({ "op": "subscribe", "path": path });
            let reply = guest.client.ask(request).await;
            if covered(&guest.read, &path) {
                assert_eq!(reply["value"], current);
                guest.sub = Some((reply["sub"].as_u64().unwrap(), path, current));
            } else {
                assert_eq!(error_code(&reply), "forbidden");
            }
            return before;
        }
        2 => json!({ "op": "update", "path": path, "values": { "k0": value, "k1": null } }),
        3 => json!({ "op": "delete", "path": path }),
        _ => json!({ "op": "set", "path": path, "value": value }),
    };
    // Its own event can follow the answer, so do not use `ask` after this.
    let id = guest.client.send(request.clone()).await;
    let reply = guest.client.receive().await;
    assert_eq!(reply["id"], json!(id));
    let after = all.get("/").await;

    // A plain value above the path would be replaced, unless nothing is written.
    let writes = request["op"] != "delete" && value_is_written(&request);
    let mut above = None;
    leaves("/", &before, &mut |leaf, _| {
        if leaf != path && covered(&[leaf.to_string()], &path) {
            above = Some(leaf.to_string());
        }
    });
    let above_is_open = above.is_none_or(|above| covered(&guest.write, &above));
    let allowed = covered(&guest.write, &path) && (!writes || above_is_open);
    if allowed {
        assert_eq!(reply["ok"], json!(true), "{request} {reply}");
    } else {
        assert_eq!(error_code(&reply), "forbidden", "{request} {before}");
        assert_eq!(before, after, "{request}");
    }
    let (kept, now) = (
        outside(&before, &guest.write),
        outside(&after, &guest.write),
    );
    assert_eq!(
        kept, now,
        "{request} changed something outside {:?}",
        guest.write
    );
    after
}

fn value_is_written(request: &Value) -> bool {
    let value = &request["value"];
    let child = &request["values"]["k0"];
    !value.is_null() || !child.is_null()
}

/// Reads the waiting events, and compares the guest's copy with the data.
async fn catch_up(guest: &mut Guest, data: &Value) {
    let id = guest.client.send(json!({ "op": "ping" })).await;
    loop {
        let message = guest.client.receive().await;
        if message["id"] == json!(id) {
            break;
        }
        let (sub, _, copy) = guest.sub.as_mut().expect("an event without a subscription");
        assert_eq!(message["sub"], json!(sub));
        follow(copy, &message);
    }
    if let Some((_, path, copy)) = &guest.sub {
        assert!(covered(&guest.read, path));
        let place = if path == "/" { "" } else { path };
        assert_eq!(data.pointer(place).unwrap_or(&Value::Null), copy, "{path}");
    }
}

#[tokio::test]
async fn keys_replace_the_rules_of_open_mode() {
    let key = TestKey::new("web", &["/"], &[]);
    let server = TestServer::start_with_keys(&[&key]).await;
    // Pages from any site can connect, because they need a key as well.
    let mut request = format!("ws://{}/ws", server.address)
        .into_client_request()
        .unwrap();
    let origin = "https://example.com".parse().unwrap();
    request.headers_mut().insert("origin", origin);
    let (socket, _) = connect_async(request).await.unwrap();
    let mut client = Client { socket, next_id: 1 };
    let reply = client.ask(json!({ "op": "auth", "version": 1 })).await;
    assert_eq!(error_code(&reply), "auth_failed");

    let page = crate::requests::fetch(&server, "/demo").await;
    assert!(page.starts_with("HTTP/1.1 404"), "{page}");

    // Other computers are allowed too. This only takes the port.
    let public = format!(
        "listen = \"0.0.0.0:0\"\n[data]\nsave = false\n{}",
        key.entry
    );
    let config = Config::parse(&public).unwrap();
    assert!(Server::bind(&config).await.is_ok());
    let open = Config::parse("open = true\nlisten = \"0.0.0.0:0\"").unwrap();
    assert!(Server::bind(&open).await.is_err());
}

/// The same key with other paths.
fn changed(key: &TestKey, read: &[&str], write: &[&str]) -> TestKey {
    let end = key.entry.find("read = ").unwrap();
    TestKey {
        secret: key.secret.clone(),
        entry: format!("{}read = {read:?}\nwrite = {write:?}\n", &key.entry[..end]),
    }
}

async fn register(client: &mut Client, path: &str) {
    let request = json!({ "op": "onDisconnect", "action": "set", "path": path, "value": "gone" });
    assert_eq!(client.ask(request).await["ok"], json!(true));
}

#[tokio::test]
async fn removing_a_key_stops_its_clients_at_once() {
    let all = TestKey::new("all", &["/"], &["/"]);
    let leaked = TestKey::new("leaked", &["/a"], &["/a"]);
    let mut server = TestServer::start_with_keys(&[&all, &leaked]).await;
    let mut watcher = server.client_with(&all).await;
    let mut thief = server.client_with(&leaked).await;
    let mut waiting = server.connect().await;
    watcher.subscribe("/").await;
    thief.subscribe("/a").await;
    register(&mut thief, "/a/status").await;
    register(&mut watcher, "/b").await;

    // It reads all the time, so its connection ends as soon as possible. Its
    // `onDisconnect` writes would run then.
    let thief = tokio::spawn(async move {
        let code = thief.closed().await;
        while let Some(Ok(_)) = thief.socket.next().await {}
        code
    });
    let new = TestKey::new("new", &["/a"], &[]);
    server.replace_keys(&[&new, &all]).await;
    // Nothing that happens from here on reaches the removed key.
    let mut other = server.client_with(&all).await;
    other.set("/a/secret", json!(1)).await;
    assert_eq!(thief.await.unwrap(), Some(close::AUTH));

    // It cannot come back, on a connection that was already open or a new one.
    waiting
        .send(json!({ "op": "auth", "version": 1, "key": leaked.secret }))
        .await;
    assert_eq!(error_code(&waiting.receive().await), "auth_failed");
    assert_eq!(
        server.client_with(&new).await.get("/a/secret").await,
        json!(1)
    );

    // Others keep their connection and subscriptions, and see no write by the
    // removed key.
    assert_eq!(watcher.receive().await["path"], json!("/a/secret"));
    watcher.expect_silence().await;
    assert_eq!(watcher.get("/").await, json!({ "a": { "secret": 1 } }));
    // Their `onDisconnect` writes still run.
    watcher.socket.close(None).await.unwrap();
    while other.get("/b").await != json!("gone") {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn changing_a_key_makes_its_clients_reconnect() {
    let all = TestKey::new("all", &["/"], &["/"]);
    let key = TestKey::new("app", &["/a", "/b"], &["/a", "/b"]);
    let mut server = TestServer::start_with_keys(&[&all, &key]).await;
    let mut watcher = server.client_with(&all).await;
    let mut client = server.client_with(&key).await;
    register(&mut client, "/a/x").await;
    register(&mut client, "/b/x").await;

    // The same paths in another order are no change.
    server
        .replace_keys(&[&changed(&key, &["/b", "/a"], &["/b", "/a"]), &all])
        .await;
    client.expect_silence().await;

    let less = changed(&key, &["/b"], &["/b"]);
    server.replace_keys(&[&all, &less]).await;
    assert_eq!(client.closed().await, Some(close::ACCESS_CHANGED));
    // Of its `onDisconnect` writes, only the one it could make now has run.
    while watcher.get("/b/x").await != json!("gone") {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(watcher.get("/a").await, Value::Null);

    let mut client = server.client_with(&less).await;
    assert_eq!(client.get("/b/x").await, json!("gone"));
    let reply = client.ask(json!({ "op": "get", "path": "/a" })).await;
    assert_eq!(error_code(&reply), "forbidden");
}

#[tokio::test]
async fn open_mode_cannot_change_while_running() {
    let key = TestKey::new("web", &["/"], &["/"]);
    let mut open = TestServer::start().await;
    let keys = crate::common::with_keys(&[&key]).keys;
    assert!(open.keys.replace(keys).await.is_err());
    let mut client = open.client().await;
    client.set("/a", json!(1)).await;

    let mut closed = TestServer::start_with_keys(&[&key]).await;
    assert!(closed.keys.replace(Config::default().keys).await.is_err());
    let mut client = closed.connect().await;
    let reply = client.ask(json!({ "op": "auth", "version": 1 })).await;
    assert_eq!(error_code(&reply), "auth_failed");
}
