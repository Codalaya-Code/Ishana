//! One client's connection.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::StreamExt;
use futures_util::stream::SplitStream;
use ishana_core::{Edit, Path, PathError, ValueError};
use ishana_protocol::{
    Error, ErrorCode, OnDisconnect, Operation, Refused, Reply, Request, Success, VERSION, close,
};
use serde_json::{Map, Value};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{self, Instant};
use tracing::debug;

use crate::client::{Client, Slot, Writer};
use crate::config::Limits;
use crate::engine::{Command, Job, Registered, SharedView};
use crate::keys::{KeyHash, Keys};
use crate::server::{Timings, unix_time};

/// How many requests of one client can be unanswered. The server reads no
/// further until it has sent an answer. [`Limits::waiting_messages`] is always
/// larger, so answers alone never make a client count as too slow.
const SLOTS: u32 = 100;

/// How long a read waits for the engine to finish a batch, before it gets in the
/// queue for the engine. Other connections share this thread, and must not wait
/// while the engine does something long.
const READ_WAIT: Duration = Duration::from_millis(1);

/// What a connection needs from the server.
pub(crate) struct Context {
    pub number: u64,
    pub jobs: mpsc::Sender<Job>,
    pub view: SharedView,
    pub keys: watch::Receiver<Arc<Keys>>,
    /// Becomes true when the server shuts down.
    pub stopping: watch::Receiver<bool>,
    pub limits: Limits,
    pub timings: Timings,
}

/// Why the server stopped reading from a client.
enum End {
    /// The connection is broken or silent.
    Gone,
    /// The client is closing the connection, or the server has just done so.
    Left,
    Close(CloseFrame),
}

pub(crate) async fn run(socket: WebSocket, context: Context) {
    let number = context.number;
    debug!(connection = number, "connected");

    let (sink, mut stream) = socket.split();
    let (client, outgoing) = Client::new(number, context.limits);
    let writer = Writer {
        client: client.clone(),
        sink,
        outgoing,
        jobs: context.jobs.clone(),
        limits: context.limits,
        timings: context.timings,
    };
    let mut writer = tokio::spawn(writer.run());
    let mut reader = Reader {
        client,
        slots: Arc::new(Semaphore::new(SLOTS as usize)),
        in_engine: Arc::new(()),
        context: &context,
    };
    let end = reader.read(&mut stream, &mut writer).await;

    // Give the client a moment to read the close code and answer it.
    let _ = time::timeout(context.timings.linger, async {
        let mut too_large = false;
        match end {
            End::Gone => return,
            End::Left => {}
            End::Close(frame) => {
                debug!(connection = number, code = frame.code, "closing");
                too_large = frame.code == close::MESSAGE_TOO_LARGE;
                reader.client.close(frame).await;
                let _ = (&mut writer).await;
            }
        }
        // Reading to the end also answers a close message from the client.
        while let Some(Ok(_)) = stream.next().await {}
        if too_large {
            // The rest of the message was never read. Ending now would reset
            // the connection, and the client could miss the code.
            std::future::pending::<()>().await;
        }
    })
    .await;
    writer.abort();
    debug!(connection = number, "disconnected");
}

struct Reader<'a> {
    client: Client,
    slots: Arc<Semaphore>,
    /// The slot of every request that the engine has to answer holds a copy.
    in_engine: Arc<()>,
    context: &'a Context,
}

