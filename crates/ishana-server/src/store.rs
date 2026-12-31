//! The saved copy of the data on disk.
//!
//! Memory stays the live copy. The file is read once, when the server starts,
//! and after that it only gets what changed.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path as FilePath, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use imbl::ordmap::DiffItem;
use ishana_core::{Database, Node, Path, Snapshot};
use redb::{Builder, CompactionMode, ReadableDatabase, ReadableTable, TableDefinition};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use crate::engine::{Job, OnDisconnects, Registered};
use crate::keys::KeyHash;
use crate::saving::{Problem, Saving};

/// How long the saver waits after each save, so that many writes share one.
const PAUSE: Duration = Duration::from_millis(100);

/// How long the saver waits before it tries a failed save again. With much data
/// a try takes a while, so then it waits longer.
const RETRY: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(60));

/// The data is in memory already, so the storage needs no large cache.
const CACHE_BYTES: usize = 64 * 1024 * 1024;

/// A file is not worth compacting for less unused space than this.
const SMALLEST_GAIN: u64 = 16 * 1024 * 1024;

/// Goes up when older servers can no longer read the file.
const FORMAT: u64 = 1;

/// Every plain value and array as JSON, under its path.
const VALUES: TableDefinition<&str, &str> = TableDefinition::new("values");
/// The client, a number that gives the order, the hash of the client's key if
/// it had one, and the request as the client could have sent it.
const ON_DISCONNECT: TableDefinition<(u64, u64), (&str, &str)> =
    TableDefinition::new("on_disconnect");
const ABOUT: TableDefinition<&str, u64> = TableDefinition::new("about");

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot use the data folder {}: {error}", folder.display())]
    Folder { folder: PathBuf, error: io::Error },
    #[error("another server is already using the data folder {}", .0.display())]
    InUse(PathBuf),
    #[error("the data was saved by a newer version of Ishana, so this version cannot read it")]
    Newer,
    #[error("the saved data is damaged: {0}")]
    Damaged(String),
    #[error("the storage failed: {0}")]
    Storage(Box<redb::Error>),
}

impl<E: Into<redb::Error>> From<E> for StoreError {
    fn from(error: E) -> Self {
        match error.into() {
            redb::Error::Corrupted(reason) => Self::Damaged(reason),
            error => Self::Storage(Box::new(error)),
        }
    }
}

/// Everything that has to survive a restart, at one moment.
#[derive(Clone, Default)]
pub(crate) struct State {
    pub data: Snapshot,
    /// The server time, which must not go back after a restart.
    pub time: u64,
    pub on_disconnect: OnDisconnects,
}

/// What the engine goes on with after a start.
#[derive(Default)]
pub(crate) struct Loaded {
    pub database: Database,
    /// Writes of clients that were connected when the server ended without
    /// saying goodbye to them.
    pub on_disconnect: OnDisconnects,
}

/// Opens the file, the first time and after each failure.
type Open = Box<dyn Fn() -> Result<redb::Database, redb::DatabaseError> + Send>;

pub(crate) struct Store {
    open: Open,
    /// `None` after a failure. The storage refuses all work then, until the file
    /// is opened again.
    database: Option<redb::Database>,
    /// What the file holds.
    saved: State,
    /// How many saves the file has had.
    saves: u64,
    /// What the last save would have written, if it failed. It may have reached
    /// the file anyway.
    unsure: Option<State>,
    /// The size of all paths and values when the file was opened.
    loaded_bytes: u64,
    /// Keeps other servers out of the folder.
    _lock: Option<File>,
}

