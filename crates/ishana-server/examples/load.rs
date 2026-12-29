//! Measures how long events take with many clients.
//!
//! 1,000 clients in groups of 10 each watch the path of their group. Together
//! they make 500 writes a second, and each write reaches the whole group:
//!
//! ```text
//! cargo run --release -p ishana-server
//! cargo run --release -p ishana-server --example load
//! ```
//!
//! Everything it writes is under `/load`, which it deletes at the end. If the
//! server uses access keys, put one that can read and write there in `ISHANA_KEY`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Barrier;
use tokio::time::{interval_at, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const CLIENTS: usize = 1_000;
const GROUP: usize = 10;
const WRITES_PER_SECOND: usize = 500;
/// How many writes each client makes.
const WRITES: usize = 10;

type Failure = Box<dyn std::error::Error + Send + Sync>;

struct Client(WebSocketStream<MaybeTlsStream<TcpStream>>);

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let address = std::env::args().nth(1);
    let address: Arc<str> = address
        .as_deref()
        .unwrap_or("ws://127.0.0.1:5656/ws")
        .into();
    let mut cleaner = Client::connect(&address).await?;

    // Writes start when every client is ready, and are spread out evenly.
    let ready = Arc::new(Barrier::new(CLIENTS));
    let clock = Instant::now();
    let clients: Vec<_> = (0..CLIENTS)
        .map(|number| {
            let (address, ready) = (Arc::clone(&address), Arc::clone(&ready));
            tokio::spawn(async move {
                let client = Client::connect(&address).await;
                ready.wait().await;
                client?.measure(number, clock).await
            })
        })
        .collect();
    let mut times = Vec::new();
    for client in clients {
        times.extend(client.await??);
    }
    cleaner
        .ask(json!({ "op": "delete", "path": "/load" }))
        .await?;

    times.sort_unstable();
    let part = |percent: usize| times[(times.len() - 1) * percent / 100];
    println!("{CLIENTS} clients, {WRITES_PER_SECOND} writes a second, {GROUP} watchers each");
    println!("events: {} of {}", times.len(), CLIENTS * WRITES * GROUP);
    println!("half within    {:?}", part(50));
    println!("99% within     {:?}", part(99));
    println!("slowest        {:?}", part(100));
    Ok(())
}

impl Client {
    async fn connect(address: &str) -> Result<Self, Failure> {
        let mut client = Self(connect_async(address).await?.0);
        let mut auth = json!({ "op": "auth", "version": 1 });
        if let Ok(key) = std::env::var("ISHANA_KEY") {
            auth["key"] = json!(key);
        }
        client.ask(auth).await?;
        Ok(client)
    }

    async fn send(&mut self, mut request: Value) -> Result<(), Failure> {
        request["id"] = json!(1);
        self.0.send(Message::text(request.to_string())).await?;
        Ok(())
    }

    async fn receive(&mut self) -> Result<Value, Failure> {
        loop {
            match self.0.next().await.ok_or("the connection was closed")?? {
                Message::Text(text) => {
                    let message: Value = serde_json::from_str(&text)?;
                    if message["ok"] == json!(false) {
                        return Err(message.to_string().into());
                    }
                    return Ok(message);
                }
                Message::Close(frame) => return Err(format!("closed: {frame:?}").into()),
                _ => {}
            }
        }
    }

    async fn ask(&mut self, request: Value) -> Result<Value, Failure> {
        self.send(request).await?;
        self.receive().await
    }

    /// Returns the time from each write in the group to its event here.
    async fn measure(mut self, number: usize, clock: Instant) -> Result<Vec<Duration>, Failure> {
        let group = format!("/load/{}", number / GROUP);
        self.ask(json!({ "op": "subscribe", "path": group }))
            .await?;

        let between = Duration::from_secs(1) / u32::try_from(WRITES_PER_SECOND)?;
        let first = Duration::from_secs(1) + between * u32::try_from(number)?;
        let mut turns = interval_at(
            tokio::time::Instant::now() + first,
            between * u32::try_from(CLIENTS)?,
        );
        let mut writes = 0;
        let mut times = Vec::new();
        while times.len() < WRITES * GROUP {
            tokio::select! {
                _ = turns.tick(), if writes < WRITES => {
                    writes += 1;
                    // All clients are in this program, so they share a clock.
                    let now = u64::try_from(clock.elapsed().as_micros())?;
                    let path = format!("{group}/{number}");
                    self.send(json!({ "op": "set", "path": path, "value": now })).await?;
                }
                message = timeout(Duration::from_secs(10), self.receive()) => {
                    let message = message.map_err(|_| "an event is missing")??;
                    if message["event"] == json!("put") {
                        let sent = message["value"].as_u64().ok_or("expected a time")?;
                        times.push(clock.elapsed().saturating_sub(Duration::from_micros(sent)));
                    }
                }
            }
        }
        Ok(times)
    }
}
