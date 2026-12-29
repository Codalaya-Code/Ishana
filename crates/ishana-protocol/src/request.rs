use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::{Error, ErrorCode, MAX_ID, VERSION};

/// A message from a client.
///
/// Clients serialize it with `serde`. Servers read it with [`Request::parse`],
/// which gives the right error for each kind of mistake.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub operation: Operation,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Operation {
    Auth {
        version: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    Get {
        path: String,
    },
    Set {
        path: String,
        value: Value,
    },
    Update {
        path: String,
        values: Map<String, Value>,
    },
    Delete {
        path: String,
    },
    Subscribe {
        path: String,
    },
    Unsubscribe {
        sub: u64,
    },
    OnDisconnect(OnDisconnect),
    Ping,
}

/// What to do when the connection ends.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum OnDisconnect {
    Set {
        path: String,
        value: Value,
    },
    Update {
        path: String,
        values: Map<String, Value>,
    },
    Delete {
        path: String,
    },
    /// Removes the write registered at this path.
    Cancel {
        path: String,
    },
}

/// The value to write where the server should store its own clock.
pub fn server_time() -> Value {
    json!({ ".sv": "timestamp" })
}

/// A message that is not a valid request. Turn it into a
/// [`Reply`](crate::Reply) to answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The request's `id`, if it could be read.
    pub id: Option<u64>,
    pub error: Error,
}

impl Request {
    /// Reads a request. Fields it does not know are ignored, because newer
    /// clients may send them.
    pub fn parse(text: &str) -> Result<Self, Refused> {
        let refuse = |id, error| Refused { id, error };
        let message = serde_json::from_str(text)
            .map_err(|_| refuse(None, bad("the message is not a JSON object")))?;
        let mut fields = Fields(message);
        let id = fields.id().map_err(|error| refuse(None, error))?;
        let operation = Operation::read(&mut fields).map_err(|error| refuse(Some(id), error))?;
        Ok(Self { id, operation })
    }
}

impl Operation {
    fn read(fields: &mut Fields) -> Result<Self, Error> {
        Ok(match fields.text("op")?.as_str() {
            "auth" => {
                let version = fields.whole_number("version")?;
                // Another version may give `key` another form, so leave it
                // alone. The server can then answer with the right error.
                let key = if version == VERSION && fields.has("key") {
                    Some(fields.text("key")?)
                } else {
                    None
                };
                Self::Auth { version, key }
            }
            "get" => Self::Get {
                path: fields.text("path")?,
            },
            "set" => Self::Set {
                path: fields.text("path")?,
                value: fields.take("value")?,
            },
            "update" => Self::Update {
                path: fields.text("path")?,
                values: fields.object("values")?,
            },
            "delete" => Self::Delete {
                path: fields.text("path")?,
            },
            "subscribe" => Self::Subscribe {
                path: fields.text("path")?,
            },
            "unsubscribe" => Self::Unsubscribe {
                sub: fields.whole_number("sub")?,
            },
            "onDisconnect" => Self::OnDisconnect(OnDisconnect::read(fields)?),
            "ping" => Self::Ping,
            _ => {
                let message = "the server does not know this operation";
                return Err(Error::new(ErrorCode::UnknownOp, message));
            }
        })
    }
}

impl OnDisconnect {
    fn read(fields: &mut Fields) -> Result<Self, Error> {
        let action = fields.text("action")?;
        let path = fields.text("path")?;
        Ok(match action.as_str() {
            "set" => Self::Set {
                path,
                value: fields.take("value")?,
            },
            "update" => Self::Update {
                path,
                values: fields.object("values")?,
            },
            "delete" => Self::Delete { path },
            "cancel" => Self::Cancel { path },
            _ => {
                return Err(bad(
                    "\"action\" must be \"set\", \"update\", \"delete\" or \"cancel\"",
                ));
            }
        })
    }
}

/// The fields of a message, taken out one by one so that values are not copied.
struct Fields(Map<String, Value>);

impl Fields {
    fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn take(&mut self, name: &str) -> Result<Value, Error> {
        self.0
            .remove(name)
            .ok_or_else(|| bad(format!("\"{name}\" is missing")))
    }

    fn id(&mut self) -> Result<u64, Error> {
        let id = self.whole_number("id")?;
        if id > MAX_ID {
            return Err(bad(format!("\"id\" cannot be more than {MAX_ID}")));
        }
        Ok(id)
    }

    fn whole_number(&mut self, name: &str) -> Result<u64, Error> {
        self.take(name)?
            .as_u64()
            .ok_or_else(|| bad(format!("\"{name}\" must be a whole number, 0 or more")))
    }

    fn text(&mut self, name: &str) -> Result<String, Error> {
        match self.take(name)? {
            Value::String(text) => Ok(text),
            _ => Err(bad(format!("\"{name}\" must be text"))),
        }
    }

    fn object(&mut self, name: &str) -> Result<Map<String, Value>, Error> {
        match self.take(name)? {
            Value::Object(object) => Ok(object),
            _ => Err(bad(format!("\"{name}\" must be an object"))),
        }
    }
}

fn bad(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::BadRequest, message)
}
