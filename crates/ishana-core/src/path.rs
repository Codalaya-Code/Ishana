//! Keys and paths, with the same limits and key order as Firebase.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

/// The longest key allowed, in bytes of UTF-8.
pub const MAX_KEY_BYTES: usize = 768;

/// The most keys a path can have. Values nested inside other values count too.
pub const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("a key cannot be empty")]
    Empty,
    #[error("a key cannot be longer than {MAX_KEY_BYTES} bytes")]
    TooLong,
    #[error("a key cannot contain {0:?}")]
    ForbiddenCharacter(char),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("a path must start with \"/\"")]
    MissingSlash,
    #[error("a path cannot have more than {MAX_DEPTH} levels")]
    TooDeep,
    #[error(transparent)]
    Key(#[from] KeyError),
}

/// The name of one child in the tree.
///
/// Keys sort as in Firebase: whole numbers that fit in 32 bits come first, in
/// number order, then all other keys as text.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Key {
    text: Arc<str>,
    /// Worked out once, because keys are compared on every lookup.
    number: Option<i32>,
}

impl Key {
    pub fn new(text: &str) -> Result<Self, KeyError> {
        check_key(text)?;
        Ok(Self {
            text: text.into(),
            number: whole_number(text),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// Checks a key without storing it.
pub(crate) fn check_key(text: &str) -> Result<(), KeyError> {
    if text.is_empty() {
        return Err(KeyError::Empty);
    }
    if text.len() > MAX_KEY_BYTES {
        return Err(KeyError::TooLong);
    }
    let forbidden =
        |c: char| matches!(c, '.' | '$' | '#' | '[' | ']' | '/') || c.is_ascii_control();
    match text.chars().find(|&c| forbidden(c)) {
        Some(c) => Err(KeyError::ForbiddenCharacter(c)),
        None => Ok(()),
    }
}

/// Reads keys such as `7`, `-7` and `007` as numbers, as Firebase does.
fn whole_number(text: &str) -> Option<i32> {
    // `parse` would also accept a leading "+", which Firebase treats as text.
    if text.starts_with('+') {
        return None;
    }
    text.parse().ok()
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.number, other.number) {
            (Some(a), Some(b)) => a
                .cmp(&b)
                // "7" sorts before "07". The text settles "-0" against "00".
                .then_with(|| self.text.len().cmp(&other.text.len()))
                .then_with(|| self.text.cmp(&other.text)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => self.text.cmp(&other.text),
        }
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.text, f)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl FromStr for Key {
    type Err = KeyError;

    fn from_str(text: &str) -> Result<Self, KeyError> {
        Self::new(text)
    }
}

/// A place in the tree, such as `/users/user_1`. The root is `/`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Path {
    keys: Vec<Key>,
}

impl Path {
    pub fn root() -> Self {
        Self::default()
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    pub fn is_root(&self) -> bool {
        self.keys.is_empty()
    }

    pub(crate) fn push(&mut self, key: Key) {
        self.keys.push(key);
    }

    pub(crate) fn pop(&mut self) {
        self.keys.pop();
    }

    /// The path made of the first `len` keys.
    pub(crate) fn first(&self, len: usize) -> Self {
        Self {
            keys: self.keys[..len].to_vec(),
        }
    }

    /// The path without its first `len` keys.
    pub(crate) fn after(&self, len: usize) -> Self {
        Self {
            keys: self.keys[len..].to_vec(),
        }
    }
}

impl FromStr for Path {
    type Err = PathError;

    fn from_str(text: &str) -> Result<Self, PathError> {
        let rest = text.strip_prefix('/').ok_or(PathError::MissingSlash)?;
        if rest.is_empty() {
            return Ok(Self::root());
        }
        // Stop at the first key over the limit, however long the text is.
        if rest.split('/').nth(MAX_DEPTH).is_some() {
            return Err(PathError::TooDeep);
        }
        let keys = rest.split('/').map(Key::new).collect::<Result<_, _>>()?;
        Ok(Self { keys })
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.keys.is_empty() {
            return f.write_str("/");
        }
        self.keys.iter().try_for_each(|key| write!(f, "/{key}"))
    }
}

impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{self}\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_parsed_and_printed() {
        assert!("/".parse::<Path>().unwrap().is_root());
        for text in ["/", "/users", "/users/user_1/name", "/a b/é/😀"] {
            assert_eq!(text.parse::<Path>().unwrap().to_string(), text);
        }
    }

    #[test]
    fn bad_paths_are_refused() {
        let parse = |text: &str| text.parse::<Path>().unwrap_err();
        assert_eq!(parse(""), PathError::MissingSlash);
        assert_eq!(parse("users"), PathError::MissingSlash);
        for text in ["//", "/users/", "/users//name"] {
            assert_eq!(parse(text), PathError::Key(KeyError::Empty));
        }
        for c in ['.', '$', '#', '[', ']', '\n', '\0', '\u{7f}'] {
            let error = PathError::Key(KeyError::ForbiddenCharacter(c));
            assert_eq!(parse(&format!("/a{c}b")), error);
        }
    }

    #[test]
    fn limits_are_exact() {
        assert!(Key::new(&"k".repeat(MAX_KEY_BYTES)).is_ok());
        assert_eq!(
            Key::new(&"k".repeat(MAX_KEY_BYTES + 1)),
            Err(KeyError::TooLong)
        );
        // The limit is in bytes, and "é" takes two.
        assert!(Key::new(&"é".repeat(MAX_KEY_BYTES / 2)).is_ok());
        assert_eq!(
            Key::new(&"é".repeat(MAX_KEY_BYTES / 2 + 1)),
            Err(KeyError::TooLong)
        );

        assert!("/k".repeat(MAX_DEPTH).parse::<Path>().is_ok());
        assert_eq!(
            "/k".repeat(MAX_DEPTH + 1).parse::<Path>(),
            Err(PathError::TooDeep)
        );
    }

    #[test]
    fn keys_sort_as_in_firebase() {
        let sorted = [
            "-2147483648",
            "-5",
            "0",
            "-0",
            "00",
            "1",
            "2",
            "02",
            "10",
            "0000000000000010",
            "2147483647",
            // Everything from here on sorts as text.
            "+1",
            "-",
            "-2147483649",
            "10a",
            "2147483648",
            "9999999999",
            "B",
            "a",
            "b",
            "é",
        ];
        let mut keys: Vec<Key> = sorted.iter().map(|k| k.parse().unwrap()).collect();
        keys.reverse();
        keys.sort();
        let texts: Vec<&str> = keys.iter().map(Key::as_str).collect();
        assert_eq!(texts, sorted);
    }
}
