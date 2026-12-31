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
//! Other numbers can follow the address: the clients, the writes a second, the
//! size of a group, and how many writes each client makes. The clients have to be
//! a multiple of the group.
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

#[derive(Clone, Copy)]
struct Load {
    clients: usize,
    /// By all clients together.
    writes_per_second: usize,
    /// How many clients watch the same path.
    group: usize,
    /// How many writes each client makes.
    writes: usize,
}

type Failure = Box<dyn std::error::Error + Send + Sync>;

struct Client(WebSocketStream<MaybeTlsStream<TcpStream>>);

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let mut arguments = std::env::args().skip(1);
    let address = arguments.next();
    let address: Arc<str> = address
        .as_deref()
        .unwrap_or("ws://127.0.0.1:5656/ws")
        .into();
    let mut number = |default| arguments.next().map_or(Ok(default), |text| text.parse());
    let load = Load {
        clients: number(1_000)?,
        writes_per_second: number(500)?,
        group: number(10)?,
        writes: number(10)?,
    };
    let mut cleaner = Client::connect(&address).await?;

    // Writes start when every client is ready, and are spread out evenly.
    let ready = Arc::new(Barrier::new(load.clients));
    let clock = Instant::now();
    let clients: Vec<_> = (0..load.clients)
        .map(|number| {
            let (address, ready) = (Arc::clone(&address), Arc::clone(&ready));
            tokio::spawn(async move {
                let client = Client::connect(&address).await;
                ready.wait().await;
                client?.measure(number, load, clock).await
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
    let Load {
        clients,
        writes_per_second,
        group,
        writes,
    } = load;
    println!("{clients} clients, {writes_per_second} writes a second, {group} watchers each");
    println!("events: {} of {}", times.len(), clients * writes * group);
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
    async fn measure(
        mut self,
        number: usize,
        load: Load,
        clock: Instant,
    ) -> Result<Vec<Duration>, Failure> {
        let group = format!("/load/{}", number / load.group);
        self.ask(json!({ "op": "subscribe", "path": group }))
            .await?;

        let between = Duration::from_secs(1) / u32::try_from(load.writes_per_second)?;
        let first = Duration::from_secs(1) + between * u32::try_from(number)?;
        let mut turns = interval_at(
            tokio::time::Instant::now() + first,
            between * u32::try_from(load.clients)?,
        );
        // With few writes, a group can be quiet for a whole round.
        let patience = Duration::from_secs(10) + between * u32::try_from(load.clients)?;
        let mut writes = 0;
        let mut times = Vec::new();
        while times.len() < load.writes * load.group {
            tokio::select! {
                _ = turns.tick(), if writes < load.writes => {
                    writes += 1;
                    // All clients are in this program, so they share a clock.
                    let now = u64::try_from(clock.elapsed().as_micros())?;
                    let path = format!("{group}/{number}");
                    self.send(json!({ "op": "set", "path": path, "value": now })).await?;
                }
                message = timeout(patience, self.receive()) => {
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
