//! The engine: the only owner of the database.
//!
//! It has a thread of its own. As a task among the connections, it would keep
//! them from sending its answers while it works through a long queue.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::mpsc as threads;

use imbl::OrdMap;
use ishana_core::{Access, Change, Database, Edit, Forbidden, Path, Watchers, Write, WriteError};
use ishana_protocol::{Error, ErrorCode, OnDisconnect, Operation, Reply, Request, Success};
use tokio::sync::mpsc;
use tracing::{debug, info};

use crate::client::{Client, Data, Event, Slot};
use crate::config::Limits;
use crate::connection;
use crate::keys::{KeyHash, Keys};
use crate::saving::Saving;
use crate::server::unix_time;
use crate::store::{Loaded, State};

/// How many requests can wait for the engine. When the queue is full,
/// connections stop reading, which slows their clients down.
pub(crate) const QUEUE: usize = 1024;

/// How many requests the engine takes from the queue at once.
const BATCH: usize = 64;

pub(crate) enum Job {
    /// One valid request, and where its answer goes.
    Request {
        id: u64,
        command: Command,
        client: Client,
        slot: Slot,
    },
    /// The first value of a subscription was too large to send, so the client
    /// does not have it.
    Cancel { client: u64, sub: u64 },
    /// The owner changed the access keys.
    Keys(Arc<Keys>),
    /// The connection has ended, and sends nothing after this.
    Left { client: u64 },
    /// The saver is ready for the newest state.
    Save,
    /// Connections that did not close in time must not keep the engine going.
    Stop,
}

pub(crate) enum Command {
    Get(Path),
    Write(Edit),
    Subscribe(Path),
    Unsubscribe(u64),
    OnDisconnect(Box<Registered>),
    CancelOnDisconnect(Path),
    #[cfg(test)]
    Fail,
}

/// Every registered `onDisconnect` write, by its client and a number that goes
/// up. Copies are cheap, so one can be saved with each snapshot.
pub(crate) type OnDisconnects = OrdMap<(u64, u64), Arc<Registered>>;

/// One `onDisconnect` write.
#[derive(Debug, PartialEq)]
pub(crate) struct Registered {
    /// The key that the client signed in with.
    pub key: Option<KeyHash>,
    /// The request as text, for saving it.
    pub request: String,
    edit: Edit,
}

impl Registered {
    /// The key is added when the engine registers the write.
    pub fn new(action: OnDisconnect, edit: Edit) -> Box<Self> {
        let request = Request {
            id: 0,
            operation: Operation::OnDisconnect(action),
        };
        let request =
            serde_json::to_string(&request).expect("a request can always be written as JSON");
        Box::new(Self {
            key: None,
            request,
            edit,
        })
    }

    /// Reads a saved request. `None` if it is not an `onDisconnect` write.
    pub fn from_text(key: Option<KeyHash>, request: &str) -> Option<Arc<Self>> {
        let operation = Request::parse(request).ok()?.operation;
        match connection::command(operation) {
            Ok(Some(Command::OnDisconnect(write))) => Some(Arc::new(Self { key, ..*write })),
            _ => None,
        }
    }
}

/// Runs jobs one at a time, until nothing can send any more. `states` gets the
/// newest state when the saver asks for it, and once more at the end.
pub(crate) fn run(
    mut jobs: mpsc::Receiver<Job>,
    keys: Arc<Keys>,
    limits: Limits,
    loaded: Loaded,
    saving: Arc<Saving>,
    states: Option<threads::Sender<State>>,
) {
    let mut engine = Engine {
        database: loaded.database,
        watchers: Watchers::new(),
        clients: HashMap::new(),
        on_disconnect: loaded.on_disconnect,
        registered: 0,
        keys,
        limits,
        saving,
    };
    engine.finish_last_run();
    // This only fails if the saver has failed, and the server is stopping.
    let save = |engine: &Engine| states.as_ref().map(|states| states.send(engine.state()));
    // Taking many at once saves a trip to the queue for each.
    let mut batch = Vec::with_capacity(BATCH);
    'working: while jobs.blocking_recv_many(&mut batch, BATCH) > 0 {
        for job in batch.drain(..) {
            match job {
                Job::Request {
                    id,
                    command,
                    client,
                    slot,
                } => engine.answer(id, command, &client, slot),
                Job::Cancel { client, sub } => {
                    engine.unsubscribe(client, sub);
                }
                Job::Keys(keys) => engine.replace_keys(keys),
                Job::Left { client } => engine.left(client),
                Job::Save => {
                    save(&engine);
                }
                Job::Stop => break 'working,
            }
        }
    }
    save(&engine);
}

