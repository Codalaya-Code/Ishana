//! Tests with a disk that loses power. It keeps everything that was synced, and
//! any part of what was not, in any order. It can also fail for a while.

use std::collections::BTreeMap;
use std::mem;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use ishana_protocol::OnDisconnect;
use redb::{BackendError, StorageBackend};
use serde_json::{Value, json};

use super::*;
use crate::engine::Command;

#[derive(Default)]
struct Disk {
    /// What the server sees.
    now: Vec<u8>,
    /// What is certain to be there after a power cut.
    safe: Vec<u8>,
    not_synced: Vec<Step>,
    steps: u64,
    /// The power fails at this step.
    cut_at: Option<u64>,
    /// For checking the test itself: says that it synced, but does not.
    lies: bool,
    /// The steps that fail, and what decides how.
    fails: Option<(Range<u64>, Random)>,
}

enum Step {
    Write(usize, Vec<u8>),
    Resize(usize),
}

impl Step {
    fn apply(&self, image: &mut Vec<u8>) {
        match self {
            Self::Resize(len) => image.resize(*len, 0),
            Self::Write(at, bytes) => {
                let end = at + bytes.len();
                image.resize(image.len().max(end), 0);
                image[*at..end].copy_from_slice(bytes);
            }
        }
    }
}

impl Disk {
    /// Like Linux: after a failed sync, what did not reach the disk is lost, but
    /// the server still sees it, and a later sync says that all is well.
    fn fail(&mut self) -> Result<(), BackendError> {
        let Some((steps, random)) = &mut self.fails else {
            return Ok(());
        };
        if !steps.contains(&self.steps) {
            return Ok(());
        }
        let percent = [0, 50, 100][random.below(3)];
        for step in mem::take(&mut self.not_synced) {
            if matches!(step, Step::Resize(_)) || random.below(100) < percent {
                step.apply(&mut self.safe);
            }
        }
        Err(io_error(io::ErrorKind::StorageFull))
    }
}

#[derive(Clone)]
struct Backend(Arc<Mutex<Disk>>);

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Backend")
    }
}

impl Backend {
    fn new(image: Vec<u8>, cut_at: Option<u64>, lies: bool) -> Self {
        Self(Arc::new(Mutex::new(Disk {
            now: image.clone(),
            safe: image,
            cut_at,
            lies,
            ..Disk::default()
        })))
    }

    fn disk(&self, step: bool) -> Result<MutexGuard<'_, Disk>, BackendError> {
        let mut disk = self.0.lock().unwrap();
        disk.steps += u64::from(step);
        if disk.cut_at.is_some_and(|cut_at| disk.steps >= cut_at) {
            return Err(BackendError::Io(io::Error::other("the power is off")));
        }
        if step {
            disk.fail()?;
        }
        Ok(disk)
    }

    fn step(&self, step: Step) -> Result<(), BackendError> {
        let mut disk = self.disk(true)?;
        step.apply(&mut disk.now);
        disk.not_synced.push(step);
        Ok(())
    }

    fn open(&self) -> Result<redb::Database, redb::DatabaseError> {
        let mut builder = Builder::new();
        builder.set_cache_size(1024 * 1024);
        builder.create_with_backend(self.clone())
    }

    fn opener(&self) -> Open {
        let backend = self.clone();
        Box::new(move || backend.open())
    }

    /// What is left after the power cut. Disks write in sectors of 512 bytes.
    fn after_cut(&self, random: &mut Random) -> Vec<u8> {
        let mut disk = self.0.lock().unwrap();
        let mut image = mem::take(&mut disk.safe);
        let percent = [0, 10, 50, 90, 100][random.below(5)];
        for step in mem::take(&mut disk.not_synced) {
            let Step::Write(at, bytes) = step else {
                if random.below(100) < percent {
                    step.apply(&mut image);
                }
                continue;
            };
            let mut from = 0;
            while from < bytes.len() {
                let sector_end = (at + from) / 512 * 512 + 512;
                let to = (sector_end - at).min(bytes.len());
                if random.below(100) < percent {
                    Step::Write(at + from, bytes[from..to].to_vec()).apply(&mut image);
                }
                from = to;
            }
        }
        image
    }
}

