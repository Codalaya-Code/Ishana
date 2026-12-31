//! Runs random operations on the database and on a much simpler model, and
//! checks that the two always agree.
//!
//! The model has no tree. It is a flat map from full paths to plain values and
//! arrays, so it is unlikely to share a mistake with the real engine.

use std::collections::{BTreeMap, BTreeSet};

use ishana_core::{ChangeKind, Database, Node, Path, Update, Watchers, Write, WriteError};
use proptest::collection::{btree_map, vec};
use proptest::option;
use proptest::prelude::*;
use serde_json::{Map, Value, json};

type Keys = Vec<String>;

#[derive(Debug, Clone)]
enum Operation {
    Set(Keys, Value),
    Update(Keys, Map<String, Value>),
    Delete(Keys),
}

#[derive(Debug, Clone, Default)]
struct Model {
    leaves: BTreeMap<Keys, Value>,
}

/// The write was refused because of an array.
#[derive(Debug, PartialEq)]
struct Refused;

impl Model {
    /// Applies an operation and says whether it changed anything.
    fn apply(&mut self, operation: &Operation) -> Result<bool, Refused> {
        let mut next = self.clone();
        match operation {
            Operation::Set(keys, value) => next.set(keys, value)?,
            Operation::Delete(keys) => next.set(keys, &Value::Null)?,
            Operation::Update(keys, values) => {
                if next.leaves.get(keys).is_some_and(Value::is_array) {
                    return Err(Refused);
                }
                // Check the path even when there is nothing to update.
                next.check(keys)?;
                for (key, value) in values {
                    next.set(&child(keys, key), value)?;
                }
            }
        }
        let changed = next.leaves != self.leaves;
        *self = next;
        Ok(changed)
    }

    fn check(&self, keys: &[String]) -> Result<(), Refused> {
        let inside_array =
            (0..keys.len()).any(|len| self.leaves.get(&keys[..len]).is_some_and(Value::is_array));
        if inside_array { Err(Refused) } else { Ok(()) }
    }

    fn set(&mut self, keys: &[String], value: &Value) -> Result<(), Refused> {
        self.check(keys)?;
        let mut new = BTreeMap::new();
        flatten(keys.to_vec(), value, &mut new);
        self.leaves.retain(|leaf, _| !leaf.starts_with(keys));
        if !new.is_empty() {
            // Any plain value above the new data has to make way for it.
            self.leaves.retain(|leaf, _| !keys.starts_with(leaf));
        }
        self.leaves.extend(new);
        Ok(())
    }

    fn get(&self, keys: &[String]) -> Value {
        let mut result = Value::Null;
        for (leaf, value) in &self.leaves {
            if let Some(rest) = leaf.strip_prefix(keys) {
                put(&mut result, rest, value.clone());
            }
        }
        result
    }
}

fn child(keys: &[String], key: &str) -> Keys {
    keys.iter().cloned().chain([key.to_string()]).collect()
}

fn flatten(keys: Keys, value: &Value, leaves: &mut BTreeMap<Keys, Value>) {
    match value {
        Value::Null => {}
        Value::Object(entries) => {
            for (key, value) in entries {
                flatten(child(&keys, key), value, leaves);
            }
        }
        leaf => {
            leaves.insert(keys, leaf.clone());
        }
    }
}

/// Puts a value into plain JSON, as a client would with its own copy. It knows
/// nothing about empty parents, and fails if a plain value is in the way.
fn put(slot: &mut Value, keys: &[String], value: Value) {
    let Some((last, parents)) = keys.split_last() else {
        *slot = value;
        return;
    };
    let mut parent = slot;
    for key in parents.iter().map(Some).chain([None]) {
        if parent.is_null() {
            *parent = json!({});
        }
        let Some(key) = key else { break };
        let entries = parent.as_object_mut().expect("a plain value is in the way");
        parent = entries.entry(key.clone()).or_insert(Value::Null);
    }
    let entries = parent.as_object_mut().expect("a plain value is in the way");
    if value.is_null() {
        entries.remove(last);
    } else {
        entries.insert(last.clone(), value);
    }
}

// The choices are few and small, so that operations often meet each other.

fn key() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["a", "b", "1", "2", "10"]).prop_map(String::from)
}

fn keys() -> impl Strategy<Value = Keys> {
    vec(key(), 0..4)
}

fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        1 => Just(Value::Null),
        1 => any::<bool>().prop_map(Value::from),
        3 => (0..3).prop_map(Value::from),
        1 => prop::sample::select(vec!["", "x"]).prop_map(Value::from),
        1 => prop::sample::select(vec![json!([]), json!([1]), json!([null, { "a": {} }])]),
    ];
    leaf.prop_recursive(3, 12, 3, |inner| {
        btree_map(key(), inner, 0..4).prop_map(|entries| entries.into_iter().collect())
    })
}

fn operation() -> impl Strategy<Value = Operation> {
    prop_oneof![
        3 => (keys(), value()).prop_map(|(keys, value)| Operation::Set(keys, value)),
        3 => (keys(), btree_map(key(), value(), 0..4))
            .prop_map(|(keys, values)| Operation::Update(keys, values.into_iter().collect())),
        2 => keys().prop_map(Operation::Delete),
    ]
}

fn path(keys: &[String]) -> Path {
    format!("/{}", keys.join("/")).parse().unwrap()
}

fn json(node: Option<&Node>) -> Value {
    node.map_or(Value::Null, Node::to_json)
}

fn apply(db: &mut Database, operation: &Operation) -> Result<Write, WriteError> {
    match operation {
        Operation::Set(keys, value) => db.set(&path(keys), value.clone()),
        Operation::Update(keys, values) => db.update(&path(keys), values.clone()),
        Operation::Delete(keys) => db.delete(&path(keys)),
    }
}

/// Applies a reported change to a client's copy of the data.
fn follow(copy: &mut Value, write: &Write) {
    let Some(change) = &write.change else { return };
    let at: Keys = change.path.keys().iter().map(|k| k.to_string()).collect();
    match &change.kind {
        ChangeKind::Put { new, .. } => put(copy, &at, json(new.as_ref())),
        ChangeKind::Merge(children) => {
            for child in children {
                let at = self::child(&at, child.key.as_str());
                put(copy, &at, json(child.new.as_ref()));
            }
        }
    }
}

/// Brings a watcher's copy up to date, as a client does.
fn follow_update(copy: &mut Value, update: &Update) {
    let texts = |path: &Path| -> Keys { path.keys().iter().map(|k| k.to_string()).collect() };
    match update {
        Update::Put { path, value } => put(copy, &texts(path), json(value.as_ref())),
        Update::Merge { path, values } => {
            for (key, value) in values {
                put(
                    copy,
                    &child(&texts(path), key.as_str()),
                    json(value.as_ref()),
                );
            }
        }
    }
}

