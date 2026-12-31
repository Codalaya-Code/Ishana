use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{VERSION, close};

/// Why a request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorCode {
    /// Not a JSON object, or a field is missing or has the wrong type.
    BadRequest,
    /// The server does not know this operation.
    UnknownOp,
    /// The path breaks the rules for paths or keys.
    InvalidPath,
    /// The value has a bad key, is too deep, or has a server time marker in
    /// the wrong place.
    InvalidValue,
    /// The write goes inside an array.
    InsideArray,
    /// The access key does not allow this.
    Forbidden,
    /// There is no subscription with this `sub`.
    UnknownSubscription,
    /// The value to be returned is over the size limit.
    TooLarge,
    /// Too many subscriptions or `onDisconnect` writes.
    LimitReached,
    /// The write would take the database over its size limit.
    StorageFull,
    /// The server cannot save changes at the moment, so it accepts none.
    CannotSave,
    /// The first message was not a valid `auth`.
    AuthRequired,
    /// The access key is not valid.
    AuthFailed,
    /// The server does not support this protocol version.
    UnsupportedVersion,
    /// Something went wrong in the server. Codes that this version of the
    /// crate does not know are also read as this one.
    #[serde(other)]
    Internal,
}

impl ErrorCode {
    /// The code to close the connection with after this error, or `None` if
    /// the connection stays open.
    pub fn close_code(self) -> Option<u16> {
        match self {
            Self::AuthRequired | Self::AuthFailed => Some(close::AUTH),
            Self::UnsupportedVersion => Some(close::UNSUPPORTED_VERSION),
            _ => None,
        }
    }
}

/// The `error` part of a reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Error {
    pub code: ErrorCode,
    /// An explanation for people. The text can change, so programs should use
    /// the code.
    pub message: String,
    /// The versions the server supports, with
    /// [`ErrorCode::UnsupportedVersion`] only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<Vec<u64>>,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            versions: None,
        }
    }

    pub fn unsupported_version() -> Self {
        Self {
            versions: Some(vec![VERSION]),
            ..Self::new(
                ErrorCode::UnsupportedVersion,
                format!("this server supports protocol version {VERSION}"),
            )
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