impl StorageBackend for Backend {
    fn len(&self) -> Result<u64, BackendError> {
        Ok(self.disk(false)?.now.len() as u64)
    }

    fn read(&self, at: u64, out: &mut [u8]) -> Result<(), BackendError> {
        let disk = self.disk(false)?;
        let at = at as usize;
        let bytes = disk.now.get(at..at + out.len());
        out.copy_from_slice(
            bytes
                .ok_or(io::ErrorKind::UnexpectedEof)
                .map_err(io_error)?,
        );
        Ok(())
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.step(Step::Resize(len as usize))
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), BackendError> {
        self.step(Step::Write(at as usize, bytes.to_vec()))
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        let mut disk = self.disk(true)?;
        if !disk.lies {
            let mut safe = mem::take(&mut disk.safe);
            for step in mem::take(&mut disk.not_synced) {
                step.apply(&mut safe);
            }
            disk.safe = safe;
        }
        Ok(())
    }
}

fn io_error(kind: io::ErrorKind) -> BackendError {
    BackendError::Io(kind.into())
}

/// Always gives the same numbers for the same seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        n ^ (n >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }
}

fn registered(path: &str, value: &Value) -> Arc<Registered> {
    let request =
        json!({ "id": 0, "op": "onDisconnect", "action": "set", "path": path, "value": value });
    Registered::from_text(None, &request.to_string()).unwrap()
}

/// Makes a few random writes, as the engine does between two saves.
fn change(database: &mut Database, on_disconnect: &mut OnDisconnects, random: &mut Random) {
    let count = [1, 5, 100][random.below(3)];
    for _ in 0..count {
        let (a, b, c) = (random.below(4), random.below(30), random.below(3));
        let long = "x".repeat(random.below(3000));
        let (path, value) = match random.below(12) {
            0 => (format!("/{a}/{b}"), json!(null)),
            1 => (format!("/{a}"), json!(random.below(3))),
            2 => (format!("/{a}/{b}"), json!([1.5, null, { "é": {} }])),
            3 => (format!("/{a}/{b}"), json!({ "0": 1, "1": { "z": long } })),
            _ => (format!("/{a}/{b}/{c}"), json!(random.next())),
        };
        // Refused if there is an array in the way.
        let _ = database.set(&path.parse().unwrap(), value);
    }
    database.advance_time(database.time() + 1);
    let place = (random.below(5) as u64, random.below(3) as u64);
    if random.below(2) == 0 {
        on_disconnect.insert(place, registered("/a", &json!(random.below(9))));
    } else {
        on_disconnect.remove(&place);
    }
}

fn state(database: &Database, on_disconnect: &OnDisconnects) -> State {
    State {
        data: database.snapshot(),
        time: database.time(),
        on_disconnect: on_disconnect.clone(),
    }
}

/// Everything in a state, in a form that can be compared exactly.
fn contents(state: &State) -> (u64, u64, String, BTreeMap<(u64, u64), String>) {
    let data = serde_json::to_string(&state.data.get(&Path::root())).unwrap();
    let writes = state.on_disconnect.iter();
    let writes = writes.map(|(place, write)| (*place, write.request.clone()));
    (state.data.revision(), state.time, data, writes.collect())
}

