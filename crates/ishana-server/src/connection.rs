//! One client's connection.

use std::io;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use ishana_core::{Edit, Node, Path, PathError, ValueError};
use ishana_protocol::{
    Error, ErrorCode, OnDisconnect, Operation, Refused, Reply, Request, Success, VERSION, close,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::{self, JoinHandle};
use tokio::time::{self, Instant, MissedTickBehavior};
use tracing::debug;

use crate::config::Limits;
use crate::engine::{Command, Job};
use crate::server::{Timings, unix_time};

/// How many messages can wait to be sent to one client.
const SEND_QUEUE: usize = 1000;

/// How many requests of one client can be unanswered. The server reads no
/// further until it has sent an answer. This is less than [`SEND_QUEUE`], so
/// answers alone can never fill the queue.
const SLOTS: u32 = 100;

/// Replies up to this size are turned into JSON in the connection's own task.
/// Larger ones could hold up other connections, so they get a separate thread.
const SMALL_REPLY: usize = 64 * 1024;

/// A value from the database. `None` is sent as `null`.
pub(crate) type Data = Option<Node>;

/// Held while a request is unanswered.
pub(crate) type Slot = OwnedSemaphorePermit;

/// What a connection needs from the server.
pub(crate) struct Context {
    pub number: u64,
    pub jobs: mpsc::Sender<Job>,
    /// Becomes true when the server shuts down.
    pub stopping: watch::Receiver<bool>,
    pub limits: Limits,
    pub timings: Timings,
}

/// The way to send something to one client.
#[derive(Clone)]
pub(crate) struct Client {
    queue: mpsc::Sender<Outgoing>,
}

enum Outgoing {
    Reply(Reply<Data>, Slot),
    Close(CloseFrame),
}

/// Why the server stopped reading from a client.
enum End {
    /// The connection is broken or silent.
    Gone,
    /// The client is closing the connection.
    Left,
    Close(CloseFrame),
}

impl Client {
    pub fn reply(&self, reply: Reply<Data>, slot: Slot) {
        // This only fails if the client is gone, and then nobody needs it.
        let _ = self.queue.try_send(Outgoing::Reply(reply, slot));
    }
}

pub(crate) async fn run(socket: WebSocket, context: Context) {
    let number = context.number;
    debug!(connection = number, "connected");

    let (sink, mut stream) = socket.split();
    let (queue, outgoing) = mpsc::channel(SEND_QUEUE);
    let mut writer = tokio::spawn(write(sink, outgoing, context.limits, context.timings));
    let reader = Reader {
        client: Client { queue },
        slots: Arc::new(Semaphore::new(SLOTS as usize)),
        context: &context,
    };
    let end = reader.read(&mut stream, &mut writer).await;

    if let End::Left = end {
        // Reading to the end also answers the client's close message.
        let rest = async { while let Some(Ok(_)) = stream.next().await {} };
        let _ = time::timeout(context.timings.linger, rest).await;
    } else if let End::Close(frame) = end {
        debug!(connection = number, code = frame.code, "closing");
        let too_large = frame.code == close::MESSAGE_TOO_LARGE;
        let _ = reader.client.queue.send(Outgoing::Close(frame)).await;
        // Give the client a moment to read the close code and answer it.
        let _ = time::timeout(context.timings.linger, async {
            let _ = (&mut writer).await;
            while let Some(Ok(_)) = stream.next().await {}
            if too_large {
                // The rest of the message was never read. Ending now would
                // reset the connection, and the client could miss the code.
                std::future::pending::<()>().await;
            }
        })
        .await;
    }
    writer.abort();
    debug!(connection = number, "disconnected");
}

struct Reader<'a> {
    client: Client,
    slots: Arc<Semaphore>,
    context: &'a Context,
}

