//! Sending answers and events to one client.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, OnceLock};

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::SinkExt;
use futures_util::stream::SplitSink;
use ishana_core::{Node, Update};
use ishana_protocol::{Change, Error, ErrorCode, Reply, Success, close};
use serde::Serialize;
use tokio::sync::{Notify, OwnedSemaphorePermit, mpsc};
use tokio::task;
use tokio::time::{self, Instant, MissedTickBehavior};
use tracing::debug;

use crate::config::Limits;
use crate::engine::Job;
use crate::keys::KeyHash;
use crate::server::Timings;

/// Replies up to this size are turned into JSON in the connection's own task.
/// Larger ones could hold up other connections, so they get a separate thread.
const SMALL_REPLY: usize = 64 * 1024;

/// A value from the database. `None` is sent as `null`.
pub(crate) type Data = Option<Node>;

/// Held while a request is unanswered.
pub(crate) struct Slot {
    _place: OwnedSemaphorePermit,
    /// Only for a request that the engine has to answer.
    in_engine: Option<Arc<()>>,
}

impl Slot {
    pub fn new(place: OwnedSemaphorePermit) -> Self {
        Self {
            _place: place,
            in_engine: None,
        }
    }

    pub fn for_engine(mut self, waiting: &Arc<()>) -> Self {
        self.in_engine = Some(Arc::clone(waiting));
        self
    }
}

/// The way to send something to one client.
#[derive(Clone)]
pub(crate) struct Client {
    /// Tells clients apart.
    pub number: u64,
    /// The key it signed in with, or `None` before that and in open mode.
    pub key: Option<KeyHash>,
    queue: mpsc::Sender<Outgoing>,
    too_slow: Arc<Notify>,
}

pub(crate) enum Outgoing {
    Reply(Reply<Data>, Slot),
    Event { sub: u64, event: Arc<Event> },
    Close(CloseFrame),
}

/// An event for everyone who watches the same path.
pub(crate) struct Event {
    update: Update,
    rev: u64,
    /// The JSON text without `sub`, which is all that differs between clients.
    /// The first connection that needs it makes it for all of them.
    text: OnceLock<String>,
}

impl Client {
    pub fn new(number: u64, limits: Limits) -> (Self, mpsc::Receiver<Outgoing>) {
        let (queue, outgoing) = mpsc::channel(limits.waiting_messages);
        let client = Self {
            number,
            key: None,
            queue,
            too_slow: Arc::new(Notify::new()),
        };
        (client, outgoing)
    }

    pub fn reply(&self, reply: Reply<Data>, slot: Slot) {
        self.send(Outgoing::Reply(reply, slot));
    }

    /// Returns false if the client gets no more events, because it is gone or
    /// too slow.
    pub fn event(&self, sub: u64, event: Arc<Event>) -> bool {
        self.send(Outgoing::Event { sub, event })
    }

    /// Never waits, so one slow client cannot hold up the engine.
    fn send(&self, message: Outgoing) -> bool {
        let result = self.queue.try_send(message);
        if let Err(mpsc::error::TrySendError::Full(_)) = result {
            self.too_slow.notify_one();
        }
        result.is_ok()
    }

    /// Closes the connection after everything that is already waiting.
    pub async fn close(&self, frame: CloseFrame) {
        let _ = self.queue.send(Outgoing::Close(frame)).await;
    }
}

impl Event {
    pub fn new(update: Update, rev: u64) -> Self {
        Self {
            update,
            rev,
            text: OnceLock::new(),
        }
    }

    fn text(&self, sub: u64) -> String {
        #[derive(Serialize)]
        struct Shared<'a> {
            #[serde(flatten)]
            change: Change<&'a Data>,
            rev: u64,
        }
        let shared = self.text.get_or_init(|| {
            let change = match &self.update {
                Update::Put { path, value } => Change::Put {
                    path: path.to_string(),
                    value,
                },
                Update::Merge { path, values } => Change::Merge {
                    path: path.to_string(),
                    values: values
                        .iter()
                        .map(|(key, value)| (key.to_string(), value))
                        .collect(),
                },
            };
            let shared = Shared {
                change,
                rev: self.rev,
            };
            serde_json::to_string(&shared).expect("the database only holds valid JSON")
        });
        // Put `sub` in front of the other fields.
        format!("{{\"sub\":{sub},{}", &shared[1..])
    }
}