/// Cuts the power many times, and checks what is on the disk after each.
fn cut_power(cuts: usize, seed: u64, lies: bool) -> Result<(), String> {
    let mut random = Random(seed);
    let first = Backend::new(Vec::new(), None, false);
    create_tables(&first.open().unwrap()).unwrap();
    let mut image = first.0.lock().unwrap().now.clone();
    let mut last = State::default();

    for cut in 0..cuts {
        let steps = [5, 50, 1000][random.below(3)];
        let backend = Backend::new(image, Some(1 + random.below(steps) as u64), lies);
        // What was being saved when the power failed.
        let mut next = None;
        if let Ok((mut store, loaded)) = Store::load(backend.opener()) {
            let Loaded {
                mut database,
                mut on_disconnect,
            } = loaded;
            loop {
                if random.below(20) == 0 && store.compact().is_err() {
                    break;
                }
                change(&mut database, &mut on_disconnect, &mut random);
                let new = state(&database, &on_disconnect);
                if store.save(new.clone()).is_err() {
                    next = Some(new);
                    break;
                }
                last = new;
            }
        }

        let backend = Backend::new(backend.after_cut(&mut random), None, false);
        let failed = |error: &dyn std::fmt::Display| format!("cut {cut}: {error}");
        let opened = Store::load(backend.opener());
        let (store, loaded) = opened.map_err(|error| failed(&error))?;
        let found = state(&loaded.database, &loaded.on_disconnect);
        if contents(&found) != contents(&last) {
            if next.is_none_or(|next| contents(&found) != contents(&next)) {
                return Err(failed(&"this was never the state of the database"));
            }
            last = found;
        }
        drop(store);
        image = backend.0.lock().unwrap().now.clone();
    }
    Ok(())
}

/// Set `ISHANA_POWER_CUTS` to test for longer.
fn cuts() -> usize {
    let cuts = std::env::var("ISHANA_POWER_CUTS");
    cuts.map_or(50, |cuts| cuts.parse().unwrap())
}

#[test]
fn a_power_cut_loses_no_finished_save_and_leaves_no_half_of_one() {
    let runs: Vec<_> = (0..4)
        .map(|seed| std::thread::spawn(move || cut_power(cuts(), seed, false)))
        .collect();
    for (seed, run) in runs.into_iter().enumerate() {
        assert_eq!(run.join().unwrap(), Ok(()), "seed {seed}");
    }
}

/// Lets the disk fail for a while again and again. After each failure, saving goes
/// on, and then the power is cut. Returns how often a failed save was found to
/// have reached the disk, and how often not.
fn fail_disk(rounds: usize, seed: u64) -> [usize; 2] {
    let mut random = Random(seed);
    let backend = Backend::new(Vec::new(), None, false);
    create_tables(&backend.open().unwrap()).unwrap();
    let mut image = backend.0.lock().unwrap().now.clone();
    let mut reached = [0; 2];

    for round in 0..rounds {
        let backend = Backend::new(image, None, false);
        let (mut store, loaded) = Store::load(backend.opener()).unwrap();
        let (mut database, mut on_disconnect) = (loaded.database, loaded.on_disconnect);
        {
            let mut disk = backend.0.lock().unwrap();
            let start = disk.steps + 1 + random.below(60) as u64;
            let length = [1, 1, 3, 20][random.below(4)];
            disk.fails = Some((start..start + length, Random(random.next())));
        }
        // Everything that the disk may hold: the last finished save, and those
        // that failed since then.
        let mut possible = vec![state(&database, &on_disconnect)];
        let mut after = random.below(4);
        let mut failures = 0;
        while failures == 0 || after > 0 {
            // Often tried again without a newer state.
            if failures == 0 || random.below(2) == 0 {
                change(&mut database, &mut on_disconnect, &mut random);
            }
            let new = state(&database, &on_disconnect);
            let saves = store.saves;
            if store.unsure.is_some() && store.reopen().is_ok() {
                reached[usize::from(store.saves > saves)] += 1;
            }
            let saved = store.save(new.clone()).is_ok();
            if saved {
                possible = vec![new];
                after -= usize::from(failures > 0 && after > 0);
            } else {
                possible.push(new);
                failures += 1;
                // Sometimes the power fails before the disk works again.
                if random.below(10) == 0 {
                    break;
                }
            }
        }

        let backend = Backend::new(backend.after_cut(&mut random), None, false);
        let (_, loaded) = Store::load(backend.opener())
            .unwrap_or_else(|error| panic!("seed {seed}, round {round}: {error}"));
        let found = contents(&state(&loaded.database, &loaded.on_disconnect));
        let known = possible.iter().any(|state| contents(state) == found);
        assert!(
            known,
            "seed {seed}, round {round}: not a state that was saved"
        );
        image = backend.0.lock().unwrap().now.clone();
    }
    reached
}