impl Reader<'_> {
    async fn read(&self, stream: &mut SplitStream<WebSocket>, writer: &mut JoinHandle<()>) -> End {
        let deadline = Instant::now() + self.context.timings.auth;
        let mut stopping = self.context.stopping.clone();
        let mut signed_in = false;
        loop {
            let silence = Instant::now() + self.context.timings.silence;
            let until = if signed_in { silence } else { deadline };
            let message = tokio::select! {
                biased;
                () = stopped(&mut stopping) => return self.finish().await,
                _ = &mut *writer => return End::Gone,
                message = time::timeout_at(until, stream.next()) => message,
            };
            let text = match message {
                Ok(Some(Ok(Message::Text(text)))) => text,
                Ok(Some(Ok(Message::Binary(_)))) => {
                    return closing(close::BINARY_FRAME, "binary frames are not supported");
                }
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                Ok(Some(Err(error))) if is_too_large(&error) => {
                    return closing(close::MESSAGE_TOO_LARGE, "the message is too large");
                }
                Ok(Some(Ok(Message::Close(_)))) => return End::Left,
                Ok(Some(Err(_)) | None) => return End::Gone,
                Err(_) if signed_in => return End::Gone,
                Err(_) => return closing(close::AUTH, "\"auth\" did not arrive in time"),
            };

            let slot = self.slot().await;
            if signed_in {
                if let Err(refused) = self.handle(&text, slot).await {
                    return refused;
                }
            } else {
                match sign_in(&text) {
                    Ok(id) => {
                        let welcome = Success::Welcome {
                            version: VERSION,
                            time: unix_time(),
                        };
                        self.client.reply(Reply::success(id, welcome), slot);
                        signed_in = true;
                    }
                    Err(refused) => {
                        let code = refused.error.code.close_code().unwrap_or(close::AUTH);
                        let reason = refused.error.message.clone();
                        self.client.reply(refused.into(), slot);
                        return closing(code, reason);
                    }
                }
            }
        }
    }

    /// Waits until the client has few enough unanswered requests.
    async fn slot(&self) -> Slot {
        let slots = Arc::clone(&self.slots);
        slots.acquire_owned().await.expect("slots are never closed")
    }

    /// Answers a request, or passes it to the engine.
    async fn handle(&self, text: &str, slot: Slot) -> Result<(), End> {
        let request = match Request::parse(text) {
            Ok(request) => request,
            Err(refused) => {
                self.client.reply(refused.into(), slot);
                return Ok(());
            }
        };
        let id = request.id;
        match command(request.operation) {
            Ok(Some(command)) => {
                let job = Job {
                    id,
                    command,
                    client: self.client.clone(),
                    slot,
                };
                // This only fails if the engine is gone, and the server with it.
                self.context.jobs.send(job).await.map_err(|_| End::Gone)?;
            }
            Ok(None) => {
                let pong = Success::Pong { time: unix_time() };
                self.client.reply(Reply::success(id, pong), slot);
            }
            Err(error) => self.client.reply(Reply::error(id, error), slot),
        }
        Ok(())
    }

    /// Waits until every request is answered and sent.
    async fn finish(&self) -> End {
        let _ = self.slots.acquire_many(SLOTS).await;
        closing(close::SHUTTING_DOWN, "the server is shutting down")
    }
}

/// Completes when the server starts to shut down.
pub(crate) async fn stopped(stopping: &mut watch::Receiver<bool>) {
    let _ = stopping.wait_for(|stopping| *stopping).await;
}

/// Checks the first message and returns its `id`.
fn sign_in(text: &str) -> Result<u64, Refused> {
    let required = |id| Refused {
        id,
        error: Error::new(
            ErrorCode::AuthRequired,
            "the first message must be a valid \"auth\"",
        ),
    };
    let request = Request::parse(text).map_err(|refused| required(refused.id))?;
    match request.operation {
        Operation::Auth { version, .. } if version != VERSION => Err(Refused {
            id: Some(request.id),
            error: Error::unsupported_version(),
        }),
        // The server is always in open mode for now, so the key is ignored.
        Operation::Auth { .. } => Ok(request.id),
        _ => Err(required(Some(request.id))),
    }
}