struct Engine {
    database: Database,
    watchers: Watchers<Watcher>,
    /// Clients that have had a subscription.
    clients: HashMap<u64, Watching>,
    /// Each client's writes are in the order they will run, with one for each
    /// path.
    on_disconnect: OnDisconnects,
    /// How many `onDisconnect` writes were registered so far.
    registered: u64,
    keys: Arc<Keys>,
    limits: Limits,
    saving: Arc<Saving>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Watcher {
    client: u64,
    sub: u64,
}

struct Watching {
    client: Client,
    last_sub: u64,
    subs: BTreeMap<u64, Path>,
}

impl Engine {
    fn answer(&mut self, id: u64, command: Command, client: &Client, slot: Slot) {
        let mut change = None;
        let result = match command {
            // What a client that left had registered is still written. It was
            // accepted before, and is saved as soon as that works again.
            Command::Write(_) | Command::OnDisconnect(_) | Command::CancelOnDisconnect(_)
                if let Some(problem) = self.saving.problem() =>
            {
                Err(Error::new(ErrorCode::CannotSave, problem.message()))
            }
            // This copies nothing. The value is turned into JSON by the
            // connection.
            Command::Get(path) => self.check_read(client, &path).map(|()| Success::Read {
                rev: self.database.revision(),
                value: self.value(&path),
            }),
            Command::Write(edit) => self.write(client.key.as_ref(), edit).map(|write| {
                change = write.change;
                Success::Written {
                    rev: write.revision,
                }
            }),
            Command::Subscribe(path) => self.subscribe(client, path),
            Command::Unsubscribe(sub) => {
                if self.unsubscribe(client.number, sub) {
                    Ok(Success::Done {})
                } else {
                    let message = format!("there is no subscription {sub}");
                    Err(Error::new(ErrorCode::UnknownSubscription, message))
                }
            }
            Command::OnDisconnect(write) => self.register(client, *write),
            Command::CancelOnDisconnect(path) => {
                if let Some(place) = self.registered_at(client.number, &path) {
                    self.on_disconnect.remove(&place);
                }
                Ok(Success::Done {})
            }
            #[cfg(test)]
            Command::Fail => panic!("this failure is part of a test"),
        };
        client.reply(
            Reply {
                id: Some(id),
                result,
            },
            slot,
        );
        // The client that wrote gets its answer before its own event.
        if let Some(change) = change {
            self.publish(&change);
        }
    }

    fn value(&self, path: &Path) -> Data {
        self.database.get(path).cloned()
    }

    fn state(&self) -> State {
        State {
            data: self.database.snapshot(),
            time: self.database.time(),
            on_disconnect: self.on_disconnect.clone(),
        }
    }

    /// What a client with this key can do. If the key is no longer valid,
    /// nothing.
    fn access(&self, key: Option<&KeyHash>) -> Cow<'_, Access> {
        match self.keys.access(key) {
            Some(access) => Cow::Borrowed(access),
            None => Cow::Owned(Access::default()),
        }
    }

    fn check_read(&self, client: &Client, path: &Path) -> Result<(), Error> {
        if self.access(client.key.as_ref()).can_read(path) {
            return Ok(());
        }
        let message = format!("no read access to {path}");
        Err(Error::new(ErrorCode::Forbidden, message))
    }

    fn write(&mut self, key: Option<&KeyHash>, edit: Edit) -> Result<Write, Error> {
        self.database
            .check(&edit, &self.access(key))
            .map_err(forbidden)?;
        self.database.advance_time(unix_time());
        self.database
            .apply(edit)
            .map_err(|error| write_error(&error))
    }

    /// Sends a change to everyone who watches something it touches.
    fn publish(&mut self, change: &Change) {
        let rev = self.database.revision();
        let mut slow = Vec::new();
        self.watchers.updates(change, |watchers, update| {
            // Everyone who watches the same path gets the same event.
            let event = Arc::new(Event::new(update, rev));
            for watcher in watchers {
                let Some(state) = self.clients.get(&watcher.client) else {
                    continue;
                };
                if !state.client.event(watcher.sub, Arc::clone(&event)) {
                    slow.push(watcher.client);
                }
            }
        });
        // These are being disconnected, so they need no more events.
        for client in slow {
            if let Some(state) = self.clients.get_mut(&client) {
                forget_subs(&mut self.watchers, client, state);
            }
        }
    }

