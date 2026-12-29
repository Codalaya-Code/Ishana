//! The values held in the tree.

use std::sync::Arc;

use imbl::OrdMap;
use serde::{Serialize, Serializer};
use serde_json::{Map, Number, Value};

use crate::number::{same_number, same_value};
use crate::path::{Key, KeyError, MAX_DEPTH, check_key};

/// The children of an object, in key order.
pub type Children = OrdMap<Key, Node>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValueError {
    #[error("the data cannot have more than {MAX_DEPTH} levels")]
    TooDeep,
    #[error(transparent)]
    Key(#[from] KeyError),
}

/// One value in the tree.
///
/// There is no null and no empty object: both mean "nothing here", so they are
/// never stored. Cloning is cheap at any size, because clones share their
/// contents until one of them changes.
#[derive(Debug, Clone)]
pub enum Node {
    Bool(bool),
    Number(Number),
    String(Arc<str>),
    /// An array is a single value, so its contents have no paths.
    Array(Arc<[Value]>),
    /// Always has at least one child.
    Object(Children),
}

impl Node {
    /// Checks a JSON value and turns it into a node.
    ///
    /// `depth` is the number of keys above the value. The result is `None` if
    /// the value holds no data, as with `null`, `{}` and `{"a": null}`.
    ///
    /// Where the value asks for the server time, the node holds a zero for now,
    /// and the place is added to `times`.
    pub(crate) fn from_json(
        value: Value,
        depth: usize,
        times: &mut Vec<Vec<Key>>,
    ) -> Result<Option<Self>, ValueError> {
        Self::convert(value, depth, &mut Vec::new(), times)
    }

    /// `keys` leads from the outermost value to this one.
    fn convert(
        value: Value,
        depth: usize,
        keys: &mut Vec<Key>,
        times: &mut Vec<Vec<Key>>,
    ) -> Result<Option<Self>, ValueError> {
        if depth > MAX_DEPTH {
            return Err(ValueError::TooDeep);
        }
        Ok(match value {
            Value::Null => None,
            Value::Bool(value) => Some(Self::Bool(value)),
            Value::Number(value) => Some(Self::Number(value)),
            Value::String(value) => Some(Self::String(value.into())),
            Value::Array(items) => {
                check_items(&items, depth + 1)?;
                Some(Self::Array(items.into()))
            }
            Value::Object(entries) if is_server_time(&entries) => {
                times.push(keys.clone());
                Some(Self::Number(0.into()))
            }
            Value::Object(entries) => {
                let mut children = Children::new();
                for (key, value) in entries {
                    let key = Key::new(&key)?;
                    keys.push(key.clone());
                    let child = Self::convert(value, depth + 1, keys, times)?;
                    keys.pop();
                    if let Some(child) = child {
                        children.insert(key, child);
                    }
                }
                (!children.is_empty()).then_some(Self::Object(children))
            }
        })
    }

    /// The value as plain JSON. This copies everything, so for sending a value
    /// to a client, serialize the node itself instead.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Bool(value) => Value::Bool(*value),
            Self::Number(value) => Value::Number(value.clone()),
            Self::String(value) => Value::String(value.to_string()),
            Self::Array(items) => Value::Array(items.to_vec()),
            Self::Object(children) => children
                .iter()
                .map(|(key, child)| (key.to_string(), child.to_json()))
                .collect(),
        }
    }

    /// The value at `keys` below this node. Arrays and plain values have
    /// nothing below them.
    pub fn get(&self, keys: &[Key]) -> Option<&Self> {
        keys.iter().try_fold(self, |node, key| match node {
            Self::Object(children) => children.get(key),
            _ => None,
        })
    }
}

/// Whether an object is the marker `{".sv": "timestamp"}`. It cannot be real
/// data, because keys cannot contain a dot.
fn is_server_time(entries: &Map<String, Value>) -> bool {
    entries.len() == 1 && entries.get(".sv").is_some_and(|kind| kind == "timestamp")
}

