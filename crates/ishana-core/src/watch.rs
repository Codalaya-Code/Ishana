//! Working out who has to hear about a change.

use std::collections::{BTreeMap, BTreeSet};

use crate::database::{Change, ChangeKind};
use crate::node::Node;
use crate::path::{Key, Path};

/// Who watches which path. `W` identifies a watcher.
///
/// This is a tree of the same shape as the data, so a change only meets the
/// watchers on its path, above it and below it.
#[derive(Debug)]
pub struct Watchers<W> {
    root: Branch<W>,
}

#[derive(Debug)]
struct Branch<W> {
    here: BTreeSet<W>,
    below: BTreeMap<Key, Branch<W>>,
}

/// How to bring a copy of a watched value up to date.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// Replace the value at this path, or remove it if there is no new one.
    /// The path is relative to the watched one.
    Put { path: Path, value: Option<Node> },
    /// Do the same for each of these children of the path.
    Merge {
        path: Path,
        values: Vec<(Key, Option<Node>)>,
    },
}

impl<W> Default for Branch<W> {
    fn default() -> Self {
        Self {
            here: BTreeSet::new(),
            below: BTreeMap::new(),
        }
    }
}

impl<W> Default for Watchers<W> {
    fn default() -> Self {
        Self {
            root: Branch::default(),
        }
    }
}

impl<W: Ord> Watchers<W> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_empty()
    }

    pub fn add(&mut self, path: &Path, watcher: W) {
        let branch = path.keys().iter().fold(&mut self.root, |branch, key| {
            branch.below.entry(key.clone()).or_default()
        });
        branch.here.insert(watcher);
    }

    pub fn remove(&mut self, path: &Path, watcher: &W) {
        self.root.remove(path.keys(), watcher);
    }

    /// Calls `send` once for each watched path whose value changed, with
    /// everyone who watches it.
    pub fn updates(&self, change: &Change, mut send: impl FnMut(&BTreeSet<W>, Update)) {
        let keys = change.path.keys();
        let mut branch = &self.root;
        for (depth, key) in keys.iter().enumerate() {
            branch.tell(&mut send, || change.seen_from(depth));
            match branch.below.get(key) {
                Some(next) => branch = next,
                None => return,
            }
        }
        branch.tell(&mut send, || change.seen_from(keys.len()));

        match &change.kind {
            ChangeKind::Put { old, new } => {
                branch.compare_below(old.as_ref(), new.as_ref(), &mut send);
            }
            ChangeKind::Merge(children) => {
                for child in children {
                    if let Some(branch) = branch.below.get(&child.key) {
                        branch.compare(child.old.as_ref(), child.new.as_ref(), &mut send);
                    }
                }
            }
        }
    }
}

impl<W: Ord> Branch<W> {
    fn is_empty(&self) -> bool {
        self.here.is_empty() && self.below.is_empty()
    }

    fn remove(&mut self, keys: &[Key], watcher: &W) {
        let Some((key, rest)) = keys.split_first() else {
            self.here.remove(watcher);
            return;
        };
        if let Some(branch) = self.below.get_mut(key) {
            branch.remove(rest, watcher);
            if branch.is_empty() {
                self.below.remove(key);
            }
        }
    }

    fn tell(&self, send: &mut impl FnMut(&BTreeSet<W>, Update), update: impl FnOnce() -> Update) {
        if !self.here.is_empty() {
            send(&self.here, update());
        }
    }

    /// Tells the watchers here and below, if their values differ.
    fn compare(
        &self,
        old: Option<&Node>,
        new: Option<&Node>,
        send: &mut impl FnMut(&BTreeSet<W>, Update),
    ) {
        if old == new {
            return;
        }
        self.tell(send, || Update::Put {
            path: Path::root(),
            value: new.cloned(),
        });
        self.compare_below(old, new, send);
    }

    fn compare_below(
        &self,
        old: Option<&Node>,
        new: Option<&Node>,
        send: &mut impl FnMut(&BTreeSet<W>, Update),
    ) {
        for (key, branch) in &self.below {
            let key = std::slice::from_ref(key);
            let old = old.and_then(|node| node.get(key));
            let new = new.and_then(|node| node.get(key));
            branch.compare(old, new, send);
        }
    }
}

impl Change {
    /// This change, for someone who watches the first `depth` keys of its path.
    fn seen_from(&self, depth: usize) -> Update {
        let path = self.path.after(depth);
        match &self.kind {
            ChangeKind::Put { new, .. } => Update::Put {
                path,
                value: new.clone(),
            },
            ChangeKind::Merge(children) => Update::Merge {
                path,
                values: children
                    .iter()
                    .map(|child| (child.key.clone(), child.new.clone()))
                    .collect(),
            },
        }
    }
}