/// Checks each reported value against the data before and after the write.
fn check_change(write: &Write, before: &Model, after: &Model) -> Result<(), TestCaseError> {
    let Some(change) = &write.change else {
        return Ok(());
    };
    let at: Keys = change.path.keys().iter().map(|k| k.to_string()).collect();
    let values: Vec<_> = match &change.kind {
        ChangeKind::Put { old, new } => vec![(at, old, new)],
        ChangeKind::Merge(children) => {
            prop_assert!(children.is_sorted_by(|a, b| a.key < b.key));
            children
                .iter()
                .map(|c| {
                    let at = child(&at, c.key.as_str());
                    (at, &c.old, &c.new)
                })
                .collect()
        }
    };
    prop_assert!(!values.is_empty());
    for (at, old, new) in values {
        prop_assert_ne!(old, new);
        prop_assert_eq!(json(old.as_ref()), before.get(&at));
        prop_assert_eq!(json(new.as_ref()), after.get(&at));
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn the_database_matches_the_model(
        operations in vec(operation(), 1..40),
        reads in vec(keys(), 5),
    ) {
        let mut db = Database::new();
        let mut model = Model::default();
        let mut copy = Value::Null;
        let mut snapshots = Vec::new();

        for operation in &operations {
            let before = model.clone();
            let expected = model.apply(operation);
            let revision = db.revision();

            match apply(&mut db, operation) {
                Ok(write) => {
                    prop_assert_eq!(expected, Ok(write.change.is_some()));
                    let step = u64::from(write.change.is_some());
                    prop_assert_eq!(write.revision, revision + step);
                    check_change(&write, &before, &model)?;
                    follow(&mut copy, &write);
                }
                Err(error) => {
                    prop_assert!(matches!(error, WriteError::Array(_)));
                    prop_assert_eq!(expected, Err(Refused));
                }
            }

            let data = model.get(&[]);
            prop_assert_eq!(json(db.get(&Path::root())), data.clone());
            prop_assert_eq!(&copy, &data);
            for keys in &reads {
                prop_assert_eq!(json(db.get(&path(keys))), model.get(keys));
            }
            snapshots.push((db.snapshot(), db.revision(), data));
        }

        for (snapshot, revision, data) in snapshots {
            prop_assert_eq!(snapshot.revision(), revision);
            prop_assert_eq!(json(snapshot.get(&Path::root())), data);
        }
    }

    #[test]
    fn every_watcher_has_the_right_copy(
        operations in vec((operation(), option::of(keys()), option::of(0..20_usize)), 1..60),
    ) {
        let mut db = Database::new();
        let mut model = Model::default();
        let mut watchers = Watchers::new();
        // The path and the copy of each watcher.
        let mut copies: BTreeMap<usize, (Keys, Value)> = BTreeMap::new();

        for (n, (operation, start, stop)) in operations.iter().enumerate() {
            if let Some(keys) = start {
                watchers.add(&path(keys), n);
                copies.insert(n, (keys.clone(), model.get(keys)));
            }
            if let Some((keys, _)) = stop.and_then(|n| copies.remove(&n)) {
                watchers.remove(&path(&keys), &stop.unwrap());
            }

            let _ = model.apply(operation);
            let Ok(write) = apply(&mut db, operation) else { continue };
            let mut told = BTreeSet::new();
            if let Some(change) = &write.change {
                watchers.updates(change, |who, update| {
                    for n in who {
                        assert!(told.insert(*n), "told twice about one write");
                        let (_, copy) = copies.get_mut(n).expect("told after stopping");
                        let before = copy.clone();
                        follow_update(copy, &update);
                        assert_ne!(&before, copy, "told about nothing");
                    }
                });
            }
            for (keys, copy) in copies.values() {
                prop_assert_eq!(copy, &model.get(keys));
            }
        }

        for (n, (keys, _)) in copies {
            watchers.remove(&path(&keys), &n);
        }
        prop_assert!(watchers.is_empty());
    }

    /// Saves only what `changes_since` reports, now and then, as a server does.
    #[test]
    fn a_saved_copy_is_always_complete(
        operations in vec((operation(), any::<bool>()), 1..40),
    ) {
        let mut db = Database::new();
        let mut model = Model::default();
        let mut last = db.snapshot();
        let mut saved: BTreeMap<String, String> = BTreeMap::new();

        for (operation, save) in &operations {
            let _ = model.apply(operation);
            let _ = apply(&mut db, operation);
            if !save {
                continue;
            }
            let now = db.snapshot();
            let mut told = BTreeSet::new();
            now.changes_since(&last, |path, value| {
                prop_assert!(told.insert(path.to_string()), "told twice about {path}");
                match value {
                    Some(value) => {
                        prop_assert!(!matches!(value, Node::Object(_)));
                        let text = serde_json::to_string(value).unwrap();
                        prop_assert_ne!(saved.insert(path.to_string(), text.clone()), Some(text));
                    }
                    None => prop_assert!(saved.remove(&path.to_string()).is_some()),
                }
                Ok(())
            })?;
            last = now;

            let expected: BTreeMap<String, String> = model
                .leaves
                .iter()
                .map(|(keys, value)| (path(keys).to_string(), value.to_string()))
                .collect();
            prop_assert_eq!(&saved, &expected);

            let mut loaded = Database::new();
            for (path, text) in &saved {
                let value = serde_json::from_str(text).unwrap();
                loaded.set(&path.parse().unwrap(), value).unwrap();
            }
            prop_assert_eq!(loaded.get(&Path::root()), db.get(&Path::root()));
        }
    }

    #[test]
    fn children_are_always_in_key_order(names in vec("-?[0-9a-c]{1,3}", 1..40)) {
        let mut db = Database::new();
        for name in &names {
            db.set(&path(std::slice::from_ref(name)), json!(true)).unwrap();
        }
        let Some(Node::Object(children)) = db.get(&Path::root()) else {
            panic!("expected an object");
        };
        let actual: Vec<String> = children.keys().map(|key| key.to_string()).collect();

        let unique: BTreeSet<String> = names.into_iter().collect();
        let (mut numbers, texts): (Vec<_>, Vec<_>) =
            unique.into_iter().partition(|name| name.parse::<i32>().is_ok());
        numbers.sort_by_key(|name| (name.parse::<i32>().unwrap(), name.len()));
        prop_assert_eq!(actual, [numbers, texts].concat());
    }
}