#[test]
fn nothing_is_lost_when_the_disk_fails_for_a_while() {
    let runs: Vec<_> = (0..4)
        .map(|seed| std::thread::spawn(move || fail_disk(cuts(), seed)))
        .collect();
    let mut reached = [0; 2];
    for run in runs {
        let [not, yes] = run.join().unwrap();
        reached = [reached[0] + not, reached[1] + yes];
    }
    // Both ways to go on have to be tested.
    println!("reached the disk: {}, did not: {}", reached[1], reached[0]);
    assert!(reached.iter().all(|times| *times > 0), "{reached:?}");
}

/// Without this, the power test could pass because it notices nothing.
#[test]
fn the_power_test_notices_a_disk_that_does_not_sync() {
    assert!(cut_power(50, 0, true).is_err());
}

#[test]
fn only_files_with_much_unused_space_are_compacted() {
    const MB: u64 = 1_000_000;
    for (file, data, expected) in [
        (0, 0, false),
        // Every new file has some unused space.
        (2 * MB, 0, false),
        (46 * MB, 36 * MB, false),
        (136 * MB, 36 * MB, true),
        (65 * MB, 4 * MB, true),
    ] {
        assert_eq!(is_wasteful(file, data), expected, "{file} {data}");
    }
}

#[test]
fn files_that_cannot_be_read_are_refused() {
    let open = |change: &dyn Fn(&redb::WriteTransaction)| {
        let backend = Backend::new(Vec::new(), None, false);
        let database = backend.open().unwrap();
        create_tables(&database).unwrap();
        let write = database.begin_write().unwrap();
        change(&write);
        write.commit().unwrap();
        drop(database);
        Store::load(backend.opener()).map(|_| ())
    };
    assert!(open(&|_| ()).is_ok());
    let newer = open(&|write| {
        let mut about = write.open_table(ABOUT).unwrap();
        about.insert("format", FORMAT + 1).unwrap();
    });
    assert!(matches!(newer, Err(StoreError::Newer)));
    for (path, value) in [("/a", "secret"), ("a", "1"), ("/a.b", "1")] {
        let error = open(&|write| {
            let mut values = write.open_table(VALUES).unwrap();
            values.insert(path, value).unwrap();
        });
        let error = error.unwrap_err();
        assert!(matches!(error, StoreError::Damaged(_)));
        assert!(!error.to_string().contains("secret"));
    }
    for (key, request) in [
        ("", "{}"),
        ("sha256:1", ""),
        ("", r#"{"id":1,"op":"ping"}"#),
    ] {
        let error = open(&|write| {
            let mut writes = write.open_table(ON_DISCONNECT).unwrap();
            writes.insert((1, 1), (key, request)).unwrap();
        });
        assert!(matches!(error, Err(StoreError::Damaged(_))));
    }
}

#[test]
fn saved_requests_mean_the_same_when_they_are_read_again() {
    let marker = ishana_protocol::server_time();
    let values = json!({ "online": false, "seen": marker });
    for action in [
        OnDisconnect::Set {
            path: "/a".into(),
            value: marker.clone(),
        },
        OnDisconnect::Update {
            path: "/a/b".into(),
            values: values.as_object().unwrap().clone(),
        },
        OnDisconnect::Delete { path: "/".into() },
    ] {
        let operation = ishana_protocol::Operation::OnDisconnect(action);
        let command = crate::connection::command(operation).unwrap().unwrap();
        let Command::OnDisconnect(mut new) = command else {
            panic!("expected an onDisconnect write");
        };
        let key = Some(KeyHash::of("key"));
        new.key = key;
        let new = Arc::new(*new);
        assert_eq!(Registered::from_text(key, &new.request), Some(new));
    }
}
