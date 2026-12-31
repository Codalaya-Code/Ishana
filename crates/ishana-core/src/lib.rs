//! The Ishana data engine: paths, the JSON tree, operations, subscription
//! matching and access checks.
//!
//! This crate holds no network or async code, so it can be tested without a
//! running server.
//!
//! ```
//! use ishana_core::{Database, Path};
//! use serde_json::json;
//!
//! let mut db = Database::new();
//! let user: Path = "/users/user_1".parse()?;
//! db.set(&user, json!({ "name": "John", "age": 25 }))?;
//!
//! let age: Path = "/users/user_1/age".parse()?;
//! let write = db.set(&age, json!(26))?;
//! assert_eq!(write.revision, 2);
//! assert_eq!(db.get(&age).unwrap().to_json(), json!(26));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod access;
mod database;
mod node;
mod number;
mod path;
mod save;
mod watch;

pub use access::{Access, Forbidden};
pub use database::{Change, ChangeKind, ChildChange, Database, Edit, Snapshot, Write, WriteError};
pub use node::{Children, Node, ValueError};
pub use path::{Key, KeyError, MAX_DEPTH, MAX_KEY_BYTES, Path, PathError};
pub use watch::{Update, Watchers};
