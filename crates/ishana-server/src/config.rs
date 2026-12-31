//! The config file.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::Deserialize;

use crate::keys::{KeyEntry, Keys, hide_keys};

/// The server's settings. The default is open mode on localhost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The address and port to listen on.
    pub listen: SocketAddr,
    pub keys: Keys,
    /// The folder to save the data in, or `None` to keep it in memory only.
    pub data: Option<PathBuf>,
    pub logs: Logs,
    pub limits: Limits,
}

/// The config file. Anything left out keeps its default, except that open mode
/// must be asked for.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    listen: SocketAddr,
    open: bool,
    keys: Vec<KeyEntry>,
    data: Data,
    logs: Logs,
    limits: Limits,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Data {
    save: bool,
    folder: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logs {
    pub level: LogLevel,
    pub format: LogFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// The largest message a client can send, in bytes.
    pub message_bytes: usize,
    /// The largest reply to a read, in bytes of JSON.
    pub read_bytes: usize,
    /// How many subscriptions a client can have at once.
    pub subscriptions: usize,
    /// How many `onDisconnect` writes a client can have at once.
    pub on_disconnect: usize,
    /// How many messages can wait to be sent to a client, before it counts as
    /// too slow and is disconnected.
    pub waiting_messages: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {}: {error}", path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error("{} is not valid: {error}", path.display())]
    Invalid { path: PathBuf, error: String },
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: (Ipv4Addr::LOCALHOST, 5656).into(),
            keys: Keys::open(),
            data: Some(Data::default().folder),
            logs: Logs::default(),
            limits: Limits::default(),
        }
    }
}

impl Default for File {
    fn default() -> Self {
        let config = Config::default();
        Self {
            listen: config.listen,
            open: false,
            keys: Vec::new(),
            data: Data::default(),
            logs: config.logs,
            limits: config.limits,
        }
    }
}

impl Default for Data {
    fn default() -> Self {
        Self {
            save: true,
            folder: "ishana-data".into(),
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            message_bytes: 1024 * 1024,
            read_bytes: 16 * 1024 * 1024,
            subscriptions: 1_000,
            on_disconnect: 100,
            waiting_messages: 10_000,
        }
    }
}

impl Config {
    pub fn read(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(|error| ConfigError::Read {
            path: path.into(),
            error,
        })?;
        Self::parse(&text).map_err(|error| ConfigError::Invalid {
            path: path.into(),
            error,
        })
    }

    /// Reads the text of a config file. The error is for its owner, and never
    /// shows a key.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|error| hide_keys(&error.to_string()))?;
        let limits = file.limits;
        for (name, limit, smallest) in [
            // Smaller ones leave no room for `auth` and for errors.
            ("message_bytes", limits.message_bytes, 1024),
            ("read_bytes", limits.read_bytes, 1024),
            // Answers alone can take up to 100 places.
            ("waiting_messages", limits.waiting_messages, 1000),
        ] {
            if limit < smallest {
                return Err(format!("limits.{name} must be at least {smallest}"));
            }
        }
        let keys = match (file.open, file.keys.is_empty()) {
            (true, true) => Keys::open(),
            (false, false) => Keys::from_entries(file.keys).map_err(|error| hide_keys(&error))?,
            (true, false) => {
                return Err("open mode ignores keys, so remove either `open` or the keys".into());
            }
            (false, true) => {
                return Err(
                    "nobody could connect. Add an access key, which `ishana-server \
                            new-key` makes, or set `open = true` to let every program on this \
                            computer in"
                        .into(),
                );
            }
        };
        if file.data.folder.as_os_str().is_empty() {
            return Err("data.folder is empty. To save nothing, set `save = false`".into());
        }
        Ok(Self {
            listen: file.listen,
            keys,
            data: file.data.save.then_some(file.data.folder),
            logs: file.logs,
            limits,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    /// A `[[keys]]` entry whose hash starts with this digit.
    fn key(name: &str, digit: char, paths: &str) -> String {
        let hash = HASH.replace(":b", &format!(":{digit}"));
        format!("[[keys]]\nname = \"{name}\"\nhash = \"{hash}\"\n{paths}\n")
    }

    #[test]
    fn a_file_can_leave_everything_out_but_the_mode() {
        assert_eq!(Config::parse("open = true"), Ok(Config::default()));
        let error = Config::parse("").unwrap_err();
        assert!(error.contains("open = true"), "{error}");
        assert_eq!(Config::parse("open = false").unwrap_err(), error);
    }

    #[test]
    fn the_example_file_shows_the_defaults() {
        let example = include_str!("../../../ishana.example.toml");
        assert_eq!(Config::parse(example), Ok(Config::default()));
    }

    #[test]
    fn data_is_saved_unless_the_file_says_no() {
        let data = |text| Config::parse(&format!("open = true\n[data]\n{text}"));
        assert_eq!(data("").unwrap().data, Some("ishana-data".into()));
        assert_eq!(data("folder = \"/a\"").unwrap().data, Some("/a".into()));
        assert_eq!(data("save = false").unwrap().data, None);
        assert!(data("folder = \"\"").unwrap_err().contains("save = false"));
    }

    #[test]
    fn unknown_settings_are_refused() {
        for text in ["lisen = \"127.0.0.1:1\"", "[logs]\nlevle = \"info\""] {
            let error = Config::parse(&format!("open = true\n{text}")).unwrap_err();
            assert!(error.contains("unknown field"), "{error}");
        }
    }

    #[test]
    fn mistakes_in_keys_are_explained() {
        let read = "read = [\"/a\"]";
        let good = key("web", 'b', read);
        assert_eq!(Config::parse(&good).unwrap().keys.count(), 1);
        for (text, expected) in [
            (format!("open = true\n{good}"), "open mode ignores keys"),
            (key("", 'b', read), "no name"),
            (
                good.clone() + &key("web", 'c', read),
                "two keys with the name \"web\"",
            ),
            (
                good.clone() + &key("app", 'b', read),
                "\"web\" and \"app\" have the same hash",
            ),
            (key("web", 'x', read), "the hash of key \"web\""),
            (key("web", 'b', ""), "no paths"),
            (key("web", 'b', "read = [\"a\"]"), "must start with"),
            (key("web", 'b', "write = [\"/a/\"]"), "in write, \"/a/\""),
            (key("web", 'b', "raed = [\"/a\"]"), "unknown field `raed`"),
        ] {
            let error = Config::parse(&text).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    /// Wherever someone pastes a key by mistake.
    #[test]
    fn errors_never_show_a_key() {
        let secret = "0123456789abcdef";
        let read = "read = [\"/a\"]";
        for text in [
            key("web", 'b', read).replace(HASH, &format!("ishana_{secret}")),
            key("web", 'b', read).replace("ba7816", &format!("ishana_{secret}")),
            key("web", 'b', &format!("key = \"ishana_{secret}\"")),
            key("web", 'b', &format!("read = \"ishana_{secret}\"")),
            key("web", 'b', &format!("read = [\"ishana_{secret}\"]")),
            key(&format!("ishana_{secret}"), 'b', ""),
            format!("ishana_{secret}"),
            format!("open = \"ishana_{secret}"),
        ] {
            let error = Config::parse(&text).unwrap_err();
            assert!(!error.contains(secret), "{error}");
        }
    }
}
