//! What someone is allowed to read and write.

use crate::path::Path;

/// The paths that someone can read and write. Everything else is refused.
///
/// A path covers everything below it, so `/` covers the whole database. Being
/// allowed to write does not include being allowed to read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Access {
    read: Vec<Path>,
    write: Vec<Path>,
}

/// The write is not allowed, because it would change the value at this path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no write access to {0}")]
pub struct Forbidden(pub Path);

impl Access {
    pub fn new(read: Vec<Path>, write: Vec<Path>) -> Self {
        let sorted = |mut paths: Vec<Path>| {
            paths.sort();
            paths.dedup();
            paths
        };
        // The order says nothing, so it should not make two of them different.
        Self {
            read: sorted(read),
            write: sorted(write),
        }
    }

    /// Access to the whole database.
    pub fn full() -> Self {
        Self::new(vec![Path::root()], vec![Path::root()])
    }

    /// Whether everything at a path can be read. A path that is only partly
    /// allowed is refused.
    pub fn can_read(&self, path: &Path) -> bool {
        covers(&self.read, path)
    }

    /// Whether everything at a path can be written.
    pub fn can_write(&self, path: &Path) -> bool {
        covers(&self.write, path)
    }
}

/// Compares whole keys, so `/users` does not cover `/users_private`.
fn covers(allowed: &[Path], path: &Path) -> bool {
    allowed
        .iter()
        .any(|allowed| path.keys().starts_with(allowed.keys()))
}
