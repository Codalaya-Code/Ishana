//! Measures how many writes and reads a second the server can take.
//!
//! Many clients write as fast as they can for a few seconds, each to its own
//! 1,000 places, with up to 100 requests waiting for an answer. Others can read
//! at the same time:
//!
//! ```text
//! cargo run --release -p ishana-server
//! cargo run --release -p ishana-server --example flood
//! ```
//!
//! After the address can follow the clients that write (50), the seconds (5) and
//! the clients that read (0). Everything it writes is under `/flood`, which it
//! deletes at the end. It needs open mode.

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
    let writers = arguments.next().map_or(Ok(50), |text| text.parse())?;
    let seconds = arguments.next().map_or(Ok(5), |text| text.parse())?;
    let readers: usize = arguments.next().map_or(Ok(0), |text| text.parse())?;
    let clients = writers + readers;

    let start = Arc::new(Barrier::new(clients));
    let tasks: Vec<_> = (0..clients)
        .map(|client| {
            let (address, start) = (Arc::clone(&address), Arc::clone(&start));
            tokio::spawn(async move {
                let mut socket = connect(&address).await?;
                fill(&mut socket, client).await?;
                start.wait().await;
                let time = Duration::from_secs(seconds);
                flood(&mut socket, client, client >= writers, time).await
            })
        })
        .collect();
    // For writing, and for reading.
    let mut results = [(0, Vec::new()), (0, Vec::new())];
    for (client, task) in tasks.into_iter().enumerate() {
        let (count, times) = task.await??;
        let result = &mut results[usize::from(client >= writers)];
        result.0 += count;
        result.1.extend(times);
    }
    println!("{writers} clients write and {readers} read for {seconds} seconds");
    for (name, (count, mut waits)) in ["writes", "reads"].into_iter().zip(results) {
        waits.sort_unstable();
        let Some(slowest) = waits.last() else {
            continue;
        };
        println!("{name} a second   {}", count / seconds);
        println!("  half answered in  {:?}", waits[waits.len() / 2]);
        println!("  99% answered in   {:?}", waits[waits.len() * 99 / 100]);
        println!("  slowest answer    {slowest:?}");
    }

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

/// Gives every place of a client a value.
async fn fill(socket: &mut Socket, client: usize) -> Result<(), Failure> {
    let values: Vec<_> = (0..PLACES).map(|n| format!(r#""{n}":{n}"#)).collect();
    let request = format!(
        r#"{{"id":1,"op":"set","path":"/flood/{client}","value":{{{}}}}}"#,
        values.join(",")
    );
    socket.send(Message::text(request)).await?;
    answer(socket).await
}

/// Returns how many requests were answered, and how long each group of them took.
async fn flood(
    socket: &mut Socket,
    client: usize,
    reads: bool,
    time: Duration,
) -> Result<(u64, Vec<Duration>), Failure> {
    let (mut count, mut times) = (0, Vec::new());
    let start = Instant::now();
    while start.elapsed() < time {
        let sent = Instant::now();
        for _ in 0..WAITING {
            count += 1;
            let place = count % PLACES;
            let path = format!("/flood/{client}/{place}");
            let request = if reads {
                format!(r#"{{"id":{count},"op":"get","path":"{path}"}}"#)
            } else {
                format!(r#"{{"id":{count},"op":"set","path":"{path}","value":{count}}}"#)
            };
            socket.feed(Message::text(request)).await?;
        }
        socket.flush().await?;
        for _ in 0..WAITING {
            answer(socket).await?;
        }
        times.push(sent.elapsed());
    }
    Ok((count, times))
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
