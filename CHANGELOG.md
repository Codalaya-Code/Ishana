# Changelog

Every change worth knowing about, newest first. The rules for versions and entries are in [CONTRIBUTING.md](./CONTRIBUTING.md#versions-and-changelog).

## [Unreleased]

### Changed

- The server and `ishana-core` are now licensed under Apache-2.0 instead of AGPL-3.0-only. Version 0.1.0 stays under AGPL-3.0-only.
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
