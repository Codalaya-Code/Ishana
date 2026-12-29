//! The engine: the only owner of the database.
//!
//! It has a thread of its own. As a task among the connections, it would keep
//! them from sending its answers while it works through a long queue.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ishana_core::{Access, Change, Database, Edit, Forbidden, Path, Watchers, Write, WriteError};
use ishana_protocol::{Error, ErrorCode, Reply, Success};
use tokio::sync::mpsc;
use tracing::debug;

use crate::client::{Client, Data, Event, Slot};
use crate::config::Limits;
use crate::keys::Keys;
use crate::server::unix_time;

/// How many requests can wait for the engine. When the queue is full,
/// connections stop reading, which slows their clients down.
pub(crate) const QUEUE: usize = 1024;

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
}

pub(crate) enum Command {
    Get(Path),
    Write(Edit),
    Subscribe(Path),
    Unsubscribe(u64),
    OnDisconnect(Edit),
    CancelOnDisconnect(Path),
    #[cfg(test)]
    Fail,
}

/// Runs jobs one at a time, until nothing can send any more.
pub(crate) fn run(mut jobs: mpsc::Receiver<Job>, keys: Arc<Keys>, limits: Limits) {
    let mut engine = Engine {
        database: Database::new(),
        watchers: Watchers::new(),
        clients: HashMap::new(),
        keys,
        limits,
    };
    while let Some(job) = jobs.blocking_recv() {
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
        }
    }
}

struct Engine {
    database: Database,
    watchers: Watchers<Watcher>,
    /// Clients that have a subscription or an `onDisconnect` write.
    clients: HashMap<u64, State>,
    keys: Arc<Keys>,
    limits: Limits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Watcher {
    client: u64,
    sub: u64,
}

struct State {
    client: Client,
    last_sub: u64,
    subs: BTreeMap<u64, Path>,
    /// In the order they will run, with one for each path.
    on_disconnect: Vec<Edit>,
}

impl Engine {
    fn answer(&mut self, id: u64, command: Command, client: &Client, slot: Slot) {
        let mut change = None;
        let result = match command {
            // This copies nothing. The value is turned into JSON by the
            // connection.
            Command::Get(path) => self.check_read(client, &path).map(|()| Success::Read {
                rev: self.database.revision(),
                value: self.value(&path),
            }),
            Command::Write(edit) => self.write(client, edit).map(|write| {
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
            Command::OnDisconnect(edit) => self.on_disconnect(client, edit),
            Command::CancelOnDisconnect(path) => {
                if let Some(state) = self.clients.get_mut(&client.number) {
                    state.on_disconnect.retain(|edit| *edit.path() != path);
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

    /// What a client can do. With a key that is no longer valid, nothing.
    fn access(&self, client: &Client) -> Cow<'_, Access> {
        match self.keys.access(client.key.as_ref()) {
            Some(access) => Cow::Borrowed(access),
            None => Cow::Owned(Access::default()),
        }
    }

    fn check_read(&self, client: &Client, path: &Path) -> Result<(), Error> {
        if self.access(client).can_read(path) {
            return Ok(());
        }
        let message = format!("no read access to {path}");
        Err(Error::new(ErrorCode::Forbidden, message))
    }

    fn write(&mut self, client: &Client, edit: Edit) -> Result<Write, Error> {
        self.database
            .check(&edit, &self.access(client))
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
        // These are being disconnected, so they need no more events. Their
        // `onDisconnect` writes stay until they are gone.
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

    fn state(&mut self, client: &Client) -> &mut State {
        self.clients.entry(client.number).or_insert_with(|| State {
            client: client.clone(),
            last_sub: 0,
            subs: BTreeMap::new(),
            on_disconnect: Vec::new(),
        })
    }

    fn subscribe(&mut self, client: &Client, path: Path) -> Result<Success<Data>, Error> {
        self.check_read(client, &path)?;
        let limit = self.limits.subscriptions;
        let state = self.state(client);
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

    fn on_disconnect(&mut self, client: &Client, edit: Edit) -> Result<Success<Data>, Error> {
        // The rest is checked when it runs, because the data can change.
        if !self.access(client).can_write(edit.path()) {
            return Err(forbidden(Forbidden(edit.path().clone())));
        }
        let limit = self.limits.on_disconnect;
        let writes = &mut self.state(client).on_disconnect;
        let others = writes.iter().filter(|old| old.path() != edit.path());
        if others.count() >= limit {
            let message = format!("a client can have {limit} onDisconnect writes at once");
            return Err(Error::new(ErrorCode::LimitReached, message));
        }
        writes.retain(|old| old.path() != edit.path());
        writes.push(edit);
        Ok(Success::Done {})
    }

    fn left(&mut self, client: u64) {
        let Some(mut state) = self.clients.remove(&client) else {
            return;
        };
        forget_subs(&mut self.watchers, client, &mut state);
        for edit in state.on_disconnect {
            match self.write(&state.client, edit) {
                Ok(write) => {
                    if let Some(change) = write.change {
                        self.publish(&change);
                    }
                }
                Err(error) => {
                    let code = error.code;
                    debug!(connection = client, ?code, "skipped an onDisconnect write");
                }
            }
        }
    }
}

fn forget_subs(watchers: &mut Watchers<Watcher>, client: u64, state: &mut State) {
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
        request(&removed, Command::Subscribe(Path::root()));
        request(&removed, Command::OnDisconnect(set("/late")));
        request(&other, Command::Write(set("/before")));
        let job = Job::Keys(keys(&new_entry));
        sender.try_send(job).ok().unwrap();
        request(&other, Command::Write(set("/after")));
        request(&removed, Command::Get(Path::root()));
        request(&removed, Command::Subscribe(Path::root()));
        request(&removed, Command::Write(set("/a")));
        request(&removed, Command::OnDisconnect(set("/a")));
        sender.try_send(Job::Left { client: 1 }).ok().unwrap();
        request(&other, Command::Get(Path::root()));
        drop(sender);
        run(jobs, keys(&(old_entry + &new_entry)), limits);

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
