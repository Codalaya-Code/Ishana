//! Access keys.
//!
//! The server keeps only a hash of each key. All keys are long and random, so
//! nobody can find one by trying, and a fast hash is enough.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use ishana_core::{Access, Path};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Every key starts with this, so that people and secret scanners recognize it.
const KEY_START: &str = "ishana_";
const HASH_START: &str = "sha256:";

/// The access keys that the server accepts, or open mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    /// What clients can do without a key. Only set in open mode.
    open: Option<Access>,
    listed: HashMap<KeyHash, Key>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    name: String,
    access: Access,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct KeyHash([u8; 32]);

/// One of the `[[keys]]` in the config file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyEntry {
    name: String,
    hash: String,
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    write: Vec<String>,
}

impl Keys {
    /// No keys: every client can read and write everything.
    pub fn open() -> Self {
        Self {
            open: Some(Access::full()),
            listed: HashMap::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// How many keys there are.
    pub fn count(&self) -> usize {
        self.listed.len()
    }

    /// Checks the keys from a config file. The error is for its owner.
    pub(crate) fn from_entries(entries: Vec<KeyEntry>) -> Result<Self, String> {
        let mut listed: HashMap<KeyHash, Key> = HashMap::new();
        for entry in entries {
            let name = entry.name;
            if name.is_empty() {
                return Err("a key has no name".into());
            }
            if listed.values().any(|key| key.name == name) {
                return Err(format!("there are two keys with the name {name:?}"));
            }
            let hash = KeyHash::parse(&entry.hash).ok_or_else(|| {
                format!(
                    "the hash of key {name:?} must be \"{HASH_START}\" and 64 hex digits, as \
                     `ishana-server new-key` prints it"
                )
            })?;
            let paths = |field: &str, texts: Vec<String>| {
                let parse = |text: String| {
                    text.parse::<Path>().map_err(|error| {
                        format!("key {name:?} has a bad path in {field}, {text:?}: {error}")
                    })
                };
                texts.into_iter().map(parse).collect::<Result<Vec<_>, _>>()
            };
            let read = paths("read", entry.read)?;
            let write = paths("write", entry.write)?;
            if read.is_empty() && write.is_empty() {
                return Err(format!("key {name:?} has no paths to read or write"));
            }
            let access = Access::new(read, write);
            match listed.entry(hash) {
                Entry::Vacant(place) => place.insert(Key { name, access }),
                Entry::Occupied(other) => {
                    let other = &other.get().name;
                    return Err(format!("keys {other:?} and {name:?} have the same hash"));
                }
            };
        }
        Ok(Self { open: None, listed })
    }

    /// What a client can do now, or `None` if its key is not valid. A client in
    /// open mode has no key.
    pub(crate) fn access(&self, key: Option<&KeyHash>) -> Option<&Access> {
        match key {
            Some(hash) => self.listed.get(hash).map(|key| &key.access),
            None => self.open.as_ref(),
        }
    }

    pub(crate) fn name(&self, key: &KeyHash) -> Option<&str> {
        self.listed.get(key).map(|key| key.name.as_str())
    }
}

impl KeyHash {
    pub fn of(key: &str) -> Self {
        Self(Sha256::digest(key).into())
    }

    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix(HASH_START)?.as_bytes();
        let digit = |digit: u8| char::from(digit).to_digit(16);
        let mut hash = [0; 32];
        if digits.len() != 2 * hash.len() {
            return None;
        }
        for (byte, pair) in hash.iter_mut().zip(digits.chunks(2)) {
            *byte = u8::try_from(digit(pair[0])? * 16 + digit(pair[1])?).ok()?;
        }
        Some(Self(hash))
    }
}

impl fmt::Display for KeyHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(HASH_START)?;
        write_hex(f, &self.0)
    }
}

fn write_hex(to: &mut impl fmt::Write, bytes: &[u8]) -> fmt::Result {
    bytes.iter().try_for_each(|byte| write!(to, "{byte:02x}"))
}

/// Makes a new random key, and the text that shows it to the owner.
pub fn new_key(name: &str) -> Result<String, getrandom::Error> {
    let mut random = [0; 32];
    getrandom::fill(&mut random)?;
    let mut key = String::from(KEY_START);
    let _ = write_hex(&mut key, &random);
    let hash = KeyHash::of(&key);
    // Quotes in the name must not break the config file.
    let name = toml::Value::from(name);
    Ok(format!(
        "The new key. It is not stored anywhere, so copy it now:

{key}

Add this to the config file, and fill in the paths it opens:

[[keys]]
name = {name}
hash = \"{hash}\"
read = []
write = []
"
    ))
}

/// Hides anything that looks like a key. Error messages can quote the config
/// file, and someone may paste a key where its hash belongs.
pub(crate) fn hide_keys(text: &str) -> String {
    let mut parts = text.split(KEY_START);
    let mut hidden = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let rest = part.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
        hidden.push_str(KEY_START);
        hidden.push_str("...");
        hidden.push_str(rest);
    }
    hidden
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_can_be_written_and_read() {
        // From the SHA-256 standard.
        let text = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(KeyHash::of("abc").to_string(), text);
        assert_eq!(KeyHash::parse(text), Some(KeyHash::of("abc")));
        let digits = &text[HASH_START.len()..];
        for bad in [
            "",
            digits,
            &text[..text.len() - 1],
            &format!("{text}0"),
            &text.replace("ba", "bg"),
            &format!("sha256:{}", "é".repeat(32)),
        ] {
            assert_eq!(KeyHash::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn keys_in_a_text_are_hidden() {
        for (text, hidden) in [
            ("nothing here", "nothing here"),
            ("hash = \"ishana_12ab\"\n", "hash = \"ishana_...\"\n"),
            ("ishana_1 and ishana_2", "ishana_... and ishana_..."),
        ] {
            assert_eq!(hide_keys(text), hidden);
        }
    }
}