/// Checks the contents of an array, which are stored exactly as sent.
fn check_items(items: &[Value], depth: usize) -> Result<(), ValueError> {
    items.iter().try_for_each(|item| check_value(item, depth))
}

fn check_value(value: &Value, depth: usize) -> Result<(), ValueError> {
    if depth > MAX_DEPTH {
        return Err(ValueError::TooDeep);
    }
    match value {
        Value::Array(items) => check_items(items, depth + 1),
        Value::Object(entries) => entries.iter().try_for_each(|(key, value)| {
            check_key(key)?;
            check_value(value, depth + 1)
        }),
        _ => Ok(()),
    }
}

/// Two nodes are equal if they hold the same data. `1` equals `1.0`.
impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => same_number(a, b),
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same_value(a, b))
            }
            (Self::Object(a), Self::Object(b)) => {
                a.ptr_eq(b) || (a.len() == b.len() && a.iter().eq(b.iter()))
            }
            _ => false,
        }
    }
}

/// Writes children in key order, without building a second copy first.
impl Serialize for Node {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Bool(value) => serializer.serialize_bool(*value),
            Self::Number(value) => value.serialize(serializer),
            Self::String(value) => serializer.serialize_str(value),
            Self::Array(items) => items.serialize(serializer),
            Self::Object(children) => {
                serializer.collect_map(children.iter().map(|(key, child)| (key.as_str(), child)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn convert(value: Value, depth: usize) -> Result<Option<Node>, ValueError> {
        Node::from_json(value, depth, &mut Vec::new())
    }

    fn node(value: Value) -> Option<Node> {
        convert(value, 0).unwrap()
    }

    /// `levels` objects inside each other, with a value in the innermost one.
    fn nested(levels: usize, innermost: Value) -> Value {
        (0..levels).fold(innermost, |value, _| json!({ "k": value }))
    }

    #[test]
    fn nulls_and_empty_objects_are_nothing() {
        for value in [
            json!(null),
            json!({}),
            json!({ "a": { "b": null, "c": {} } }),
        ] {
            assert_eq!(node(value), None);
        }
        let mixed = json!({ "a": 1, "b": null, "c": { "d": {} } });
        assert_eq!(node(mixed).unwrap().to_json(), json!({ "a": 1 }));
    }

    #[test]
    fn arrays_are_kept_as_sent() {
        for value in [json!([]), json!([null, {}, [], { "a": null }, 1.0])] {
            assert_eq!(node(value.clone()).unwrap().to_json(), value);
        }
    }

    #[test]
    fn keys_are_checked_everywhere() {
        let error = ValueError::Key(KeyError::ForbiddenCharacter('.'));
        for value in [
            json!({ "a.b": 1 }),
            json!({ "a.b": null }),
            json!({ "a": { "a.b": 1 } }),
            json!([[{ "a.b": 1 }]]),
        ] {
            assert_eq!(convert(value, 0), Err(error.clone()));
        }
    }

    #[test]
    fn depth_is_checked_everywhere() {
        assert!(convert(nested(MAX_DEPTH, json!(1)), 0).is_ok());
        // An array's items are one level below the array.
        assert!(convert(nested(MAX_DEPTH - 1, json!([1])), 0).is_ok());
        assert!(convert(nested(MAX_DEPTH - 2, json!(1)), 2).is_ok());
        for (value, depth) in [
            (nested(MAX_DEPTH + 1, json!(1)), 0),
            (nested(MAX_DEPTH, json!([1])), 0),
            (nested(MAX_DEPTH - 1, json!(1)), 2),
        ] {
            assert_eq!(convert(value, depth), Err(ValueError::TooDeep));
        }
    }

    #[test]
    fn json_text_is_in_key_order() {
        let value = node(json!({ "b": 1, "10": 2, "9": 3, "a": { "z": [1, null], "y": "x" } }));
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            r#"{"9":3,"10":2,"a":{"y":"x","z":[1,null]},"b":1}"#
        );
    }
}