impl Store {
    /// Opens the data in a folder, and makes both if they do not exist.
    pub fn open(folder: &FilePath) -> Result<(Self, Loaded), StoreError> {
        let failed = |error| StoreError::Folder {
            folder: folder.into(),
            error,
        };
        create_folder(folder).map_err(failed)?;
        let lock = File::create(folder.join("lock")).map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StoreError::InUse(folder.into())),
            Err(TryLockError::Error(error)) => return Err(failed(error)),
        }

        let file = folder.join("data.redb");
        if !file.try_exists().map_err(failed)? {
            // If the power fails while the file is being made, it may be
            // unusable. It gets its real name only once it is complete.
            let unfinished = folder.join("data.redb.new");
            match fs::remove_file(&unfinished) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
                _ => {}
            }
            let database = Builder::new().create(&unfinished)?;
            create_tables(&database)?;
            drop(database);
            finish_file(&unfinished, &file, folder).map_err(failed)?;
        }
        let path = file.clone();
        let open = move || {
            Builder::new()
                .set_cache_size(CACHE_BYTES)
                // Finds damage now, instead of failing in the middle of the work.
                .set_check_integrity_on_open(true)
                .open(&path)
        };
        let size = || fs::metadata(&file).map(|file| file.len()).map_err(failed);
        let (mut store, loaded) = Self::load(Box::new(open))?;
        let before = size()?;
        if is_wasteful(before, store.loaded_bytes) {
            info!("making the data file smaller, which can take a moment");
            match store.compact() {
                Ok(()) => info!(
                    "it went from {} to {} MB",
                    megabytes(before),
                    megabytes(size()?)
                ),
                Err(error) => {
                    // This happens if there is no space left to move things. It
                    // harms no data.
                    warn!("the data file stays as it is: {error}");
                    store.reopen()?;
                }
            }
        }
        store._lock = Some(lock);
        Ok((store, loaded))
    }

    /// Gives unused space in the file back. The file is as safe during this as
    /// during a save.
    fn compact(&mut self) -> Result<(), StoreError> {
        if let Some(mut database) = self.database.take() {
            database.compact(CompactionMode::Maximum)?;
            self.database = Some(database);
        }
        Ok(())
    }

    fn load(open: Open) -> Result<(Self, Loaded), StoreError> {
        let database = open()?;
        let saves = saves(&database)?;
        let read = database.begin_read()?;
        let about = read.open_table(ABOUT)?;
        let number = |name: &str| -> Result<u64, StoreError> {
            let number = about.get(name)?.map(|number| number.value());
            number.ok_or_else(|| StoreError::Damaged(format!("it has no {name}")))
        };
        if number("format")? != FORMAT {
            return Err(StoreError::Newer);
        }

        let mut data = Database::new();
        let mut loaded_bytes = 0;
        for entry in read.open_table(VALUES)?.iter()? {
            let (path, value) = entry?;
            let path = path.value();
            loaded_bytes += (path.len() + value.value().len()) as u64;
            // The value may be private, so it stays out of the error.
            let damaged = || StoreError::Damaged(format!("the value at {path} is not valid"));
            let value = serde_json::from_str(value.value()).map_err(|_| damaged())?;
            let path: Path = path.parse().map_err(|_| damaged())?;
            data.set(&path, value).map_err(|_| damaged())?;
        }
        data.resume(number("revision")?, number("time")?);

        let mut on_disconnect = OnDisconnects::new();
        for entry in read.open_table(ON_DISCONNECT)?.iter()? {
            let (place, write) = entry?;
            let (key, request) = write.value();
            let damaged = || StoreError::Damaged("an onDisconnect write is not valid".into());
            let key = match key {
                "" => None,
                hash => Some(KeyHash::parse(hash).ok_or_else(damaged)?),
            };
            let write = Registered::from_text(key, request).ok_or_else(damaged)?;
            on_disconnect.insert(place.value(), write);
        }
        drop((about, read));

        let saved = State {
            data: data.snapshot(),
            time: data.time(),
            on_disconnect: on_disconnect.clone(),
        };
        let store = Self {
            open,
            database: Some(database),
            saved,
            saves,
            unsure: None,
            loaded_bytes,
            _lock: None,
        };
        let loaded = Loaded {
            database: data,
            on_disconnect,
        };
        Ok((store, loaded))
    }

    /// Opens the file again if something failed, and finds out what it holds.
    fn reopen(&mut self) -> Result<(), StoreError> {
        if self.database.is_some() {
            return Ok(());
        }
        let database = (self.open)()?;
        let saves = saves(&database)?;
        if saves != self.saves {
            // The last save did reach the file, although it failed.
            let state = self.unsure.take().filter(|_| saves == self.saves + 1);
            let changed = || StoreError::Damaged("another program has changed it".into());
            self.saved = state.ok_or_else(changed)?;
            self.saves = saves;
        }
        self.unsure = None;
        self.database = Some(database);
        Ok(())
    }

    /// Saves everything that changed since the last time, or nothing at all.
    /// After a failure, this can be tried again with the same state or a newer
    /// one.
    pub fn save(&mut self, state: State) -> Result<(), StoreError> {
        self.reopen()?;
        if state.data.revision() == self.saved.data.revision()
            && state.on_disconnect.ptr_eq(&self.saved.on_disconnect)
        {
            return Ok(());
        }
        let result = self.write(&state);
        if result.is_ok() {
            self.saved = state;
            self.saves += 1;
        } else {
            self.database = None;
            self.unsure = Some(state);
        }
        result
    }

    fn write(&self, state: &State) -> Result<(), StoreError> {
        let database = self.database.as_ref().ok_or(redb::Error::DatabaseClosed)?;
        let mut write = database.begin_write()?;
        write.set_two_phase_commit(true);
        {
            let mut values = write.open_table(VALUES)?;
            let save = |path: &Path, value: Option<&Node>| -> Result<(), StoreError> {
                let path = path.to_string();
                match value {
                    Some(value) => {
                        let text = serde_json::to_string(value)
                            .expect("a value can always be written as JSON");
                        values.insert(path.as_str(), text.as_str())?;
                    }
                    None => {
                        values.remove(path.as_str())?;
                    }
                }
                Ok(())
            };
            state.data.changes_since(&self.saved.data, save)?;

            let mut writes = write.open_table(ON_DISCONNECT)?;
            for change in self.saved.on_disconnect.diff(&state.on_disconnect) {
                match change {
                    DiffItem::Add(place, new)
                    | DiffItem::Update {
                        new: (place, new), ..
                    } => {
                        let key = new.key.map_or(String::new(), |key| key.to_string());
                        writes.insert(*place, (key.as_str(), &*new.request))?;
                    }
                    DiffItem::Remove(place, _) => {
                        writes.remove(*place)?;
                    }
                }
            }

            let mut about = write.open_table(ABOUT)?;
            about.insert("revision", state.data.revision())?;
            about.insert("time", state.time)?;
            about.insert("saves", self.saves + 1)?;
        }
        write.commit()?;
        Ok(())
    }
}