/// Sends what is in the queue, and regular pings, until the connection closes
/// or the client stops reading.
pub(crate) struct Writer {
    pub client: Client,
    pub sink: SplitSink<WebSocket, Message>,
    pub outgoing: mpsc::Receiver<Outgoing>,
    pub jobs: mpsc::Sender<Job>,
    pub limits: Limits,
    pub timings: Timings,
}

impl Writer {
    pub async fn run(mut self) {
        let too_slow = Arc::clone(&self.client.too_slow);
        tokio::select! {
            () = self.send_all() => return,
            () = too_slow.notified() => {}
        }
        debug!(connection = self.client.number, "too slow, disconnecting");
        // What is waiting is lost with the connection. A client that still
        // reads a little may get the reason.
        let frame = CloseFrame {
            code: close::TOO_SLOW,
            reason: "too many messages were waiting".into(),
        };
        let closing = self.sink.send(Message::Close(Some(frame)));
        let _ = time::timeout(self.timings.linger, closing).await;
    }

    async fn send_all(&mut self) {
        let mut pings = time::interval_at(Instant::now() + self.timings.ping, self.timings.ping);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // Subscriptions whose first value was too large. The client does not
        // know them, so it must not get their events.
        let mut cancelled = HashSet::new();
        loop {
            let (message, _slot) = tokio::select! {
                next = self.outgoing.recv() => match next {
                    Some(Outgoing::Reply(reply, slot)) => {
                        let sub = match reply.result {
                            Ok(Success::Subscribed { sub, .. }) => Some(sub),
                            _ => None,
                        };
                        let (text, fits) = to_text(reply, self.limits.read_bytes).await;
                        if let (Some(sub), false) = (sub, fits) {
                            cancelled.insert(sub);
                            let client = self.client.number;
                            let _ = self.jobs.send(Job::Cancel { client, sub }).await;
                        }
                        (Some(Message::Text(text.into())), Some(slot))
                    }
                    Some(Outgoing::Event { sub, .. }) if cancelled.contains(&sub) => {
                        (None, None)
                    }
                    Some(Outgoing::Event { sub, event }) => {
                        (Some(Message::Text(event.text(sub).into())), None)
                    }
                    Some(Outgoing::Close(frame)) => (Some(Message::Close(Some(frame))), None),
                    None => return,
                },
                _ = pings.tick() => (Some(Message::Ping(Bytes::new())), None),
            };
            let last = matches!(message, Some(Message::Close(_)));
            // Several waiting messages can leave together.
            let more = !last && !self.outgoing.is_empty();
            let sending = async {
                if let Some(message) = message {
                    self.sink.feed(message).await?;
                }
                // Even without a new message, earlier ones may still be held.
                if more {
                    Ok(())
                } else {
                    self.sink.flush().await
                }
            };
            match time::timeout(self.timings.silence, sending).await {
                Ok(Ok(())) if !last => {}
                _ => return,
            }
        }
    }
}

/// Turns a reply into JSON text. If it is too large, the text is an error
/// instead, and the result is false.
async fn to_text(reply: Reply<Data>, limit: usize) -> (String, bool) {
    if let Some(text) = to_text_within(&reply, limit.min(SMALL_REPLY)) {
        return (text, true);
    }
    let id = reply.id;
    if limit > SMALL_REPLY {
        let large = task::spawn_blocking(move || to_text_within(&reply, limit));
        if let Ok(Some(text)) = large.await {
            return (text, true);
        }
    }
    let message = format!("the value is larger than {limit} bytes of JSON");
    let reply = Reply::<Data> {
        id,
        result: Err(Error::new(ErrorCode::TooLarge, message)),
    };
    let text = serde_json::to_string(&reply).expect("an error is always valid JSON");
    (text, false)
}

/// Stops as soon as the text would be longer than `limit`.
fn to_text_within(reply: &Reply<Data>, limit: usize) -> Option<String> {
    struct Limited {
        text: Vec<u8>,
        limit: usize,
    }

    impl io::Write for Limited {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.text.len() + bytes.len() > self.limit {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            self.text.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut limited = Limited {
        text: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut limited, reply).ok()?;
    String::from_utf8(limited.text).ok()
}
