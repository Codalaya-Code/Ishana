//! Message types and error codes for the Ishana realtime protocol, for
//! clients and servers.
//!
//! The protocol itself is described in `docs/protocol.md`. This crate covers
//! the form of the messages. Rules about the data, such as which keys are
//! allowed, are up to the server.
//!
//! A server reads requests and writes replies and events:
//!
//! ```
//! use ishana_protocol::{Operation, Reply, Request, Success};
//!
//! let request = Request::parse(r#"{"id":2,"op":"get","path":"/users"}"#).unwrap();
//! assert_eq!(request.operation, Operation::Get { path: "/users".into() });
//!
//! let reply = Reply::success(request.id, Success::Read { rev: 41, value: "John" });
//! assert_eq!(
//!     serde_json::to_string(&reply)?,
//!     r#"{"id":2,"ok":true,"rev":41,"value":"John"}"#
//! );
//! # Ok::<(), serde_json::Error>(())
//! ```

pub mod close;
mod error;
mod message;
mod request;

pub use error::{Error, ErrorCode};
pub use message::{Change, Event, Message, Reply, Success};
pub use request::{OnDisconnect, Operation, Refused, Request, server_time};

/// The protocol version that this crate implements.
pub const VERSION: u64 = 1;

/// The largest `id` a request can have. JavaScript cannot hold every whole
/// number above it.
pub const MAX_ID: u64 = (1 << 53) - 1;