fn saves(database: &redb::Database) -> Result<u64, StoreError> {
    let about = database.begin_read()?.open_table(ABOUT)?;
    let saves = about.get("saves")?;
    // A new file has none yet.
    Ok(saves.map_or(0, |saves| saves.value()))
}

/// Whether much of the file is unused. Some always is, and gets used by later
/// saves, so compacting at every start would only cost time.
fn is_wasteful(file_bytes: u64, data_bytes: u64) -> bool {
    file_bytes > 2 * data_bytes + SMALLEST_GAIN
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

/// Only the server's own user can look inside a folder that it makes.
fn create_folder(folder: &FilePath) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

fn create_tables(database: &redb::Database) -> Result<(), StoreError> {
    let write = database.begin_write()?;
    write.open_table(VALUES)?;
    write.open_table(ON_DISCONNECT)?;
    {
        let mut about = write.open_table(ABOUT)?;
        about.insert("format", FORMAT)?;
        about.insert("revision", 0)?;
        about.insert("time", 0)?;
    }
    write.commit()?;
    Ok(())
}

/// Gives a complete file its real name, and makes sure that this lasts.
fn finish_file(unfinished: &FilePath, file: &FilePath, folder: &FilePath) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(unfinished, fs::Permissions::from_mode(0o600))?;
    }
    File::options().write(true).open(unfinished)?.sync_all()?;
    fs::rename(unfinished, file)?;
    // Windows cannot open folders like this, and does not need it.
    #[cfg(unix)]
    File::open(folder)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

/// Saves what the engine sends, and asks it for more after each pause. Ends
/// after the last state, which the engine sends by itself.
///
/// If a save fails, it tries again until that works. Only a failure at the end is
/// returned, because then the last changes are lost.
pub(crate) fn run(
    mut store: Store,
    jobs: &mpsc::WeakSender<Job>,
    states: &Receiver<State>,
    saving: &Saving,
) -> Result<(), StoreError> {
    // The state that could not be saved, and when to try again.
    let mut failed: Option<(State, Duration)> = None;
    loop {
        let pause = failed.as_ref().map_or(PAUSE, |(_, wait)| *wait);
        let state = match (states.recv_timeout(pause), failed.take()) {
            // This one was on its way when the save failed.
            (Ok(state), Some((_, wait))) => {
                failed = Some((state, wait));
                continue;
            }
            (Ok(state), None) | (Err(RecvTimeoutError::Timeout), Some((state, _))) => state,
            (Err(RecvTimeoutError::Timeout), None) => {
                // Without a sender, the engine is about to end.
                if let Some(jobs) = jobs.upgrade() {
                    let _ = jobs.blocking_send(Job::Save);
                }
                continue;
            }
            (Err(RecvTimeoutError::Disconnected), None) => return Ok(()),
            (Err(RecvTimeoutError::Disconnected), Some((state, _))) => return store.save(state),
        };
        let start = Instant::now();
        saving.begin();
        let result = store.save(state.clone());
        let before = saving.problem();
        saving.end(result.is_ok());
        match result {
            Ok(()) if before.is_some() => info!("saving works again, so writes are accepted"),
            Ok(()) => {}
            Err(error) => {
                if before == Some(Problem::Failing) {
                    debug!("still cannot save: {error}");
                } else {
                    error!("cannot save, so writes are refused until it works again: {error}");
                }
                let wait = (start.elapsed() * 10).clamp(RETRY.0, RETRY.1);
                failed = Some((state, wait));
            }
        }
    }
}

#[cfg(test)]
mod tests;