    /// Ends the subscriptions of clients whose key was removed or changed. They
    /// are being disconnected, and their `onDisconnect` writes need the new
    /// access.
    fn replace_keys(&mut self, keys: Arc<Keys>) {
        let old = std::mem::replace(&mut self.keys, keys);
        for (client, state) in &mut self.clients {
            let key = state.client.key.as_ref();
            if old.access(key) != self.keys.access(key) {
                forget_subs(&mut self.watchers, *client, state);
            }
        }
    }

    fn watching(&mut self, client: &Client) -> &mut Watching {
        self.clients
            .entry(client.number)
            .or_insert_with(|| Watching {
                client: client.clone(),
                last_sub: 0,
                subs: BTreeMap::new(),
            })
    }

    fn subscribe(&mut self, client: &Client, path: Path) -> Result<Success<Data>, Error> {
        self.check_read(client, &path)?;
        let limit = self.limits.subscriptions;
        let state = self.watching(client);
        if state.subs.len() >= limit {
            let message = format!("a client can have {limit} subscriptions at once");
            return Err(Error::new(ErrorCode::LimitReached, message));
        }
        state.last_sub += 1;
        let sub = state.last_sub;
        state.subs.insert(sub, path.clone());
        let client = client.number;
        self.watchers.add(&path, Watcher { client, sub });
        Ok(Success::Subscribed {
            sub,
            rev: self.database.revision(),
            value: self.value(&path),
        })
    }

    /// Returns false if there is no such subscription.
    fn unsubscribe(&mut self, client: u64, sub: u64) -> bool {
        let state = self.clients.get_mut(&client);
        let Some(path) = state.and_then(|state| state.subs.remove(&sub)) else {
            return false;
        };
        self.watchers.remove(&path, &Watcher { client, sub });
        true
    }

    /// The places of a client's `onDisconnect` writes, in order.
    fn registered_by(&self, client: u64) -> impl Iterator<Item = (&(u64, u64), &Arc<Registered>)> {
        self.on_disconnect.range((client, 0)..=(client, u64::MAX))
    }

    fn registered_at(&self, client: u64, path: &Path) -> Option<(u64, u64)> {
        self.registered_by(client)
            .find(|(_, write)| write.edit.path() == path)
            .map(|(place, _)| *place)
    }

    fn register(&mut self, client: &Client, write: Registered) -> Result<Success<Data>, Error> {
        let path = write.edit.path();
        // The rest is checked when it runs, because the data can change.
        if !self.access(client.key.as_ref()).can_write(path) {
            return Err(forbidden(Forbidden(path.clone())));
        }
        let limit = self.limits.on_disconnect;
        let old = self.registered_at(client.number, path);
        let others = self.registered_by(client.number).count() - usize::from(old.is_some());
        if others >= limit {
            let message = format!("a client can have {limit} onDisconnect writes at once");
            return Err(Error::new(ErrorCode::LimitReached, message));
        }
        if let Some(old) = old {
            self.on_disconnect.remove(&old);
        }
        self.registered += 1;
        let place = (client.number, self.registered);
        let key = client.key;
        let write = Arc::new(Registered { key, ..write });
        self.on_disconnect.insert(place, write);
        Ok(Success::Done {})
    }

    fn left(&mut self, client: u64) {
        if let Some(mut state) = self.clients.remove(&client) {
            forget_subs(&mut self.watchers, client, &mut state);
        }
        let places: Vec<_> = self
            .registered_by(client)
            .map(|(place, _)| *place)
            .collect();
        for place in places {
            self.run_registered(place);
        }
    }

    /// Makes the `onDisconnect` writes of clients that were still connected when
    /// the server last ended, for example in a crash.
    fn finish_last_run(&mut self) {
        let places: Vec<_> = self.on_disconnect.keys().copied().collect();
        if !places.is_empty() {
            info!("making {} onDisconnect writes from before", places.len());
        }
        for place in places {
            self.run_registered(place);
        }
    }

