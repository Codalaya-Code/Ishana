//! The database: one tree, and the operations that read and change it.

use std::mem;

use serde_json::{Map, Value};

use crate::access::{Access, Forbidden};
use crate::node::{Children, Node, ValueError};
use crate::path::{Key, Path};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriteError {
    #[error(transparent)]
    Value(#[from] ValueError),
    #[error("{0} is an array, so it can only be replaced as a whole")]
    Array(Path),
}

/// A write whose values are checked and converted, ready to be applied.
///
/// Converting a large value takes time, so a server can do it here, before the
/// write reaches the one place that owns the database.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    path: Path,
    kind: EditKind,
    /// Where the server time goes.
    times: Vec<Time>,
}

/// A place for the server time in an [`Edit`].
#[derive(Debug, Clone, PartialEq)]
struct Time {
    /// The position in [`EditKind::Update`], or 0 for [`EditKind::Set`].
    index: usize,
    /// Leads from that value to the place.
    keys: Vec<Key>,
}

#[derive(Debug, Clone, PartialEq)]
enum EditKind {
    /// `None` deletes.
    Set(Option<Node>),
    Update(Vec<(Key, Option<Node>)>),
}

impl Edit {
    /// See [`Database::set`].
    pub fn set(path: Path, value: Value) -> Result<Self, ValueError> {
        let mut found = Vec::new();
        let node = Node::from_json(value, path.keys().len(), &mut found)?;
        let times = found.into_iter().map(|keys| Time { index: 0, keys });
        Ok(Self {
            path,
            kind: EditKind::Set(node),
            times: times.collect(),
        })
    }

    /// See [`Database::update`].
    pub fn update(path: Path, values: Map<String, Value>) -> Result<Self, ValueError> {
        let depth = path.keys().len() + 1;
        let mut updates = Vec::with_capacity(values.len());
        let mut times = Vec::new();
        for (index, (key, value)) in values.into_iter().enumerate() {
            let mut found = Vec::new();
            let node = Node::from_json(value, depth, &mut found)?;
            updates.push((Key::new(&key)?, node));
            times.extend(found.into_iter().map(|keys| Time { index, keys }));
        }
        Ok(Self {
            path,
            kind: EditKind::Update(updates),
            times,
        })
    }

