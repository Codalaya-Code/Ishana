//! Subscriptions, events, server time and `onDisconnect`.

use std::time::Duration;

use futures_util::{SinkExt, future};
use ishana_protocol::close;
use ishana_server::{Limits, Timings};
use serde_json::{Value, json};
use tokio::time::sleep;
use tokio_tungstenite::MaybeTlsStream;
use tokio_tungstenite::tungstenite::Message;

use crate::common::{Client, TestServer, error_code, follow};

fn server_time() -> Value {
    json!({ ".sv": "timestamp" })
}

#[tokio::test]
async fn a_subscriber_gets_the_value_and_then_each_change() {
    let server = TestServer::start().await;
    let mut writer = server.client().await;
    let mut watcher = server.client().await;
    writer.set("/users/user_1", json!({ "name": "John" })).await;

    let request = json!({ "op": "subscribe", "path": "/users/user_1" });
    let id = watcher.send(request).await;
    let expected = json!({ "id": id, "ok": true, "sub": 1, "rev": 1, "value": { "name": "John" } });
    assert_eq!(watcher.receive().await, expected);

    writer.set("/users/user_1/age", json!(26)).await;
    writer.set("/products/p1", json!(1)).await;
    writer.set("/users/user_1/age", json!(26)).await;
    writer.set("/users/user_1/age", json!(27)).await;
    for (value, rev) in [(26, 2), (27, 4)] {
        let expected =
            json!({ "sub": 1, "event": "put", "path": "/age", "value": value, "rev": rev });
        assert_eq!(watcher.receive().await, expected);
    }
    watcher.expect_silence().await;
}

/// The table under "Events" in docs/protocol.md.
#[tokio::test]
async fn each_kind_of_write_sends_the_documented_event() {
    let server = TestServer::start().await;
    let mut writer = server.client().await;
    let mut watcher = server.client().await;
    assert_eq!(watcher.subscribe("/users/user_1").await.1, json!(null));

    let path = "/users/user_1";
    let writes = [
        (
            json!({ "op": "set", "path": "/users", "value": { "user_1": { "age": 1 }, "user_2": 1 } }),
            Some(json!({ "event": "put", "path": "/", "value": { "age": 1 } })),
        ),
        (
            json!({ "op": "set", "path": "/users", "value": { "user_1": { "age": 1 }, "user_2": 2 } }),
            None,
        ),
        (
            json!({ "op": "set", "path": "/users/user_1/age", "value": 2 }),
            Some(json!({ "event": "put", "path": "/age", "value": 2 })),
        ),
        (
            json!({ "op": "update", "path": path, "values": { "age": 2, "city": "Pune", "x": null } }),
            Some(json!({ "event": "merge", "path": "/", "values": { "city": "Pune" } })),
        ),
        (
            json!({ "op": "set", "path": "/products/p1", "value": 1 }),
            None,
        ),
        (
            json!({ "op": "delete", "path": path }),
            Some(json!({ "event": "put", "path": "/", "value": null })),
        ),
        (
            json!({ "op": "set", "path": "/users/user_1/only", "value": 1 }),
            Some(json!({ "event": "put", "path": "/only", "value": 1 })),
        ),
        (
            json!({ "op": "delete", "path": "/users/user_1/only" }),
            Some(json!({ "event": "put", "path": "/", "value": null })),
        ),
    ];
    for (request, event) in writes {
        let reply = writer.ask(request.clone()).await;
        assert_eq!(reply["ok"], json!(true), "{reply}");
        if let Some(mut event) = event {
            event["sub"] = json!(1);
            event["rev"] = reply["rev"].clone();
            assert_eq!(watcher.receive().await, event, "{request}");
        }
    }
    watcher.expect_silence().await;
}

#[tokio::test]
async fn a_writer_gets_its_answer_before_its_own_event() {
    let server = TestServer::start().await;
    let mut client = server.client().await;
    client.subscribe("/").await;
    for n in 1..50 {
        // `set` fails if the event comes first.
        assert_eq!(client.set("/n", json!(n)).await, n);
        assert_eq!(client.receive().await["value"], json!(n));
    }
}

