//! The codes a server gives when it closes a WebSocket connection.

/// The server is shutting down.
pub const SHUTTING_DOWN: u16 = 1001;
/// The client sent a binary frame.
pub const BINARY_FRAME: u16 = 1003;
/// The client sent a message over the size limit.
pub const MESSAGE_TOO_LARGE: u16 = 1009;
/// `auth` was missing, late or refused, or the access key was removed.
pub const AUTH: u16 = 4001;
/// The server does not support the client's protocol version.
pub const UNSUPPORTED_VERSION: u16 = 4002;
/// The client read too slowly and its send queue filled up.
pub const TOO_SLOW: u16 = 4003;
/// The owner changed what the access key allows.
pub const ACCESS_CHANGED: u16 = 4004;