    fn run_registered(&mut self, place: (u64, u64)) {
        let Some(registered) = self.on_disconnect.remove(&place) else {
            return;
        };
        match self.write(registered.key.as_ref(), registered.edit.clone()) {
            Ok(write) => {
                if let Some(change) = write.change {
                    self.publish(&change);
                }
            }
            Err(error) => {
                let code = error.code;
                debug!(connection = place.0, ?code, "skipped an onDisconnect write");
            }
        }
    }
}

fn forget_subs(watchers: &mut Watchers<Watcher>, client: u64, state: &mut Watching) {
    for (sub, path) in std::mem::take(&mut state.subs) {
        watchers.remove(&path, &Watcher { client, sub });
    }
}

fn forbidden(error: Forbidden) -> Error {
    Error::new(ErrorCode::Forbidden, error.to_string())
}

fn write_error(error: &WriteError) -> Error {
    let code = match error {
        WriteError::Value(_) => ErrorCode::InvalidValue,
        WriteError::Array(_) => ErrorCode::InsideArray,
    };
    Error::new(code, error.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::sync::Semaphore;

    use super::*;
    use crate::client::Outgoing;
    use crate::config::Config;
    use crate::keys::{KeyHash, new_key};

    /// A key with access to everything, and its lines in the config file.
    fn key(name: &str) -> (KeyHash, String) {
        let text = new_key(name).unwrap();
        let secret = text.lines().find(|line| line.starts_with("ishana_"));
        let entry = &text[text.find("[[keys]]").unwrap()..];
        let entry = entry.replace("= []", "= [\"/\"]");
        (KeyHash::of(secret.unwrap()), entry)
    }

    /// A connection needs a moment to end after its key is removed. This runs
    /// without connections, so it can look at that moment.
    #[test]
    fn a_removed_key_can_do_nothing_more() {
        let ((old, old_entry), (new, new_entry)) = (key("old"), key("new"));
        let keys = |text: &str| Arc::new(Config::parse(text).unwrap().keys);
        let limits = Limits::default();
        let (mut removed, mut to_removed) = Client::new(1, limits);
        removed.key = Some(old);
        let (mut other, mut to_other) = Client::new(2, limits);
        other.key = Some(new);

        let slots = Arc::new(Semaphore::new(20));
        let (sender, jobs) = mpsc::channel(20);
        let request = |client: &Client, command| {
            let job = Job::Request {
                id: 1,
                command,
                client: client.clone(),
                slot: Arc::clone(&slots).try_acquire_owned().unwrap(),
            };
            sender.try_send(job).ok().unwrap();
        };
        let set = |path: &str| Edit::set(path.parse().unwrap(), json!(1)).unwrap();
        let register = |path: &str| {
            let action = OnDisconnect::Set {
                path: path.into(),
                value: json!(1),
            };
            Command::OnDisconnect(Registered::new(action, set(path)))
        };
        request(&removed, Command::Subscribe(Path::root()));
        request(&removed, register("/late"));
        request(&other, Command::Write(set("/before")));
        let job = Job::Keys(keys(&new_entry));
        sender.try_send(job).ok().unwrap();
        request(&other, Command::Write(set("/after")));
        request(&removed, Command::Get(Path::root()));
        request(&removed, Command::Subscribe(Path::root()));
        request(&removed, Command::Write(set("/a")));
        request(&removed, register("/a"));
        sender.try_send(Job::Left { client: 1 }).ok().unwrap();
        request(&other, Command::Get(Path::root()));
        drop(sender);
        let keys = keys(&(old_entry + &new_entry));
        run(jobs, keys, limits, Loaded::default(), Arc::default(), None);

        let mut seen = Vec::new();
        while let Ok(message) = to_removed.try_recv() {
            seen.push(match message {
                Outgoing::Reply(reply, _) => match reply.result {
                    Ok(_) => "ok",
                    Err(error) if error.code == ErrorCode::Forbidden => "forbidden",
                    Err(_) => "another error",
                },
                Outgoing::Event { .. } => "event",
                Outgoing::Close(_) => "close",
            });
        }
        // The event is for "/before".
        let mut expected = vec!["ok", "ok", "event"];
        expected.extend(["forbidden"; 4]);
        assert_eq!(seen, expected);

        let mut last = Value::Null;
        while let Ok(Outgoing::Reply(reply, _)) = to_other.try_recv() {
            last = serde_json::to_value(reply).unwrap();
        }
        assert_eq!(last["value"], json!({ "before": 1, "after": 1 }));
    }
}
