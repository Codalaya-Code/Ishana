# Changelog

Every change worth knowing about, newest first. The rules for versions and entries are in [CONTRIBUTING.md](./CONTRIBUTING.md#versions-and-changelog).

## [Unreleased]

This will become 0.1.0. So far the server can read, write and watch data, with access keys but without storage on disk.

### Added

- In-memory JSON tree with get, set, update and delete by path, and a revision number for each change.
- Live updates: `subscribe` sends the value at a path, then every change to it in order.
- `onDisconnect` writes, which the server makes when a client is gone, and server time.
- A [demo page](./docs/try-it.md) at `/demo`, with a small JavaScript client that reconnects by itself.
- Clients that read too slowly are disconnected, after 10,000 waiting messages.
- Access keys, each with the paths it can read and write. `ishana-server new-key` makes one, and the owner can change them while the server runs. [Use access keys](./docs/try-it.md#use-access-keys).
- With access keys, the server can listen on any address. Without them it stays in open mode, on localhost only, and a config file has to ask for that with `open = true`.
- Limits for subscriptions, `onDisconnect` writes and waiting messages in the config file.
- Snapshots that later writes do not affect.
- Firebase's key order, and its limits on key length, key characters and path depth.
- Tests that compare random operations with a simple reference model, the first benchmarks, and a program that measures events with 1,000 clients.
- The agreed [realtime protocol](./docs/protocol.md), version 1.
- `ishana-server`, which clients on the same computer can connect to by WebSocket to get, set, update and delete data. [Try it](./docs/try-it.md).
- A config file, logs as text or JSON, `GET /health`, and a clean stop that answers waiting requests first.
- `ishana-protocol`, with Rust types for every message, and example messages in JSON that any client or server can be tested with.
- Libraries for the protocol and server crates: serde, tokio and axum.
- `.tmuxinator.yml`, which opens the project with `tmuxinator local`.