impl Reader<'_> {
    async fn read(
        &mut self,
        stream: &mut SplitStream<WebSocket>,
        writer: &mut JoinHandle<()>,
    ) -> End {
        let deadline = Instant::now() + self.context.timings.auth;
        let mut stopping = self.context.stopping.clone();
        let mut keys = self.context.keys.clone();
        // What the key allowed when the client signed in.
        let mut access = None;
        loop {
            let silence = Instant::now() + self.context.timings.silence;
            let signed_in = access.is_some();
            let until = if signed_in { silence } else { deadline };
            let message = tokio::select! {
                biased;
                () = stopped(&mut stopping) => return self.finish().await,
                _ = &mut *writer => return End::Left,
                Ok(()) = keys.changed(), if signed_in => {
                    let keys = keys.borrow_and_update();
                    match keys.access(self.client.key.as_ref()) {
                        now if now == access.as_ref() => continue,
                        Some(_) => {
                            let reason = "the access of this key was changed";
                            return closing(close::ACCESS_CHANGED, reason);
                        }
                        None => return closing(close::AUTH, "the access key was removed"),
                    }
                }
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
                let keys = Arc::clone(&keys.borrow_and_update());
                match sign_in(&text, &keys) {
                    Ok((id, key)) => {
                        let name = key.as_ref().and_then(|key| keys.name(key));
                        debug!(connection = self.context.number, key = name, "signed in");
                        self.client.key = key;
                        let welcome = Success::Welcome {
                            version: VERSION,
                            time: unix_time(),
                        };
                        self.client.reply(Reply::success(id, welcome), slot);
                        access = keys.access(self.client.key.as_ref()).cloned();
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
        Slot::new(slots.acquire_owned().await.expect("slots are never closed"))
    }

    /// Answers a request, or passes it to the engine.
    async fn handle(&mut self, text: &str, slot: Slot) -> Result<(), End> {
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
                let slot = match &command {
                    Command::Get(path) => match self.read_now(id, path, slot) {
                        Some(slot) => slot,
                        None => return Ok(()),
                    },
                    _ => slot,
                };
                let slot = slot.for_engine(&self.in_engine);
                let job = Job::Request {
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

    /// Answers a `get` without the engine, so that many clients can read at the
    /// same time. Gives the slot back if the engine has to do it.
    fn read_now(&mut self, id: u64, path: &Path, slot: Slot) -> Option<Slot> {
        // A read must not overtake an earlier write of the same client.
        if Arc::get_mut(&mut self.in_engine).is_none() {
            return Some(slot);
        }
        let view = self.context.view.try_read_for(READ_WAIT);
        let Some(view) = view.filter(|view| view.is_ready()) else {
            return Some(slot);
        };
        let result = view.read(self.client.key.as_ref(), path);
        // The engine cannot go on yet, so no newer event gets in front of this.
        let id = Some(id);
        self.client.reply(Reply { id, result }, slot);
        None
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

/// Checks the first message. Returns its `id`, and which key it has.
fn sign_in(text: &str, keys: &Keys) -> Result<(u64, Option<KeyHash>), Refused> {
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
        Operation::Auth { .. } if keys.is_open() => Ok((request.id, None)),
        Operation::Auth { key, .. } => {
            let hash = key.as_deref().map(KeyHash::of);
            if hash.is_some() && keys.access(hash.as_ref()).is_some() {
                return Ok((request.id, hash));
            }
            let message = match hash {
                Some(_) => "the access key is not valid",
                None => "this server needs an access key",
            };
            Err(Refused {
                id: Some(request.id),
                error: Error::new(ErrorCode::AuthFailed, message),
            })
        }
        _ => Err(required(Some(request.id))),
    }
}

/// Turns an operation into work for the engine, or `None` for `ping`.
pub(crate) fn command(operation: Operation) -> Result<Option<Command>, Error> {
    Ok(Some(match operation {
        Operation::Ping => return Ok(None),
        Operation::Get { path } => Command::Get(parse(&path)?),
        Operation::Set { path, value } => Command::Write(set(&path, value)?),
        Operation::Update { path, values } => Command::Write(update(&path, values)?),
        Operation::Delete { path } => Command::Write(Edit::delete(parse(&path)?)),
        Operation::Subscribe { path } => Command::Subscribe(parse(&path)?),
        Operation::Unsubscribe { sub } => Command::Unsubscribe(sub),
        Operation::OnDisconnect(action) => {
            // The action is kept too, so that it can be saved.
            let edit = match action.clone() {
                OnDisconnect::Set { path, value } => set(&path, value)?,
                OnDisconnect::Update { path, values } => update(&path, values)?,
                OnDisconnect::Delete { path } => Edit::delete(parse(&path)?),
                OnDisconnect::Cancel { path } => {
                    return Ok(Some(Command::CancelOnDisconnect(parse(&path)?)));
                }
            };
            Command::OnDisconnect(Registered::new(action, edit))
        }
        Operation::Auth { .. } => {
            let message = "this connection has already sent \"auth\"";
            return Err(Error::new(ErrorCode::BadRequest, message));
        }
    }))
}

fn set(path: &str, value: Value) -> Result<Edit, Error> {
    Edit::set(parse(path)?, value).map_err(invalid_value)
}

fn update(path: &str, values: Map<String, Value>) -> Result<Edit, Error> {
    Edit::update(parse(path)?, values).map_err(invalid_value)
}

fn invalid_value(error: ValueError) -> Error {
    Error::new(ErrorCode::InvalidValue, error.to_string())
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

#[cfg(test)]
mod tests {
    use ishana_core::Database;
    use serde_json::json;

    use super::*;
    use crate::client::Outgoing;
    use crate::config::Config;
    use crate::engine::View;

    /// There is no engine here, so what gets in its queue stays there.
    #[tokio::test]
    async fn reads_only_need_the_engine_when_they_would_be_wrong_without_it() {
        let mut database = Database::new();
        database.set(&"/a".parse().unwrap(), json!(1)).unwrap();
        let keys = Config::parse("open = true").unwrap().keys;
        let view = SharedView::new(View::new(database, Arc::new(keys.clone())).into());
        view.write().set_ready(true);
        let (jobs, mut waiting) = mpsc::channel(10);
        let context = Context {
            number: 1,
            jobs,
            view: Arc::clone(&view),
            keys: watch::channel(Arc::new(keys)).1,
            stopping: watch::channel(false).1,
            limits: Limits::default(),
            timings: Timings::default(),
        };
        let (client, mut outgoing) = Client::new(1, context.limits);
        let mut reader = Reader {
            client,
            slots: Arc::new(Semaphore::new(SLOTS as usize)),
            in_engine: Arc::new(()),
            context: &context,
        };
        let get = r#"{"id":1,"op":"get","path":"/a"}"#;
        let set = r#"{"id":1,"op":"set","path":"/a","value":2}"#;

        let slot = reader.slot().await;
        assert!(reader.handle(get, slot).await.is_ok());
        let Ok(Outgoing::Reply(reply, _)) = outgoing.try_recv() else {
            panic!("the read was not answered at once");
        };
        assert_eq!(serde_json::to_value(reply).unwrap()["value"], json!(1));
        assert!(waiting.try_recv().is_err());

        // After a write that has no answer yet.
        for request in [set, get] {
            let slot = reader.slot().await;
            assert!(reader.handle(request, slot).await.is_ok());
        }
        assert!(outgoing.try_recv().is_err());
        assert!(waiting.try_recv().is_ok() && waiting.try_recv().is_ok());

        // While the engine is busy, and when it is done.
        let path = "/a".parse().unwrap();
        for busy in [true, false] {
            let slot = reader.slot().await;
            let lock = busy.then(|| view.write());
            assert_eq!(reader.read_now(1, &path, slot).is_some(), busy);
            drop(lock);
        }
        assert!(outgoing.try_recv().is_ok());
    }
}
