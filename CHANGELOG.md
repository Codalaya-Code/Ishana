# Changelog

Every change worth knowing about, newest first. The rules for versions and entries are in [CONTRIBUTING.md](./CONTRIBUTING.md#versions-and-changelog).

## [Unreleased]

### Added

- **Data is saved to disk,** about ten times a second, and is there again after a restart. A crash can lose the last moment of writes, but never leaves half of one. [How it works](./docs/configuration.md#saved-data).
- The data file is made smaller at startup when much of it is unused.
- `onDisconnect` writes are saved too. After a crash, the server makes them when it starts.
- When the disk is full or fails, the server refuses writes with the new error `cannot_save`, keeps answering reads, and goes on by itself when saving works again. `/health` answers with status 503 during that time. [What to do](./docs/configuration.md#when-the-disk-is-full-or-fails).
- The `[data]` settings choose the folder, or turn saving off.

### Changed

- **The downloads take about five times as many writes a second:** about 700,000 instead of 140,000, from 50 clients on one laptop. [How it was measured](./docs/benchmarks.md#writing-as-fast-as-possible). In return, an idle server uses 12 MB of memory instead of 4.
- **Many clients can read at the same time:** about 2.1 million reads a second instead of 1.3 million, from 50 clients on one laptop. [How it was measured](./docs/benchmarks.md#reading-as-fast-as-possible).
- **Each connection takes about a tenth of the memory:** 10,000 clients need about 200 MB instead of 2 GB. [What 10,000 clients need](./docs/benchmarks.md#10000-clients).
- The server and `ishana-core` are now licensed under Apache-2.0 instead of AGPL-3.0-only. Version 0.1.0 stays under AGPL-3.0-only.
- When the server stops, it now takes as long as it needs to save the data. Connections still have 5 seconds to close.
- Contributors sign off each commit with `git commit -s`, instead of signing a contributor agreement. [How to sign off](./CONTRIBUTING.md#license-and-sign-off).

## [0.1.0] - 2026-12-29

The first release: a realtime database in memory, with live updates and access keys. Data is lost when the server stops. The [release notes](./docs/releases/0.1.0.md) have a shorter summary and the known limits.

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
- `ishana-server`, which clients connect to by WebSocket.
- Downloads for Linux on x86_64 and aarch64, as one program that needs nothing else.
- A [quickstart](./docs/quickstart.md), and guides for the [JavaScript client](./docs/javascript-client.md), [configuration](./docs/configuration.md) and [deployment](./docs/deployment.md).
- A config file, logs as text or JSON, `GET /health`, and a clean stop that answers waiting requests first.
- `ishana-protocol`, with Rust types for every message, and example messages in JSON that any client or server can be tested with.
- Libraries for the protocol and server crates: serde, tokio and axum.
- `.tmuxinator.yml`, which opens the project with `tmuxinator local`.

[Unreleased]: https://github.com/Codalaya-Code/Ishana/compare/v0.1.0...main
[0.1.0]: https://github.com/Codalaya-Code/Ishana/releases/tag/v0.1.0