#[tokio::test]
async fn unsubscribing_stops_the_events() {
    let server = TestServer::start().await;
    let mut writer = server.client().await;
    let mut watcher = server.client().await;
    let (first, _) = watcher.subscribe("/a").await;
    let (second, _) = watcher.subscribe("/a").await;
    assert_ne!(first, second);

    writer.set("/a", json!(1)).await;
    let mut subs = [
        watcher.receive().await["sub"].clone(),
        watcher.receive().await["sub"].clone(),
    ];
    subs.sort_by_key(Value::as_u64);
    assert_eq!(subs, [json!(first), json!(second)]);

    let request = json!({ "op": "unsubscribe", "sub": first });
    assert_eq!(watcher.ask(request.clone()).await["ok"], json!(true));
    let again = watcher.ask(request).await;
    assert_eq!(error_code(&again), "unknown_subscription");
    writer.set("/a", json!(2)).await;
    assert_eq!(watcher.receive().await["sub"], json!(second));
    watcher.expect_silence().await;

    // A number is never used again.
    let (third, value) = watcher.subscribe("/a").await;
    assert!(third > second);
    assert_eq!(value, json!(2));

    // Nobody can end the subscription of someone else.
    let other = writer
        .ask(json!({ "op": "unsubscribe", "sub": third }))
        .await;
    assert_eq!(error_code(&other), "unknown_subscription");
}

#[tokio::test]
async fn a_first_value_that_is_too_large_means_no_subscription() {
    let limits = Limits {
        read_bytes: 100_000,
        ..Limits::default()
    };
    let server = TestServer::start_with(limits, Timings::default()).await;
    let mut writer = server.client().await;
    let mut watcher = server.client().await;
    let text = json!("x".repeat(60_000));
    writer.set("/big/a", text.clone()).await;
    writer.set("/big/b", text).await;

    // More writes are on their way while the server finds out.
    watcher
        .send(json!({ "op": "subscribe", "path": "/big" }))
        .await;
    for n in 0..100 {
        writer.set("/big/n", json!(n)).await;
    }
    assert_eq!(error_code(&watcher.receive().await), "too_large");
    writer.set("/big/n", json!("last")).await;
    watcher.expect_silence().await;

    let (_, value) = watcher.subscribe("/big/n").await;
    assert_eq!(value, json!("last"));
    writer.set("/big/n", json!(1)).await;
    assert_eq!(watcher.receive().await["value"], json!(1));
}

