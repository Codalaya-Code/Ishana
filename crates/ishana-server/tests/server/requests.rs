//! Requests, limits, and how connections start and end.

use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt, future};
use ishana_protocol::close;
use ishana_server::{Limits, Timings};
use serde_json::{Map, Value, json};
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, connect_async};

use crate::common::{SOON, TestKey, TestServer, error_code};
use crate::live::Numbers;

#[tokio::test]
async fn one_client_reads_what_another_wrote() {
    let server = TestServer::start().await;
    let mut writer = server.client().await;
    let mut reader = server.client().await;

    let user = json!({ "name": "John", "age": 25, "tags": ["a", null] });
    assert_eq!(writer.set("/users/user_1", user.clone()).await, 1);
    assert_eq!(reader.get("/users/user_1").await, user);
    assert_eq!(reader.get("/users/user_1/age").await, json!(25));
    assert_eq!(reader.get("/missing").await, json!(null));

    let request =
        json!({ "op": "update", "path": "/users/user_1", "values": { "age": 26, "tags": null } });
    assert_eq!(reader.ask(request).await["rev"], json!(2));
    let expected = json!({ "name": "John", "age": 26 });
    assert_eq!(writer.get("/users/user_1").await, expected);

    let request = json!({ "op": "delete", "path": "/users/user_1" });
    assert_eq!(writer.ask(request).await["rev"], json!(3));
    assert_eq!(reader.get("/").await, json!(null));
}

/// The guide, split where it starts to use access keys.
fn guide() -> (&'static str, &'static str) {
    let guide = include_str!("../../../../docs/try-it.md");
    guide.split_once("\n## Use access keys\n").unwrap()
}

