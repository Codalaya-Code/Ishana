<div align="center">

# Ishana

**The open-source Firebase alternative you run yourself. Built in Rust, starting with a realtime database.**

[![Server license: AGPL-3.0-only](https://img.shields.io/badge/server%20license-AGPL--3.0--only-blue.svg)](#license)
![Status: early development](https://img.shields.io/badge/status-early%20development-orange.svg)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-black.svg?logo=rust)

[Why Ishana?](#why-ishana) · [How it works](#how-it-works) · [Roadmap](#roadmap) · [Contributing](#contributing) · [License](#license)

</div>

> [!WARNING]
> Ishana is in early development. **There is no release to install yet**, and the design can still change. You can already [try the server](./docs/try-it.md) from source. We are reviewing the [Phase 1 plan](./phase-1-plan.md), and your feedback is welcome.

Ishana is a backend platform by [Codalaya](https://codalaya.com) that you will run on your own servers. We are building it one component at a time. The first is the **Ishana Realtime Database**: one JSON tree, held in memory, that keeps every connected app up to date.

## Why Ishana?

The Firebase Realtime Database has a simple model: your data is one JSON tree, and an app can watch any path in it. But it runs only on Google's servers.

Open-source backends such as Supabase, Appwrite, and PocketBase can be self-hosted, but they are built on a different model:

| | Data model | What an app watches | Self-hosted |
|---|---|---|---|
| Firebase Realtime Database | One JSON tree | Any path | No |
| Supabase | PostgreSQL tables | Table changes | Yes |
| Appwrite | Tables or documents | Channels for tables, rows, and files | Yes |
| PocketBase | SQLite collections | A collection or a record | Yes |
| **Ishana** (in development) | One JSON tree, in memory | Any path | Yes |

Tables are often the better choice for shops and business software. Ishana is for apps built around live, shared state, such as chat, presence, live locations, dashboards, and multiplayer games.

Ishana will not be a drop-in replacement for Firebase. It has its own protocol, so an existing Firebase app would need code changes.

## How it works

This section describes the intended design. Details may change during development.

### One tree, and every value has a path

```json
{
  "users": {
    "user_1": { "name": "John", "age": 25 },
    "user_2": { "name": "Jane", "age": 28 }
  }
}
```

| Path | Value |
|---|---|
| `/users/user_1/name` | `"John"` |
| `/users/user_2` | `{ "name": "Jane", "age": 28 }` |

Clients will be able to read, set, update, and delete the value at any path.

### Watch a path and get every change

A client that subscribes gets the current value first, then each later change in order. In the [protocol](./docs/protocol.md), watching a user and changing their age looks like this:

```text
client  {"id":2,"op":"subscribe","path":"/users/user_1"}
server  {"id":2,"ok":true,"sub":1,"rev":41,"value":{"name":"John","age":25}}
client  {"id":3,"op":"set","path":"/users/user_1/age","value":26}
server  {"id":3,"ok":true,"rev":42}
server  {"sub":1,"event":"put","path":"/age","value":26,"rev":42}
```

Only the changed value is sent, not the whole user. `rev` goes up with every change, so clients can keep events in order.

### Architecture

```mermaid
flowchart LR
    C[Clients] <--> M[Connection management]
    M --> R[Access rules]
    R --> E[Database engine]
    E <--> T[(In-memory JSON tree)]
    E --> S[Subscriptions]
    S -->|change events| M
    E -.->|Phase 2| P[(Saved copy on disk)]
```

The engine applies reads and writes to the tree. When data changes, the subscription layer finds the clients watching the affected paths and sends them the change.

### Persistence

The first version keeps data in memory only, so **all data is lost when the server stops**. Phase 2 saves the data to disk, so it survives a restart or a crash. Memory stays the live copy, so all data must fit in RAM. The planned storage is [redb](./docs/decisions/0004-storage.md).

### Technology

| Area | Choice |
|---|---|
| Server | Rust |
| Realtime protocol | [JSON over WebSocket](./docs/protocol.md) |
| Storage on disk | redb, in Phase 2 (planned) |
| REST API | Phase 2, design not decided |
| First client SDK | JavaScript / TypeScript, in Phase 2 |

## Roadmap

There are no dates yet, and the order may change as the project grows.

| Component | Status |
|---|---|
| Realtime Database | **In development** |
| Authentication | Planned |
| File storage | Planned |
| Serverless functions | Planned |
| Client SDKs | Planned |

### Phase 1: Core Realtime Database

The [Phase 1 plan](./phase-1-plan.md) has the proposed design, milestones, and open decisions.

- [x] Rust project and workspace setup
- [x] In-memory database engine
- [x] Hierarchical JSON data model
- [x] Path-based create, read, update, and delete
- [x] Realtime communication protocol
- [x] Client connection management
- [x] Path subscriptions
- [x] Realtime event propagation
- [x] Presence: `onDisconnect` writes and server time
- [x] Basic security and access rules

<details>
<summary><strong>Phase 2: Persistence and Developer Experience</strong></summary>

- [ ] Saving data to disk
- [ ] Recovery after a restart or crash
- [ ] Backup and restoration
- [ ] REST API
- [ ] JavaScript / TypeScript SDK
- [ ] Local development environment
- [ ] Database explorer and developer dashboard

</details>

<details>
<summary><strong>After Phase 2: More Firebase-style database features</strong></summary>

- [ ] Transactions
- [ ] Queries: sorting, filtering, and limits
- [ ] Offline support in the client SDKs

</details>

<details>
<summary><strong>Phase 3: Backend Ecosystem</strong></summary>

- [ ] Authentication
- [ ] Object storage
- [ ] Serverless functions
- [ ] Additional client SDKs
- [ ] Expanded management dashboard

</details>

<details>
<summary><strong>Phase 4: Production Infrastructure</strong></summary>

- [ ] Performance optimization
- [ ] Monitoring and observability
- [ ] Backup and recovery improvements
- [ ] Scalability improvements
- [ ] Production deployment tooling
- [ ] High-availability architecture

</details>

## Principles

- **You own your data.** You decide where it lives and how it is managed.
- **Simple to run and build on.** Setup and everyday use should feel straightforward.
- **One component at a time.** We build, test, and improve each part before starting the next.
- **Reliability over hype.** We would rather ship dependable infrastructure than announce features early.

## Contributing

The design is still open, so this is a good time to influence it.

1. Read the [Phase 1 plan](./phase-1-plan.md) and the [recorded decisions](./docs/decisions/README.md).
2. [Open an issue](https://github.com/Codalaya-Code/Ishana/issues) if you see a problem or know a better option. Please do this before you start on any code.
3. Star or watch the repository to follow progress.

Experience with Rust, database engines, realtime systems, or developer tools is especially useful. See the draft [contribution guidelines](./CONTRIBUTING.md).

Before your first code contribution is merged, you will be asked to sign a contributor agreement. It allows Codalaya to distribute your contribution as part of Ishana, both under the open-source licenses below and under commercial terms.

## License

| Part | License |
|---|---|
| Ishana server | [GNU AGPL v3.0](./LICENSE) (`AGPL-3.0-only`) |
| Protocol library and client SDKs | MIT or Apache-2.0, at your option (`MIT OR Apache-2.0`) |

You are free to use, study, modify, and distribute the server under the terms of the AGPL. If you modify it and let users interact with your version over a network, Section 13 of the license requires you to offer those users its corresponding source code. See [LICENSE](./LICENSE) for the complete terms.

The protocol library and SDKs use permissive licenses so that you can include them in your own applications, including closed-source ones.

---

<div align="center">

Built and maintained by [Codalaya](https://codalaya.com). Read more: [why we are building Ishana](https://codalaya.com/blog/ishana-open-source-realtime-database-rust) · [how clients stay in sync](https://codalaya.com/blog/how-realtime-databases-keep-clients-in-sync)

Ishana is an independent project and is not affiliated with or endorsed by Google. Firebase is a trademark of Google LLC.

</div>
