//! Finding what to save after the data has changed.

use imbl::ordmap::DiffItem;

use crate::database::Snapshot;
use crate::node::Node;
use crate::path::{Key, Path};

impl Snapshot {
    /// Calls `each` for every plain value and array that is not the same in an
    /// `older` snapshot, with `None` if it is gone.
    ///
    /// Objects are never passed on, because they are nothing but the paths of
    /// what they hold. A saved copy can therefore be one flat list of paths and
    /// values.
    ///
    /// Parts that both snapshots share are skipped, so this takes about as long
    /// as the changes are large, and not as the data is.
    pub fn changes_since<E>(
        &self,
        older: &Self,
        mut each: impl FnMut(&Path, Option<&Node>) -> Result<(), E>,
    ) -> Result<(), E> {
        compare(older.root(), self.root(), &mut Path::root(), &mut each)
    }
}

fn compare<E>(
    old: Option<&Node>,
    new: Option<&Node>,
    path: &mut Path,
    each: &mut impl FnMut(&Path, Option<&Node>) -> Result<(), E>,
) -> Result<(), E> {
    if let (Some(Node::Object(old)), Some(Node::Object(new))) = (old, new) {
        for item in old.diff(new) {
            let (key, old, new) = match item {
                DiffItem::Add(key, new) => (key, None, Some(new)),
                DiffItem::Remove(key, old) => (key, Some(old), None),
                DiffItem::Update { old, new } => (new.0, Some(old.1), Some(new.1)),
            };
            below(path, key, |path| compare(old, new, path, each))?;
        }
        return Ok(());
    }
    // One of them is not an object, so this looks at no more than one value.
    if old == new {
        return Ok(());
    }
    match old {
        Some(Node::Object(children)) => {
            for (key, child) in children {
                below(path, key, |path| compare(Some(child), None, path, each))?;
            }
        }
        // A new plain value takes its place in the saved copy.
        Some(_) if matches!(new, None | Some(Node::Object(_))) => each(path, None)?,
        _ => {}
    }
    match new {
        Some(Node::Object(children)) => {
            for (key, child) in children {
                below(path, key, |path| compare(None, Some(child), path, each))?;
            }
        }
        Some(leaf) => each(path, Some(leaf))?,
        None => {}
    }
    Ok(())
}

fn below<T>(path: &mut Path, key: &Key, run: impl FnOnce(&mut Path) -> T) -> T {
    path.push(key.clone());
    let result = run(path);
    path.pop();
    result
}
