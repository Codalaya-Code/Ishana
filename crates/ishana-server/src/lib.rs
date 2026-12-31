//! The Ishana server: WebSocket connections, the engine, configuration
//! and logs.
//!
//! Each client has a connection task that reads and checks its messages. Valid
//! requests go through one queue to the engine thread, the only one that changes
//! the data. The engine puts each answer in the client's send queue, which a
//! second task empties into the connection. Most reads need no engine: the
//! connection answers them itself, between two batches of changes.
//!
//! A saver thread asks the engine for a snapshot ten times a second, and writes
//! what changed to disk.

mod client;
mod config;
mod connection;
mod demo;
mod engine;
mod keys;
mod saving;
mod server;
mod store;

pub use config::{Config, ConfigError, Limits, LogFormat, LogLevel, Logs};
pub use keys::{Keys, new_key};
pub use server::{KeyControl, ModeChanged, Server, ServerError, StartError, Timings};
pub use store::StoreError;