/// The messages in a part of the guide.
fn messages(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn the_access_keys_in_the_guide_are_right() {
    let (_, text) = guide();
    let messages = messages(text);
    assert_eq!(messages.len(), 8);
    for path in ["read = [\"/public\"]", "write = [\"/public/chat\"]"] {
        assert!(text.contains(path));
    }
    let key = TestKey::new("web", &["/public"], &["/public/chat"]);
    let server = TestServer::start_with_keys(&[&key]).await;
    let mut client = server.client_with(&key).await;
    for pair in messages.chunks(2) {
        client.send_text(pair[0].to_string()).await;
        assert_eq!(client.receive().await, pair[1], "{}", pair[0]);
    }
}

/// The first part of the guide uses two clients. The first one watches, and the second one does
/// everything else.
#[tokio::test]
async fn the_examples_in_the_guide_are_right() {
    let (open, _) = guide();
    let messages = messages(open);
    assert!(messages.len() > 40);

    let server = TestServer::start().await;
    let mut first = server.client().await;
    let mut second = server.client().await;
    let mut request = Value::Null;
    for message in messages {
        let watching = matches!(request["op"].as_str(), Some("subscribe" | "unsubscribe"));
        if message.get("op").is_some() {
            request = message;
            let text = request.to_string();
            match request["op"].as_str() {
                Some("subscribe" | "unsubscribe") => first.send_text(text).await,
                _ => second.send_text(text).await,
            }
        } else if message.get("event").is_some() {
            if request["op"] == "onDisconnect" {
                // Here the guide says to stop the second client.
                second = server.client().await;
            }
            assert_eq!(first.receive().await, message, "{request}");
        } else {
            let client = if watching { &mut first } else { &mut second };
            let mut reply = client.receive().await;
            if request["op"] == "ping" {
                assert!(reply["time"].is_u64());
                reply["time"] = message["time"].clone();
            }
            assert_eq!(reply, message, "{request}");
        }
    }
    first.expect_silence().await;
    second.expect_silence().await;
}

#[tokio::test]
async fn bad_messages_get_an_error_and_the_connection_stays_open() {
    let server = TestServer::start().await;
    let mut client = server.client().await;
    let refused = include_str!("../../../ishana-protocol/tests/examples/refused.json");
    let refused: Vec<Value> = serde_json::from_str(refused).unwrap();
    assert!(!refused.is_empty());
    for example in refused {
        client.send_text(example["text"].as_str().unwrap()).await;
        let reply = client.receive().await;
        assert_eq!(reply["id"], example["id"], "{example}");
        assert_eq!(error_code(&reply), example["code"], "{example}");
    }
    client.set("/still", json!("works")).await;
    assert_eq!(client.get("/still").await, json!("works"));
}

/// Changes a few characters at random.
fn damage(text: &str, numbers: &mut Numbers) -> String {
    const ODD: [&str; 14] = [
        "\"", "{", "}", "[", "]", ":", ",", "\\", "/", "null", "-1e999", "\u{0}", "é", "\\ud800",
    ];
    let mut parts: Vec<String> = text.chars().map(String::from).collect();
    for _ in 0..=numbers.below(3) {
        let place = numbers.below(parts.len() as u64) as usize;
        let end = (place + 1 + numbers.below(12) as usize).min(parts.len());
        match numbers.below(4) {
            0 => parts[place] = ODD[numbers.below(14) as usize].into(),
            1 => parts.insert(place, ODD[numbers.below(14) as usize].into()),
            2 => drop(parts.drain(place..end)),
            _ => parts.extend_from_within(place..end),
        }
        if parts.is_empty() {
            break;
        }
    }
    parts.concat()
}

/// Every damaged message gets one answer, whatever is wrong with it.
#[tokio::test(flavor = "multi_thread")]
async fn damaged_messages_never_break_the_server() {
    const MESSAGES: [&str; 11] = [
        r#"{"id":1,"op":"auth","version":1,"key":"abc"}"#,
        r#"{"id":2,"op":"get","path":"/users/user_1"}"#,
        r#"{"id":3,"op":"set","path":"/users/user_1","value":{"name":"John","age":25.5}}"#,
        r#"{"id":4,"op":"set","path":"/list","value":[1,null,{"a":[]},"text"]}"#,
        r#"{"id":5,"op":"set","path":"/users/time","value":{".sv":"timestamp"}}"#,
        r#"{"id":6,"op":"update","path":"/users","values":{"a":null,"b":{"c":true}}}"#,
        r#"{"id":7,"op":"delete","path":"/users/user_1/name"}"#,
        r#"{"id":8,"op":"subscribe","path":"/"}"#,
        r#"{"id":9,"op":"unsubscribe","sub":1}"#,
        r#"{"id":10,"op":"onDisconnect","action":"set","path":"/users/x","value":[1]}"#,
        r#"{"id":11,"op":"ping"}"#,
    ];
    let server = TestServer::start().await;
    let work = (1..=8).map(|seed| {
        let client = server.client();
        async move {
            let mut client = client.await;
            let mut numbers = Numbers(seed);
            for _ in 0..1_500 {
                let text = MESSAGES[numbers.below(11) as usize];
                let text = damage(text, &mut numbers);
                client.send_text(text.clone()).await;
                loop {
                    let message = client.receive().await;
                    if message.get("event").is_none() {
                        assert!(message["ok"].is_boolean(), "{text}: {message}");
                        break;
                    }
                }
            }
        }
    });
    future::join_all(work).await;
    let mut client = server.client().await;
    // One of the messages may have made the whole database a list.
    client.set("/", json!(null)).await;
    client.set("/still", json!("works")).await;
    assert_eq!(client.get("/still").await, json!("works"));
}

#[tokio::test]
async fn each_kind_of_mistake_has_its_own_code() {
    let server = TestServer::start().await;
    let mut client = server.client().await;
    client.set("/list", json!([1, 2])).await;
    for (request, code) in [
        (json!({ "op": "get", "path": "users" }), "invalid_path"),
        (json!({ "op": "get", "path": "/a//b" }), "invalid_path"),
        (
            json!({ "op": "set", "path": "/a", "value": { "b.c": 1 } }),
            "invalid_value",
        ),
        (
            json!({ "op": "set", "path": "/a", "value": { ".sv": "time" } }),
            "invalid_value",
        ),
        (
            json!({ "op": "update", "path": "/a", "values": { "b/c": 1 } }),
            "invalid_value",
        ),
        (
            json!({ "op": "set", "path": "/list/0", "value": 1 }),
            "inside_array",
        ),
        (json!({ "op": "delete", "path": "/list/0" }), "inside_array"),
        (json!({ "op": "auth", "version": 1 }), "bad_request"),
        (json!({ "op": "subscribe", "path": "a" }), "invalid_path"),
        (
            json!({ "op": "unsubscribe", "sub": 1 }),
            "unknown_subscription",
        ),
        (
            json!({ "op": "onDisconnect", "action": "set", "path": "/a", "value": { "b.c": 1 } }),
            "invalid_value",
        ),
    ] {
        let reply = client.ask(request.clone()).await;
        assert_eq!(error_code(&reply), code, "{request}");
    }
    assert_eq!(client.get("/").await, json!({ "list": [1, 2] }));
}

#[tokio::test]
async fn ping_returns_the_server_time() {
    let server = TestServer::start().await;
    let reply = server.client().await.ask(json!({ "op": "ping" })).await;
    // Any time after 2025 will do.
    assert!(reply["time"].as_u64().unwrap() > 1_735_689_600_000);
}

#[tokio::test]
async fn the_first_message_must_be_auth() {
    let server = TestServer::start().await;
    for (message, id, code) in [
        ("hello", json!(null), "auth_required"),
        (
            r#"{"id":7,"op":"get","path":"/"}"#,
            json!(7),
            "auth_required",
        ),
        (r#"{"id":7,"op":"auth"}"#, json!(7), "auth_required"),
        (
            r#"{"id":7,"op":"auth","version":2,"key":[]}"#,
            json!(7),
            "unsupported_version",
        ),
    ] {
        let mut client = server.connect().await;
        client.send_text(message).await;
        let reply = client.receive().await;
        assert_eq!(reply["id"], id, "{message}");
        assert_eq!(error_code(&reply), code, "{message}");
        let expected = if code == "unsupported_version" {
            assert_eq!(reply["error"]["versions"], json!([1]));
            close::UNSUPPORTED_VERSION
        } else {
            close::AUTH
        };
        assert_eq!(client.closed().await, Some(expected), "{message}");
    }
}

#[tokio::test]
async fn auth_must_arrive_in_time() {
    let timings = Timings {
        auth: Duration::from_millis(200),
        ..Timings::default()
    };
    let server = TestServer::start_with(Limits::default(), timings).await;
    let mut signed_in = server.client().await;
    let mut late = server.connect().await;
    assert_eq!(late.closed().await, Some(close::AUTH));
    // The deadline does not apply once a client has signed in.
    assert_eq!(signed_in.get("/").await, json!(null));
}

#[tokio::test]
async fn requests_can_follow_auth_without_waiting() {
    let server = TestServer::start().await;
    let mut client = server.connect().await;
    client.send(json!({ "op": "auth", "version": 1 })).await;
    client
        .send(json!({ "op": "set", "path": "/a", "value": 1 }))
        .await;
    client.send(json!({ "op": "get", "path": "/a" })).await;
    client.receive().await;
    client.receive().await;
    assert_eq!(client.receive().await["value"], json!(1));
}

#[tokio::test]
async fn binary_frames_close_the_connection() {
    let server = TestServer::start().await;
    let mut client = server.client().await;
    let message = Message::binary(b"{}".to_vec());
    client.socket.send(message).await.unwrap();
    assert_eq!(client.closed().await, Some(close::BINARY_FRAME));
}

#[tokio::test]
async fn messages_have_a_size_limit() {
    let limits = Limits {
        message_bytes: 100_000,
        ..Limits::default()
    };
    let server = TestServer::start_with(limits, Timings::default()).await;
    let mut client = server.client().await;
    client.set("/a", json!("x".repeat(99_000))).await;

    // Much too large, so the server refuses it before all of it has arrived.
    for size in [100_001, 20_000_000] {
        let (mut sink, stream) = server.client().await.socket.split();
        let sending = tokio::spawn(async move {
            let _ = sink.send(Message::text("x".repeat(size))).await;
            sink
        });
        let mut stream = stream;
        let code = loop {
            match timeout(SOON, stream.next()).await.unwrap() {
                Some(Ok(Message::Close(Some(frame)))) => break u16::from(frame.code),
                Some(Ok(_)) => {}
                other => panic!("{size}: expected a close code, got {other:?}"),
            }
        };
        assert_eq!(code, close::MESSAGE_TOO_LARGE);
        sending.abort();
    }
    assert_eq!(client.get("/a").await.as_str().unwrap().len(), 99_000);
}

#[tokio::test]
async fn reads_have_a_size_limit() {
    let limits = Limits {
        read_bytes: 200_000,
        ..Limits::default()
    };
    let server = TestServer::start_with(limits, Timings::default()).await;
    let mut client = server.client().await;
    let half = json!("x".repeat(150_000));
    client.set("/big/a", half.clone()).await;
    assert_eq!(client.get("/big").await, json!({ "a": half }));

    client.set("/big/b", half.clone()).await;
    let reply = client.ask(json!({ "op": "get", "path": "/big" })).await;
    assert_eq!(error_code(&reply), "too_large");
    assert_eq!(client.get("/big/b").await, half);
}

#[tokio::test]
async fn silent_clients_are_cut_off_and_others_are_not() {
    let timings = Timings {
        ping: Duration::from_millis(100),
        silence: Duration::from_millis(500),
        ..Timings::default()
    };
    let server = TestServer::start_with(Limits::default(), timings).await;

    // This client reads, so it answers the server's pings.
    let mut quiet = server.client().await;
    assert!(
        timeout(Duration::from_millis(1500), quiet.closed())
            .await
            .is_err()
    );
    assert_eq!(quiet.get("/").await, json!(null));

    // This one does not read, so it answers nothing.
    let mut silent = server.client().await;
    sleep(Duration::from_millis(1500)).await;
    let request = Message::text(r#"{"id":9,"op":"set","path":"/late","value":1}"#);
    let _ = silent.socket.send(request).await;
    assert_eq!(silent.closed().await, None);
    let mut other = server.client().await;
    assert_eq!(other.get("/late").await, json!(null));
}

#[tokio::test]
async fn a_client_can_leave_cleanly() {
    let server = TestServer::start().await;
    let mut client = server.client().await;
    client
        .send(json!({ "op": "set", "path": "/last", "value": "words" }))
        .await;
    client.socket.close(None).await.unwrap();
    // The answer may still arrive, but the end must not be an error.
    while let Some(message) = timeout(SOON, client.socket.next()).await.unwrap() {
        message.expect("the server did not finish closing");
    }
    let mut other = server.client().await;
    assert_eq!(other.get("/last").await, json!("words"));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_clients_write_at_once() {
    const CLIENTS: u64 = 100;
    // More than a client's unanswered requests, so the server has to pause it.
    const WRITES: u64 = 250;

    let server = TestServer::start().await;
    let clients = future::join_all((0..CLIENTS).map(|_| server.client())).await;
    let work = clients.into_iter().enumerate().map(|(n, client)| {
        tokio::spawn(async move {
            let next_id = client.next_id;
            let (mut sink, mut stream) = client.socket.split();
            let sending = tokio::spawn(async move {
                for i in 0..WRITES {
                    let request = json!({
                        "id": next_id + i, "op": "update", "path": format!("/clients/{n}"),
                        "values": { "last": i, format!("write_{i}"): true },
                    });
                    sink.send(Message::text(request.to_string())).await.unwrap();
                }
            });
            let mut last_rev = 0;
            for _ in 0..WRITES {
                let message = timeout(SOON, stream.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                let reply: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(reply["ok"], json!(true), "{reply}");
                let rev = reply["rev"].as_u64().unwrap();
                assert!(rev > last_rev);
                last_rev = rev;
            }
            sending.await.unwrap();
        })
    });
    for result in future::join_all(work).await {
        result.unwrap();
    }

    let mut client = server.client().await;
    let reply = client.ask(json!({ "op": "get", "path": "/clients" })).await;
    assert_eq!(reply["rev"], json!(CLIENTS * WRITES));
    let data = reply["value"].as_object().unwrap();
    assert_eq!(data.len() as u64, CLIENTS);
    for client in data.values() {
        assert_eq!(client["last"], json!(WRITES - 1));
        assert_eq!(client.as_object().unwrap().len() as u64, WRITES + 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_reads_late_still_gets_every_answer() {
    // More than the server's send queue holds, and too much data for the
    // network buffers, so the server has to stop reading for a while.
    const REQUESTS: usize = 3000;

    let server = TestServer::start().await;
    let mut late = server.client().await;
    late.set("/text", json!("x".repeat(10_000))).await;
    for _ in 0..REQUESTS {
        late.send(json!({ "op": "get", "path": "/text" })).await;
    }
    let mut other = server.client().await;
    other.set("/n", json!(1)).await;
    for n in 0..REQUESTS {
        // The first two requests were `auth` and `set`.
        assert_eq!(late.receive().await["id"], json!(n + 3));
    }
}

#[tokio::test]
async fn clients_that_vanish_do_not_disturb_others() {
    use tokio::io::AsyncWriteExt;

    let server = TestServer::start().await;
    let mut client = server.client().await;
    for n in 0..50 {
        let vanishing = server.client().await;
        let MaybeTlsStream::Plain(mut stream) = vanishing.socket.into_inner() else {
            panic!("expected a plain connection");
        };
        // A frame that promises 100 bytes and ends after a few.
        stream
            .write_all(&[0x81, 0x80 | 100, 1, 2, 3, 4, 5])
            .await
            .unwrap();
        drop(stream);
        client.set("/n", json!(n)).await;
    }
    // Others stop halfway through the first request.
    let mut stream = TcpStream::connect(&server.address).await.unwrap();
    stream.write_all(b"GET /ws HTTP/1.1\r\nHo").await.unwrap();
    drop(stream);
    assert_eq!(client.get("/n").await, json!(49));
}

#[tokio::test(flavor = "multi_thread")]
async fn large_reads_do_not_hold_up_other_clients() {
    const READS: u32 = 40;

    let server = TestServer::start().await;
    let mut other = server.client().await;
    let numbers: Vec<u32> = (0..100_000).collect();
    for n in 0..8 {
        other.set(&format!("/big/{n}"), json!(numbers)).await;
    }
    let big = other.get("/big").await;
    let start = Instant::now();
    assert!(serde_json::to_string(&big).unwrap().len() > 4_000_000);
    let one_conversion = start.elapsed();

    let mut reader = server.client().await;
    for _ in 0..READS {
        reader.send(json!({ "op": "get", "path": "/big" })).await;
    }
    // Let the requests reach the engine first.
    sleep(Duration::from_millis(50)).await;
    let start = Instant::now();
    other.set("/small", json!(1)).await;
    let waited = start.elapsed();
    // Behind all the conversions, this would take about READS times as long.
    assert!(
        waited < one_conversion * READS / 4,
        "waited {waited:?}, and one conversion takes {one_conversion:?}"
    );
}

#[tokio::test]
async fn only_local_pages_can_connect() {
    let server = TestServer::start().await;
    let connect = async |origin: &str| {
        let mut request = format!("ws://{}/ws", server.address)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        headers.insert("origin", origin.parse().unwrap());
        connect_async(request).await
    };
    assert!(connect("http://localhost:3000").await.is_ok());
    for origin in ["https://example.com", "null"] {
        match connect(origin).await {
            Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 403),
            other => panic!("{origin}: {other:?}"),
        }
    }
}

/// Asks for a page and returns the whole response as text.
pub async fn fetch(server: &TestServer, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = TcpStream::connect(&server.address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn health_can_be_checked() {
    let server = TestServer::start().await;
    let response = fetch(&server, "/health").await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("ok"), "{response}");
}

#[tokio::test]
async fn the_demo_page_and_its_files_are_served() {
    let server = TestServer::start().await;
    let page = fetch(&server, "/demo").await;
    assert!(page.contains("content-type: text/html"), "{page}");
    for (path, kind) in [
        ("/demo/style.css", "text/css"),
        ("/demo/demo.js", "text/javascript"),
        ("/demo/ishana.js", "text/javascript"),
    ] {
        let response = fetch(&server, path).await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains(&format!("content-type: {kind}")));
        assert!(response.contains("content-security-policy: default-src 'none'"));
        assert!(page.contains(path) || path.ends_with("/ishana.js"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_answers_waiting_requests_first() {
    const REQUESTS: u64 = 20;

    let server = TestServer::start().await;
    let mut busy = server.client().await;
    // Deleting a large object is slow for the engine but quick to ask for, so
    // the other deletes are still waiting when the first is answered.
    let large: Map<String, Value> = (0..5_000).map(|n| (format!("k{n}"), json!(n))).collect();
    for n in 0..REQUESTS {
        busy.set(&format!("/{n}"), json!(large)).await;
    }
    let mut idle = server.client().await;
    let mut not_signed_in = server.connect().await;
    for n in 0..REQUESTS {
        busy.send(json!({ "op": "delete", "path": format!("/{n}") }))
            .await;
    }
    // The connection answers a ping itself, without waiting for the engine. So
    // this answer shows that the server has read every request before it.
    let ping = busy.send(json!({ "op": "ping" })).await;
    let mut answered = 0;
    while busy.receive().await["id"] != json!(ping) {
        answered += 1;
    }
    server.stop.send(()).unwrap();

    let code = loop {
        match timeout(SOON, busy.socket.next()).await.unwrap() {
            Some(Ok(Message::Text(text))) => {
                let reply: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(reply["ok"], json!(true));
                answered += 1;
            }
            Some(Ok(Message::Close(frame))) => break frame.map(|frame| u16::from(frame.code)),
            other => panic!("expected an answer or a close code, got {other:?}"),
        }
    };
    assert_eq!(answered, REQUESTS);
    assert_eq!(code, Some(close::SHUTTING_DOWN));
    assert_eq!(idle.closed().await, Some(close::SHUTTING_DOWN));
    assert_eq!(not_signed_in.closed().await, Some(close::SHUTTING_DOWN));
    let result = timeout(SOON, server.running).await.unwrap().unwrap();
    assert!(result.is_ok());
    assert!(TcpStream::connect(&server.address).await.is_err());
}

#[tokio::test]
async fn a_stuck_client_does_not_stop_the_shutdown() {
    let timings = Timings {
        shutdown: Duration::from_millis(500),
        ..Timings::default()
    };
    let server = TestServer::start_with(Limits::default(), timings).await;
    let mut stuck = server.client().await;
    let large = json!("x".repeat(1_000_000));
    stuck.set("/large", large).await;
    // Asks for far more than fits in the network buffers, and reads nothing.
    for _ in 0..50 {
        stuck.send(json!({ "op": "get", "path": "/large" })).await;
    }
    sleep(Duration::from_millis(200)).await;
    server.stop.send(()).unwrap();
    let result = timeout(SOON, server.running).await.unwrap().unwrap();
    assert!(result.is_ok());
}