/// Turns an operation into work for the engine, or `None` for `ping`.
fn command(operation: Operation) -> Result<Option<Command>, Error> {
    let edit = match operation {
        Operation::Ping => return Ok(None),
        Operation::Get { path } => return Ok(Some(Command::Get(parse(&path)?))),
        Operation::Set { path, value } => Edit::set(parse(&path)?, value),
        Operation::Update { path, values } => Edit::update(parse(&path)?, values),
        Operation::Delete { path } => Ok(Edit::delete(parse(&path)?)),
        Operation::Auth { .. } => {
            let message = "this connection has already sent \"auth\"";
            return Err(Error::new(ErrorCode::BadRequest, message));
        }
        Operation::Subscribe { .. }
        | Operation::Unsubscribe { .. }
        | Operation::OnDisconnect(
            OnDisconnect::Set { .. }
            | OnDisconnect::Update { .. }
            | OnDisconnect::Delete { .. }
            | OnDisconnect::Cancel { .. },
        ) => {
            let message = "this server does not support this operation yet";
            return Err(Error::new(ErrorCode::UnknownOp, message));
        }
    };
    let edit =
        edit.map_err(|error: ValueError| Error::new(ErrorCode::InvalidValue, error.to_string()))?;
    Ok(Some(Command::Write(edit)))
}

fn parse(path: &str) -> Result<Path, Error> {
    path.parse()
        .map_err(|error: PathError| Error::new(ErrorCode::InvalidPath, error.to_string()))
}

fn closing(code: u16, reason: impl Into<String>) -> End {
    End::Close(CloseFrame {
        code,
        reason: reason.into().into(),
    })
}

fn is_too_large(error: &axum::Error) -> bool {
    let source = std::error::Error::source(error);
    source
        .and_then(|error| error.downcast_ref::<tungstenite::Error>())
        .is_some_and(|error| matches!(error, tungstenite::Error::Capacity(_)))
}

/// Sends what is in the queue, and regular pings, until the connection closes
/// or the client stops reading.
async fn write(
    mut sink: SplitSink<WebSocket, Message>,
    mut outgoing: mpsc::Receiver<Outgoing>,
    limits: Limits,
    timings: Timings,
) {
    let mut pings = time::interval_at(Instant::now() + timings.ping, timings.ping);
    pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let (message, _slot) = tokio::select! {
            next = outgoing.recv() => match next {
                Some(Outgoing::Reply(reply, slot)) => {
                    (Message::Text(to_text(reply, limits.read_bytes).await.into()), Some(slot))
                }
                Some(Outgoing::Close(frame)) => (Message::Close(Some(frame)), None),
                None => return,
            },
            _ = pings.tick() => (Message::Ping(Bytes::new()), None),
        };
        let last = matches!(message, Message::Close(_));
        // Several waiting messages can leave together.
        let more = !last && !outgoing.is_empty();
        let sending = async {
            if more {
                sink.feed(message).await
            } else {
                sink.send(message).await
            }
        };
        match time::timeout(timings.silence, sending).await {
            Ok(Ok(())) if !last => {}
            _ => return,
        }
    }
}

/// Turns a reply into JSON text, or into an error if it is too large.
async fn to_text(reply: Reply<Data>, limit: usize) -> String {
    if let Some(text) = to_text_within(&reply, limit.min(SMALL_REPLY)) {
        return text;
    }
    let id = reply.id;
    let text = if limit > SMALL_REPLY {
        task::spawn_blocking(move || to_text_within(&reply, limit))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    text.unwrap_or_else(|| {
        let message = format!("the value is larger than {limit} bytes of JSON");
        let reply = Reply::<Data> {
            id,
            result: Err(Error::new(ErrorCode::TooLarge, message)),
        };
        serde_json::to_string(&reply).expect("an error is always valid JSON")
    })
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

#[cfg(test)]
pub(crate) fn test_client() -> (Client, Slot) {
    let (queue, _) = mpsc::channel(1);
    let slot = Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap();
    (Client { queue }, slot)
}