#[tokio::test]
async fn subscriptions_and_disconnect_writes_are_limited() {
    let limits = Limits {
        subscriptions: 3,
        on_disconnect: 2,
        ..Limits::default()
    };
    let server = TestServer::start_with(limits, Timings::default()).await;
    let mut client = server.client().await;
    let (first, _) = client.subscribe("/1").await;
    client.subscribe("/2").await;
    client.subscribe("/3").await;
    let subscribe = json!({ "op": "subscribe", "path": "/4" });
    let reply = client.ask(subscribe.clone()).await;
    assert_eq!(error_code(&reply), "limit_reached");
    client
        .ask(json!({ "op": "unsubscribe", "sub": first }))
        .await;
    assert_eq!(client.ask(subscribe).await["ok"], json!(true));

    let on_disconnect =
        |path: &str| json!({ "op": "onDisconnect", "action": "delete", "path": path });
    assert_eq!(client.ask(on_disconnect("/a")).await["ok"], json!(true));
    assert_eq!(client.ask(on_disconnect("/b")).await["ok"], json!(true));
    let reply = client.ask(on_disconnect("/c")).await;
    assert_eq!(error_code(&reply), "limit_reached");
    // Replacing one is not adding one.
    assert_eq!(client.ask(on_disconnect("/a")).await["ok"], json!(true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_does_not_read_is_disconnected() {
    const WRITES: usize = 3_000;

    let limits = Limits {
        waiting_messages: 1_000,
        ..Limits::default()
    };
    let server = TestServer::start_with(limits, Timings::default()).await;
    let mut writer = server.client().await;
    let mut good = server.client().await;
    let mut stuck = server.client().await;
    good.subscribe("/n").await;
    stuck.subscribe("/").await;
    let last_words =
        json!({ "op": "onDisconnect", "action": "set", "path": "/stuck", "value": "gone" });
    stuck.ask(last_words).await;

    // These events are too large for the network buffers to hold them all.
    let text = "x".repeat(20_000);
    for n in 0..WRITES {
        writer.set("/text", json!(format!("{n}{text}"))).await;
        writer.set("/n", json!(n)).await;
        assert_eq!(good.receive().await["value"], json!(n));
    }

    // It is told why, or sees the connection break.
    let mut events = 0;
    let code = loop {
        use futures_util::StreamExt;
        match stuck.socket.next().await {
            Some(Ok(Message::Text(_))) => events += 1,
            Some(Ok(Message::Close(frame))) => break frame.map(|frame| u16::from(frame.code)),
            Some(Ok(_)) => {}
            Some(Err(_)) | None => break None,
        }
    };
    assert!(matches!(code, None | Some(close::TOO_SLOW)), "{code:?}");
    assert!(events < WRITES);
    // Its `onDisconnect` writes still run.
    while writer.get("/stuck").await != json!("gone") {
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn server_time_is_the_same_everywhere_in_one_write() {
    let server = TestServer::start().await;
    let mut client = server.client().await;
    let before = client.ask(json!({ "op": "ping" })).await["time"].as_u64();
    client
        .set(
            "/m",
            json!({ "sentAt": server_time(), "a": { "b": server_time() } }),
        )
        .await;
    let after = client.ask(json!({ "op": "ping" })).await["time"].as_u64();
    let value = client.get("/m").await;
    let time = value["sentAt"].as_u64();
    assert!(
        before <= time && time <= after,
        "{before:?} {time:?} {after:?}"
    );
    assert_eq!(value["a"]["b"], value["sentAt"]);
}

/// Registers a write that marks someone as gone.
async fn say_goodbye(client: &mut Client, name: &str) {
    let request = json!({
        "op": "onDisconnect", "action": "update", "path": format!("/status/{name}"),
        "values": { "online": false, "lastSeen": server_time() },
    });
    assert_eq!(client.ask(request).await["ok"], json!(true));
    client
        .set(&format!("/status/{name}/online"), json!(true))
        .await;
}

#[tokio::test]
async fn others_see_when_a_client_is_gone() {
    let timings = Timings {
        ping: Duration::from_millis(100),
        silence: Duration::from_millis(500),
        ..Timings::default()
    };
    let server = TestServer::start_with(Limits::default(), timings).await;
    let mut watcher = server.client().await;

    for name in ["closes", "vanishes", "falls_silent"] {
        let mut client = server.client().await;
        say_goodbye(&mut client, name).await;
        let started = watcher.ask(json!({ "op": "ping" })).await["time"].clone();
        let (sub, value) = watcher.subscribe(&format!("/status/{name}")).await;
        assert_eq!(value, json!({ "online": true }));

        // Kept until the end, because dropping it would close the connection.
        let mut silent = None;
        match name {
            "closes" => client.socket.close(None).await.unwrap(),
            "vanishes" => match client.socket.into_inner() {
                MaybeTlsStream::Plain(stream) => {
                    // Ends without any goodbye.
                    stream.set_zero_linger().unwrap();
                    drop(stream);
                }
                _ => panic!("expected a plain connection"),
            },
            _ => silent = Some(client),
        }
        let event = watcher.receive().await;
        assert_eq!(event["event"], json!("merge"), "{name}: {event}");
        assert_eq!(event["values"]["online"], json!(false));
        assert!(event["values"]["lastSeen"].as_u64() >= started.as_u64());
        watcher
            .ask(json!({ "op": "unsubscribe", "sub": sub }))
            .await;
        drop(silent);
    }
}

#[tokio::test]
async fn disconnect_writes_can_be_replaced_cancelled_and_skipped() {
    let server = TestServer::start().await;
    let mut watcher = server.client().await;
    watcher.set("/list", json!([1])).await;
    watcher.set("/kept", json!(1)).await;
    watcher.set("/removed", json!(1)).await;
    watcher.subscribe("/").await;

    let mut client = server.client().await;
    for request in [
        json!({ "action": "set", "path": "/first", "value": "old" }),
        json!({ "action": "delete", "path": "/removed" }),
        json!({ "action": "delete", "path": "/kept" }),
        json!({ "action": "set", "path": "/list/0", "value": 1 }),
        json!({ "action": "set", "path": "/first", "value": "new" }),
        json!({ "action": "cancel", "path": "/kept" }),
        json!({ "action": "cancel", "path": "/never/registered" }),
        // This only cancels a write at exactly this path.
        json!({ "action": "cancel", "path": "/" }),
    ] {
        let mut request = request;
        request["op"] = json!("onDisconnect");
        assert_eq!(client.ask(request).await["ok"], json!(true));
    }
    watcher.expect_silence().await;
    client.socket.close(None).await.unwrap();

    // Registering again moved "/first" to the end, and "/list/0" cannot run.
    for (path, value) in [("/removed", json!(null)), ("/first", json!("new"))] {
        let event = watcher.receive().await;
        assert_eq!((&event["path"], &event["value"]), (&json!(path), &value));
    }
    watcher.expect_silence().await;
    let expected = json!({ "first": "new", "kept": 1, "list": [1] });
    assert_eq!(watcher.get("/").await, expected);
}

/// Small numbers that look random but are the same in every run.
pub struct Numbers(pub u64);

impl Numbers {
    pub fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % limit
    }

    pub fn path(&mut self) -> String {
        let depth = self.below(4);
        let keys: String = (0..depth).map(|_| format!("/k{}", self.below(3))).collect();
        if keys.is_empty() { "/".into() } else { keys }
    }

    fn value(&mut self) -> Value {
        match self.below(5) {
            0 => json!(null),
            1 => json!({ "k0": self.below(3), "k1": { "k2": self.below(3) } }),
            2 => json!({ "k2": { "k0": { "k1": true } } }),
            _ => json!(self.below(3)),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_copy_matches_while_many_clients_write() {
    const CLIENTS: u64 = 16;
    const ROUNDS: u64 = 300;

    let server = TestServer::start().await;
    let clients = future::join_all((0..CLIENTS).map(|_| server.client())).await;
    let work = clients.into_iter().zip(1..).map(|(mut client, seed)| {
        tokio::spawn(async move {
            let mut numbers = Numbers(seed);
            let mut events = 0;
            // Each client watches one path at a time, and writes as well.
            for _ in 0..5 {
                let path = numbers.path();
                let (sub, mut copy) = client.subscribe(&path).await;
                let mut last_rev = 0;
                for round in 0..ROUNDS {
                    let request = match numbers.below(3) {
                        0 => {
                            json!({ "op": "set", "path": numbers.path(), "value": numbers.value() })
                        }
                        1 => json!({
                            "op": "update", "path": numbers.path(),
                            "values": { "k0": numbers.value(), "k1": numbers.value() },
                        }),
                        _ => json!({ "op": "delete", "path": numbers.path() }),
                    };
                    let check = round % 10 == 9;
                    let request = if check {
                        json!({ "op": "get", "path": path })
                    } else {
                        request
                    };
                    let id = client.send(request).await;
                    loop {
                        let message = client.receive().await;
                        if message["id"] == json!(id) {
                            assert_eq!(message["ok"], json!(true));
                            if check {
                                // Every change up to this answer has arrived.
                                assert_eq!(message["value"], copy, "{path}");
                            }
                            break;
                        }
                        assert_eq!(message["sub"], json!(sub));
                        let rev = message["rev"].as_u64().unwrap();
                        assert!(rev > last_rev, "events are out of order");
                        last_rev = rev;
                        let before = copy.clone();
                        follow(&mut copy, &message);
                        assert_ne!(before, copy, "an event that changes nothing");
                        events += 1;
                    }
                }
                let id = client
                    .send(json!({ "op": "unsubscribe", "sub": sub }))
                    .await;
                while client.receive().await["id"] != json!(id) {}
            }
            events
        })
    });
    let events: Vec<u64> = future::join_all(work)
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert!(events.iter().sum::<u64>() > 5_000, "too few events to tell");
}

#[tokio::test(flavor = "multi_thread")]
async fn many_clients_can_watch_one_path() {
    const WATCHERS: usize = 200;

    let server = TestServer::start().await;
    let mut writer = server.client().await;
    let mut watchers = future::join_all((0..WATCHERS).map(|_| server.client())).await;
    for watcher in &mut watchers {
        watcher.subscribe("/score").await;
    }
    let request = json!({ "id": 5, "op": "set", "path": "/score", "value": { "a": [1, "\"é"] } });
    writer
        .socket
        .send(Message::text(request.to_string()))
        .await
        .unwrap();
    for watcher in &mut watchers {
        let expected = json!({ "sub": 1, "event": "put", "path": "/", "value": { "a": [1, "\"é"] }, "rev": 1 });
        assert_eq!(watcher.receive().await, expected);
    }
}

/// Reads do not wait in line with the writes, so this looks for one that comes
/// too early.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reads_are_never_behind() {
    let server = TestServer::start().await;
    // These keep the engine busy.
    let mut busy = Vec::new();
    for n in 0..4 {
        let mut client = server.client().await;
        busy.push(tokio::spawn(async move {
            // Always a new value, because the same one again sends no events.
            let mut value = 0;
            loop {
                value += 1;
                for place in 0..50 {
                    let path = format!("/busy/{n}/{place}");
                    let request = json!({ "op": "set", "path": path, "value": value });
                    client.send(request).await;
                }
                for _ in 0..50 {
                    client.receive().await;
                }
            }
        }));
    }
    let mut writer = server.client().await;
    let mut other = server.client().await;
    let mut watcher = server.client().await;
    watcher.subscribe("/busy/0").await;
    let get = json!({ "id": 0, "op": "get", "path": "/n" });
    let (mut newest, mut events) = (0, 0);
    for round in 0..200 {
        // Its own writes, without waiting for the answers. All of this leaves at
        // once, so a read arrives right after the write before it.
        for n in 0..50 {
            let write = json!({ "id": 1, "op": "set", "path": "/n", "value": round * 50 + n });
            for request in [&write, &get] {
                let request = Message::text(request.to_string());
                writer.socket.feed(request).await.unwrap();
            }
        }
        writer.socket.flush().await.unwrap();
        for n in 0..50 {
            assert_eq!(writer.receive().await["ok"], json!(true));
            assert_eq!(writer.receive().await["value"], json!(round * 50 + n));
        }

        // What someone else was told about.
        assert_eq!(other.get("/n").await, json!(round * 50 + 49));

        // Many reads among the events in one connection.
        for _ in 0..100 {
            let request = Message::text(get.to_string());
            watcher.socket.feed(request).await.unwrap();
        }
        watcher.socket.flush().await.unwrap();
        let mut replies = 0;
        while replies < 100 {
            let message = watcher.receive().await;
            let rev = message["rev"].as_u64().unwrap();
            assert!(rev >= newest, "{message} came after {newest}");
            newest = rev;
            replies += usize::from(message["id"].is_u64());
            events += usize::from(message["event"].is_string());
        }
    }
    assert!(events > 1000, "only {events} events were among the reads");
    for client in busy {
        assert!(!client.is_finished());
        client.abort();
    }
}
