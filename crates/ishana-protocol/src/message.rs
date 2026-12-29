use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::{Error, Refused};

/// A message from the server.
///
/// `V` is the type of the values inside. Clients read messages with plain JSON
/// values, which is the default. A server can use its own type, to send its
/// data without copying it first. That type must serialize to `null` where
/// there is no data.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Message<V = Value> {
    Reply(Reply<V>),
    Event(Event<V>),
}

/// The answer to one request.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply<V = Value> {
    /// The request's `id`, or `None` if the server could not read it.
    pub id: Option<u64>,
    pub result: Result<Success<V>, Error>,
}

/// What a successful reply holds. This depends on the operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
// When reading, the first form whose fields are all there is used, so forms
// with more fields come first.
#[serde(untagged)]
pub enum Success<V = Value> {
    /// For `subscribe`.
    Subscribed { sub: u64, rev: u64, value: V },
    /// For `get`.
    Read { rev: u64, value: V },
    /// For `set`, `update` and `delete`.
    Written { rev: u64 },
    /// For `auth`.
    Welcome { version: u64, time: u64 },
    /// For `ping`.
    Pong { time: u64 },
    /// For `unsubscribe` and `onDisconnect`.
    Done {},
}

/// A change to a subscribed value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event<V = Value> {
    pub sub: u64,
    #[serde(flatten)]
    pub change: Change<V>,
    pub rev: u64,
}

/// How to change the client's copy. Paths are relative to the subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Change<V = Value> {
    /// Replace the value at the path, or remove it if the new one is `null`.
    Put { path: String, value: V },
    /// Do the same for each of these children of the path. They are sent in
    /// the order given here. Reading does not keep the order, so sort the keys
    /// if it matters.
    Merge {
        path: String,
        #[serde(serialize_with = "write_entries", deserialize_with = "read_entries")]
        #[serde(bound(serialize = "V: Serialize", deserialize = "V: Deserialize<'de>"))]
        values: Vec<(String, V)>,
    },
}

impl Message {
    /// Reads a message from the server.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

impl<V> Reply<V> {
    pub fn success(id: u64, success: Success<V>) -> Self {
        Self {
            id: Some(id),
            result: Ok(success),
        }
    }

    pub fn error(id: u64, error: Error) -> Self {
        Self {
            id: Some(id),
            result: Err(error),
        }
    }
}

impl<V> From<Refused> for Reply<V> {
    fn from(refused: Refused) -> Self {
        Self {
            id: refused.id,
            result: Err(refused.error),
        }
    }
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = Map::deserialize(deserializer)?;
        let is_event = fields.contains_key("event");
        let message = Value::Object(fields);
        if is_event {
            Event::deserialize(message).map(Self::Event)
        } else {
            Reply::deserialize(message).map(Self::Reply)
        }
        .map_err(D::Error::custom)
    }
}

impl<V: Serialize> Serialize for Reply<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Fields<'a, V> {
            id: Option<u64>,
            ok: bool,
            #[serde(flatten)]
            success: Option<&'a Success<V>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            error: Option<&'a Error>,
        }
        Fields {
            id: self.id,
            ok: self.result.is_ok(),
            success: self.result.as_ref().ok(),
            error: self.result.as_ref().err(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Reply {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            // Without this, a missing `id` would be read as `null`.
            #[serde(deserialize_with = "Option::deserialize")]
            id: Option<u64>,
            ok: bool,
            error: Option<Error>,
            #[serde(flatten)]
            rest: Map<String, Value>,
        }
        let fields = Fields::deserialize(deserializer)?;
        let result = match (fields.ok, fields.error) {
            (true, _) => {
                Ok(Success::deserialize(Value::Object(fields.rest)).map_err(D::Error::custom)?)
            }
            (false, Some(error)) => Err(error),
            (false, None) => return Err(D::Error::missing_field("error")),
        };
        Ok(Self {
            id: fields.id,
            result,
        })
    }
}

fn write_entries<V: Serialize, S: Serializer>(
    entries: &[(String, V)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_map(entries.iter().map(|(key, value)| (key, value)))
}

fn read_entries<'de, V, D>(deserializer: D) -> Result<Vec<(String, V)>, D::Error>
where
    V: Deserialize<'de>,
    D: Deserializer<'de>,
{
    BTreeMap::deserialize(deserializer).map(|entries| entries.into_iter().collect())
}
