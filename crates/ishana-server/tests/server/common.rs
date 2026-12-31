//! A server for one test, and clients that follow docs/protocol.md.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use ishana_server::{Config, KeyControl, Limits, Server, ServerError, Timings, new_key};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

/// Long enough for anything that should happen, even on a busy machine.
pub const SOON: Duration = Duration::from_secs(10);

pub struct TestServer {
    pub address: String,
    pub keys: KeyControl,
    pub stop: oneshot::Sender<()>,
    pub running: JoinHandle<Result<(), ServerError>>,
}

impl TestServer {
    pub async fn start() -> Self {
        Self::start_with(Limits::default(), Timings::default()).await
    }

    pub async fn start_with(limits: Limits, timings: Timings) -> Self {
        let config = Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            limits,
            data: None,
            ..Config::default()
        };
        Self::start_config(&config, timings).await
    }

    /// Accepts only these keys.
    pub async fn start_with_keys(keys: &[&TestKey]) -> Self {
        Self::start_config(&with_keys(keys), Timings::default()).await
    }

    pub async fn start_config(config: &Config, timings: Timings) -> Self {
        let server = Server::bind(config).await.unwrap().with_timings(timings);
        let address = server.address().to_string();
        let keys = server.key_control();
        let (stop, stopped) = oneshot::channel();
        let running = tokio::spawn(server.run(async {
            let _ = stopped.await;
        }));
        Self {
            address,
            keys,
            stop,
            running,
        }
    }

    /// Replaces the keys while the server runs.
    pub async fn replace_keys(&mut self, keys: &[&TestKey]) {
        self.keys.replace(with_keys(keys).keys).await.unwrap();
    }

    /// Connects without sending `auth`.
    pub async fn connect(&self) -> Client {
        let (socket, _) = connect_async(format!("ws://{}/ws", self.address))
            .await
            .unwrap();
        Client { socket, next_id: 1 }
    }

    pub async fn client(&self) -> Client {
        self.sign_in(json!({ "op": "auth", "version": 1 })).await
    }

    pub async fn client_with(&self, key: &TestKey) -> Client {
        self.sign_in(json!({ "op": "auth", "version": 1, "key": key.secret }))
            .await
    }

    async fn sign_in(&self, auth: Value) -> Client {
        let mut client = self.connect().await;
        let reply = client.ask(auth).await;
        assert_eq!(reply["ok"], json!(true));
        assert_eq!(reply["version"], json!(1));
        client
    }
}

/// An access key, made in the same way as an owner makes one.
pub struct TestKey {
    pub secret: String,
    /// Its lines in the config file.
    pub entry: String,
}

impl TestKey {
    pub fn new(name: &str, read: &[&str], write: &[&str]) -> Self {
        let text = new_key(name).unwrap();
        let secret = text.lines().find(|line| line.starts_with("ishana_"));
        let entry = &text[text.find("[[keys]]").unwrap()..];
        Self {
            secret: secret.unwrap().into(),
            entry: entry
                .replace("read = []", &format!("read = {read:?}"))
                .replace("write = []", &format!("write = {write:?}")),
        }
    }
}

pub fn with_keys(keys: &[&TestKey]) -> Config {
    let entries: String = keys.iter().map(|key| key.entry.as_str()).collect();
    let start = "listen = \"127.0.0.1:0\"\n[data]\nsave = false\n";
    Config::parse(&format!("{start}{entries}")).unwrap()
}

pub struct Client {
    pub socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub next_id: u64,
}

impl Client {
    pub async fn send_text(&mut self, text: impl Into<String>) {
        let message = Message::text(text.into());
        self.socket.send(message).await.unwrap();
    }

    /// Adds an `id` to a request and sends it.
    pub async fn send(&mut self, mut request: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        request["id"] = json!(id);
        self.send_text(request.to_string()).await;
        id
    }

    pub async fn receive(&mut self) -> Value {
        loop {
            match timeout(SOON, self.socket.next()).await.unwrap() {
                Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
                Some(Ok(Message::Ping(_))) => {}
                other => panic!("expected a reply, got {other:?}"),
            }
        }
    }

    pub async fn ask(&mut self, request: Value) -> Value {
        let id = self.send(request).await;
        let reply = self.receive().await;
        assert_eq!(reply["id"], json!(id));
        reply
    }

    pub async fn get(&mut self, path: &str) -> Value {
        let reply = self.ask(json!({ "op": "get", "path": path })).await;
        assert_eq!(reply["ok"], json!(true), "{reply}");
        reply["value"].clone()
    }

    pub async fn set(&mut self, path: &str, value: Value) -> u64 {
        let request = json!({ "op": "set", "path": path, "value": value });
        let reply = self.ask(request).await;
        assert_eq!(reply["ok"], json!(true), "{reply}");
        reply["rev"].as_u64().unwrap()
    }

    /// Subscribes and returns `sub` and the first value.
    pub async fn subscribe(&mut self, path: &str) -> (u64, Value) {
        let reply = self.ask(json!({ "op": "subscribe", "path": path })).await;
        assert_eq!(reply["ok"], json!(true), "{reply}");
        (reply["sub"].as_u64().unwrap(), reply["value"].clone())
    }

    /// Checks that nothing is on its way to this client.
    pub async fn expect_silence(&mut self) {
        // The answer to a ping comes after everything sent before it.
        sleep(Duration::from_millis(50)).await;
        let reply = self.ask(json!({ "op": "ping" })).await;
        assert!(reply["time"].is_u64(), "expected nothing, got {reply}");
    }

    /// Waits for the connection to end. Returns the close code, if any.
    pub async fn closed(&mut self) -> Option<u16> {
        loop {
            match timeout(SOON, self.socket.next()).await.unwrap() {
                Some(Ok(Message::Close(frame))) => return frame.map(|frame| frame.code.into()),
                Some(Ok(Message::Ping(_))) => {}
                Some(Ok(other)) => panic!("expected the connection to end, got {other:?}"),
                Some(Err(_)) | None => return None,
            }
        }
    }
}

pub fn error_code(reply: &Value) -> &str {
    assert_eq!(reply["ok"], json!(false), "{reply}");
    reply["error"]["code"].as_str().unwrap()
}

/// Brings a copy up to date, following only the rules in docs/protocol.md.
pub fn follow(copy: &mut Value, event: &Value) {
    let path = event["path"].as_str().unwrap();
    match event["event"].as_str().unwrap() {
        "put" => put(copy, path, &event["value"]),
        "merge" => {
            for (key, value) in event["values"].as_object().unwrap() {
                put(
                    copy,
                    &format!("{}/{key}", path.trim_end_matches('/')),
                    value,
                );
            }
        }
        other => panic!("unknown event {other}"),
    }
}

fn put(copy: &mut Value, path: &str, value: &Value) {
    let mut place = copy;
    let mut keys = path.split('/').filter(|key| !key.is_empty()).peekable();
    while let Some(key) = keys.next() {
        if place.is_null() {
            *place = json!({});
        }
        let parent = place.as_object_mut().expect("a plain value is in the way");
        if value.is_null() && keys.peek().is_none() {
            parent.remove(key);
            return;
        }
        place = parent.entry(key).or_insert(Value::Null);
    }
    *place = value.clone();
}
