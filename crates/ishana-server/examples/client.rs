//! A small client for trying the server by hand.
//!
//! It signs in, then sends each line you type and prints what comes back:
//!
//! ```text
//! cargo run --example client
//! {"id":2,"op":"set","path":"/hello","value":"world"}
//! ```
//!
//! If the server uses access keys, put one in `ISHANA_KEY`.

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader, stdin};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = std::env::args().nth(1);
    let address = address.as_deref().unwrap_or("ws://127.0.0.1:5656/ws");
    let (mut socket, _) = connect_async(address).await?;
    let mut auth = json!({ "id": 1, "op": "auth", "version": 1 });
    if let Ok(key) = std::env::var("ISHANA_KEY") {
        auth["key"] = json!(key);
    }
    socket.send(Message::text(auth.to_string())).await?;

    let mut lines = BufReader::new(stdin()).lines();
    let mut typing = true;
    // Every line gets one answer, and `auth` is still waiting for its own.
    let mut waiting = 1;
    loop {
        tokio::select! {
            line = lines.next_line(), if typing => match line? {
                Some(line) if line.trim().is_empty() => {}
                Some(line) => {
                    socket.send(Message::text(line)).await?;
                    waiting += 1;
                }
                None => typing = false,
            },
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    println!("{text}");
                    // Events are not answers. Only answers have "ok".
                    let message: Value = serde_json::from_str(&text)?;
                    if message.get("ok").is_some() {
                        waiting -= 1;
                    }
                }
                Some(Ok(Message::Close(Some(frame)))) => {
                    println!("closed: {} {}", u16::from(frame.code), frame.reason);
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.into()),
                None => return Ok(()),
            },
        }
        if !typing && waiting == 0 {
            socket.close(None).await?;
            waiting = -1;
        }
    }
}