    /// See [`Database::delete`].
    pub fn delete(path: Path) -> Self {
        Self {
            path,
            kind: EditKind::Set(None),
            times: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn only_deletes(&self) -> bool {
        match &self.kind {
            EditKind::Set(node) => node.is_none(),
            EditKind::Update(updates) => updates.iter().all(|(_, node)| node.is_none()),
        }
    }

    /// Puts the time in every place that asks for it.
    fn fill_times(&mut self, now: u64) {
        for Time { index, keys } in self.times.drain(..) {
            let node = match &mut self.kind {
                EditKind::Set(node) => node,
                EditKind::Update(updates) => &mut updates[index].1,
            };
            insert(node, &keys, Node::Number(now.into()));
        }
    }
}

/// The result of a write that was accepted.
#[derive(Debug, Clone, PartialEq)]
pub struct Write {
    /// The database's revision after the write.
    pub revision: u64,
    /// What changed, or `None` if the data was already as requested.
    pub change: Option<Change>,
}

/// What one write changed.
///
/// `path` is the highest place where a value was replaced as a whole. It can be
/// above the path that was written:
///
/// - Writing `/a/b` when `/a` is `5` replaces `/a`.
/// - Deleting `/a/b` when it is the only child of `/a` removes `/a`.
///
/// Someone with a copy of the old data can therefore apply the change without
/// knowing those rules.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: Path,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChangeKind {
    /// The value at the path was added, replaced or removed.
    Put {
        old: Option<Node>,
        new: Option<Node>,
    },
    /// Some direct children of the path changed. Holds only those, in the
    /// order of their keys.
    Merge(Vec<ChildChange>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChildChange {
    pub key: Key,
    pub old: Option<Node>,
    pub new: Option<Node>,
}

/// The data at one revision. Later writes to the database do not affect it,
/// and taking one costs almost nothing.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    root: Option<Node>,
    revision: u64,
}

impl Snapshot {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The value at a path, or `None` if there is nothing there. That includes
    /// any path inside an array.
    pub fn get(&self, path: &Path) -> Option<&Node> {
        self.root.as_ref()?.get(path.keys())
    }

    pub(crate) fn root(&self) -> Option<&Node> {
        self.root.as_ref()
    }
}

/// One JSON tree held in memory.
#[derive(Debug, Default)]
pub struct Database {
    current: Snapshot,
    /// The server time, in milliseconds since 1970-01-01 UTC.
    time: u64,
}

/// What is already in the tree on the way to a path.
enum Target<'a> {
    /// The path can be reached. Holds its value, if there is one.
    Free(Option<&'a Node>),
    /// The first this many keys lead to a plain value.
    BelowPlainValue(usize),
}

impl Database {
    pub fn new() -> Self {
        Self::default()
    }

    /// Goes on from the revision and the time of a saved database, after its
    /// values have been set again.
    pub fn resume(&mut self, revision: u64, time: u64) {
        self.current.revision = revision;
        self.time = time;
    }

    /// The number of writes so far that changed something.
    pub fn revision(&self) -> u64 {
        self.current.revision
    }

    /// See [`Snapshot::get`].
    pub fn get(&self, path: &Path) -> Option<&Node> {
        self.current.get(path)
    }

    pub fn snapshot(&self) -> Snapshot {
        self.current.clone()
    }

    /// Replaces the value at a path. Setting `null` deletes it.
    pub fn set(&mut self, path: &Path, value: Value) -> Result<Write, WriteError> {
        self.apply(Edit::set(path.clone(), value)?)
    }

    /// Sets several direct children of a path in one step and leaves its other
    /// children alone. A child set to `null` is deleted.
    pub fn update(&mut self, path: &Path, values: Map<String, Value>) -> Result<Write, WriteError> {
        self.apply(Edit::update(path.clone(), values)?)
    }

    /// The server time that was last set.
    pub fn time(&self) -> u64 {
        self.time
    }

    /// Sets the time to write where a value asks for the server time. It never
    /// goes back: an earlier time than the last one is ignored.
    pub fn advance_time(&mut self, now: u64) {
        self.time = self.time.max(now);
    }

    /// Checks that a write changes nothing outside what `access` allows.
    ///
    /// Write access to the path is not always enough. Writing `/a/b` when `/a`
    /// is `5` replaces `/a`, so that needs access to `/a` as well.
    pub fn check(&self, edit: &Edit, access: &Access) -> Result<(), Forbidden> {
        if !access.can_write(&edit.path) {
            return Err(Forbidden(edit.path.clone()));
        }
        if let Ok(Target::BelowPlainValue(len)) = self.target(&edit.path) {
            let above = edit.path.first(len);
            if !edit.only_deletes() && !access.can_write(&above) {
                return Err(Forbidden(above));
            }
        }
        Ok(())
    }

    /// Makes a write whose values are already checked. It does not ask who is
    /// writing: see [`Database::check`].
    pub fn apply(&mut self, mut edit: Edit) -> Result<Write, WriteError> {
        edit.fill_times(self.time);
        match edit.kind {
            EditKind::Set(Some(node)) => self.set_node(&edit.path, node),
            EditKind::Set(None) => self.delete(&edit.path),
            EditKind::Update(updates) => self.update_nodes(&edit.path, updates),
        }
    }

    fn update_nodes(
        &mut self,
        path: &Path,
        mut updates: Vec<(Key, Option<Node>)>,
    ) -> Result<Write, WriteError> {
        let existing = match self.target(path)? {
            Target::Free(Some(Node::Array(_))) => return Err(WriteError::Array(path.clone())),
            Target::Free(Some(Node::Object(children))) => children,
            _ => {
                let children: Children = updates
                    .into_iter()
                    .filter_map(|(key, new)| Some((key, new?)))
                    .collect();
                if children.is_empty() {
                    return Ok(self.unchanged());
                }
                return self.set_node(path, Node::Object(children));
            }
        };

        updates.retain(|(key, new)| existing.get(key) != new.as_ref());
        if updates.is_empty() {
            return Ok(self.unchanged());
        }
        // Every update left here changes something, so a `None` removes a child.
        if updates.len() == existing.len()
            && updates
                .iter()
                .all(|(key, new)| new.is_none() && existing.contains_key(key))
        {
            return self.delete(path);
        }

        updates.sort_by(|(a, _), (b, _)| a.cmp(b));
        let changes = updates
            .into_iter()
            .map(|(key, new)| {
                let keys = [path.keys(), std::slice::from_ref(&key)].concat();
                let old = match &new {
                    Some(node) => insert(&mut self.current.root, &keys, node.clone()),
                    None => remove(&mut self.current.root, &keys),
                };
                ChildChange { key, old, new }
            })
            .collect();
        Ok(self.changed(path.clone(), ChangeKind::Merge(changes)))
    }

    /// Deletes the value at a path, and any parents this leaves empty.
    pub fn delete(&mut self, path: &Path) -> Result<Write, WriteError> {
        let Target::Free(Some(_)) = self.target(path)? else {
            return Ok(self.unchanged());
        };
        // Parents that hold nothing else go too, so find the highest of them.
        let mut top = 0;
        let mut node = self.current.root.as_ref();
        for (index, key) in path.keys().iter().enumerate() {
            let Some(Node::Object(children)) = node else {
                break;
            };
            if children.len() > 1 {
                top = index + 1;
            }
            node = children.get(key);
        }
        let path = path.first(top);
        let old = remove(&mut self.current.root, path.keys());
        Ok(self.changed(path, ChangeKind::Put { old, new: None }))
    }

    fn set_node(&mut self, path: &Path, node: Node) -> Result<Write, WriteError> {
        let (path, node) = match self.target(path)? {
            Target::Free(Some(old)) if *old == node => return Ok(self.unchanged()),
            Target::Free(_) => (path.clone(), node),
            Target::BelowPlainValue(len) => (path.first(len), wrap(&path.keys()[len..], node)),
        };
        let old = insert(&mut self.current.root, path.keys(), node.clone());
        let new = Some(node);
        Ok(self.changed(path, ChangeKind::Put { old, new }))
    }

    /// Finds what a write to `path` would meet. Fails if the path goes inside
    /// an array.
    fn target(&self, path: &Path) -> Result<Target<'_>, WriteError> {
        let mut node = self.current.root.as_ref();
        for (index, key) in path.keys().iter().enumerate() {
            node = match node {
                None => return Ok(Target::Free(None)),
                Some(Node::Object(children)) => children.get(key),
                Some(Node::Array(_)) => return Err(WriteError::Array(path.first(index))),
                Some(_) => return Ok(Target::BelowPlainValue(index)),
            };
        }
        Ok(Target::Free(node))
    }

    fn unchanged(&self) -> Write {
        Write {
            revision: self.current.revision,
            change: None,
        }
    }

    fn changed(&mut self, path: Path, kind: ChangeKind) -> Write {
        self.current.revision += 1;
        Write {
            revision: self.current.revision,
            change: Some(Change { path, kind }),
        }
    }
}

/// Puts a value at `keys`, adds any missing parents, and returns the value it
/// replaced.
fn insert(slot: &mut Option<Node>, keys: &[Key], new: Node) -> Option<Node> {
    match slot {
        Some(node) => insert_below(node, keys, new),
        None => {
            *slot = Some(wrap(keys, new));
            None
        }
    }
}

fn insert_below(node: &mut Node, keys: &[Key], new: Node) -> Option<Node> {
    match (node, keys) {
        (Node::Object(children), [key]) => children.insert(key.clone(), new),
        (Node::Object(children), [key, rest @ ..]) => match children.get_mut(key) {
            Some(child) => insert_below(child, rest, new),
            None => {
                children.insert(key.clone(), wrap(rest, new));
                None
            }
        },
        (node, keys) => Some(mem::replace(node, wrap(keys, new))),
    }
}

/// Removes the value at `keys` and returns it. The caller makes sure that its
/// parent has other children.
fn remove(slot: &mut Option<Node>, keys: &[Key]) -> Option<Node> {
    let Some((last, parents)) = keys.split_last() else {
        return slot.take();
    };
    let parent = parents
        .iter()
        .try_fold(slot.as_mut()?, |node, key| match node {
            Node::Object(children) => children.get_mut(key),
            _ => None,
        })?;
    match parent {
        Node::Object(children) => children.remove(last),
        _ => None,
    }
}

/// Puts a value inside new objects, one for each key.
fn wrap(keys: &[Key], node: Node) -> Node {
    keys.iter().rev().fold(node, |node, key| {
        Node::Object(Children::unit(key.clone(), node))
    })
}
