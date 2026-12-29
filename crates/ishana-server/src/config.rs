//! The config file.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::Deserialize;

/// The server's settings. Anything left out of the file keeps its default.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The address and port to listen on.
    pub listen: SocketAddr,
    pub logs: Logs,
    pub limits: Limits,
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
    Invalid {
        path: PathBuf,
        error: Box<toml::de::Error>,
    },
    #[error("{} is not valid: limits.{name} must be at least {smallest}", path.display())]
    LimitTooSmall {
        path: PathBuf,
        name: &'static str,
        smallest: usize,
    },
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: (Ipv4Addr::LOCALHOST, 5656).into(),
            logs: Logs::default(),
            limits: Limits::default(),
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
        let config: Self = toml::from_str(&text).map_err(|error| ConfigError::Invalid {
            path: path.into(),
            error: Box::new(error),
        })?;
        let limits = config.limits;
        for (name, limit, smallest) in [
            // Smaller ones leave no room for `auth` and for errors.
            ("message_bytes", limits.message_bytes, 1024),
            ("read_bytes", limits.read_bytes, 1024),
            // Answers alone can take up to 100 places.
            ("waiting_messages", limits.waiting_messages, 1000),
        ] {
            if limit < smallest {
                return Err(ConfigError::LimitTooSmall {
                    path: path.into(),
                    name,
                    smallest,
                });
            }
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_gives_the_defaults() {
        assert_eq!(toml::from_str::<Config>("").unwrap(), Config::default());
    }

    #[test]
    fn the_example_file_shows_the_defaults() {
        let example = include_str!("../../../ishana.example.toml");
        assert_eq!(
            toml::from_str::<Config>(example).unwrap(),
            Config::default()
        );
    }

    #[test]
    fn unknown_settings_are_refused() {
        for text in ["lisen = \"127.0.0.1:1\"", "[logs]\nlevle = \"info\""] {
            assert!(toml::from_str::<Config>(text).is_err());
        }
    }
}
