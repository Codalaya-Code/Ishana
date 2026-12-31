//! Measures how many writes a second the server can take.
//!
//! Many clients write as fast as they can for a few seconds, each to its own
//! 1,000 places, with up to 100 requests waiting for an answer:
//!
//! ```text
//! cargo run --release -p ishana-server
//! cargo run --release -p ishana-server --example flood
//! ```
//!
//! The number of clients and of seconds can follow the address. Everything it
//! writes is under `/flood`, which it deletes at the end. It needs open mode.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::Barrier;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

/// The server reads no more from a client with this many unanswered requests.
const WAITING: usize = 100;
const PLACES: u64 = 1_000;

type Failure = Box<dyn std::error::Error + Send + Sync>;
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let mut arguments = std::env::args().skip(1);
    let address = arguments.next();
    let address: Arc<str> = address
        .as_deref()
        .unwrap_or("ws://127.0.0.1:5656/ws")
        .into();
    let clients = arguments.next().map_or(Ok(50), |text| text.parse())?;
    let seconds = arguments.next().map_or(Ok(5), |text| text.parse())?;

    let start = Arc::new(Barrier::new(clients));
    let tasks: Vec<_> = (0..clients)
        .map(|client| {
            let (address, start) = (Arc::clone(&address), Arc::clone(&start));
            tokio::spawn(async move {
                let mut socket = connect(&address).await?;
                start.wait().await;
                flood(&mut socket, client, Duration::from_secs(seconds)).await
            })
        })
        .collect();
    let mut writes = 0;
    let mut waits = Vec::new();
    for task in tasks {
        let (count, times) = task.await??;
        writes += count;
        waits.extend(times);
    }
    waits.sort_unstable();
    println!("{clients} clients for {seconds} seconds");
    println!("writes a second   {}", writes / seconds);
    println!("half answered in  {:?}", waits[waits.len() / 2]);
    println!("99% answered in   {:?}", waits[waits.len() * 99 / 100]);
    println!("slowest answer    {:?}", waits[waits.len() - 1]);

    let mut socket = connect(&address).await?;
    let delete = r#"{"id":1,"op":"delete","path":"/flood"}"#;
    socket.send(Message::text(delete)).await?;
    answer(&mut socket).await
}

async fn connect(address: &str) -> Result<Socket, Failure> {
    let (mut socket, _) = connect_async(address).await?;
    let auth = r#"{"id":1,"op":"auth","version":1}"#;
    socket.send(Message::text(auth)).await?;
    answer(&mut socket).await?;
    Ok(socket)
}

/// Returns how many writes were answered, and how long each group of them took.
async fn flood(
    socket: &mut Socket,
    client: usize,
    time: Duration,
) -> Result<(u64, Vec<Duration>), Failure> {
    let (mut writes, mut times) = (0, Vec::new());
    let start = Instant::now();
    while start.elapsed() < time {
        let sent = Instant::now();
        for _ in 0..WAITING {
            writes += 1;
            let place = writes % PLACES;
            let request = format!(
                r#"{{"id":{writes},"op":"set","path":"/flood/{client}/{place}","value":{writes}}}"#
            );
            socket.feed(Message::text(request)).await?;
        }
        socket.flush().await?;
        for _ in 0..WAITING {
            answer(socket).await?;
        }
        times.push(sent.elapsed());
    }
    Ok((writes, times))
}

async fn answer(socket: &mut Socket) -> Result<(), Failure> {
    loop {
        match socket.next().await.ok_or("the server is gone")?? {
            Message::Text(text) if text.contains(r#""ok":true"#) => return Ok(()),
            Message::Text(text) => return Err(text.as_str().into()),
            _ => {}
        }
    }
}
