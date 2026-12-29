# Changelog

Every change worth knowing about, newest first. The rules for versions and entries are in [CONTRIBUTING.md](./CONTRIBUTING.md#versions-and-changelog).

## [Unreleased]

This will become 0.1.0. So far it is the data engine, with no server to connect to yet.

### Added

- In-memory JSON tree with get, set, update and delete by path, and a revision number for each change.
- Each write reports what it changed, ready for live updates.
- Snapshots that later writes do not affect.
- Firebase's key order, and its limits on key length, key characters and path depth.
- Tests that compare random operations with a simple reference model, and the first benchmarks.
- The agreed [realtime protocol](./docs/protocol.md), version 1. No server speaks it yet.
- `ishana-protocol`, with Rust types for every message, and example messages in JSON that any client or server can be tested with.
- Libraries for the protocol and server crates: serde, tokio and axum.
- `.tmuxinator.yml`, which opens the project with `tmuxinator local`.
