<div align="center">

# Ishana

**An open-source, self-hostable backend platform, starting with a realtime database written in Rust.**

[![License: AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue.svg)](./LICENSE)
![Status: early development](https://img.shields.io/badge/status-early%20development-orange.svg)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-black.svg?logo=rust)

[Overview](#overview) · [How it works](#how-it-works) · [Roadmap](#roadmap) · [Contributing](#contributing) · [License](#license)

</div>

> [!WARNING]
> Ishana is in early development and is **not ready for production**. There is no release to install yet, and APIs and internals will change.

## Overview

Ishana is a backend platform by [Codalaya](https://github.com/codalaya) that you run on your own infrastructure. It is inspired by the simplicity of Firebase and the freedom of open-source software: quick to build on, with full control over how your backend works and where your data lives.

We are building it one component at a time. The first is the **Ishana Realtime Database (RTDB)**, an in-memory JSON database that keeps connected clients in sync as data changes.

### Goals for the Realtime Database

- Store structured data as a hierarchical JSON tree.
- Read, write, update, and delete values by path.
- Subscribe to a path and be notified when its data changes.
- Sync updates to connected clients in real time.
- Stay simple to deploy and run on your own servers.

### Long-term vision

| Component | Purpose | Status |
|---|---|---|
| Realtime Database | Store, query, and synchronize data in real time | **In development** |
| Authentication | Manage users, identities, and access | Planned |
| Storage | Store and serve files and media | Planned |
| Serverless Functions | Run backend logic without managing application servers | Planned |
| Developer SDKs | Integrate Ishana into applications | Planned |

## How it works

This section describes the intended design. Details may change during development.

### Data model

All data lives in a single JSON tree:

```json
{
  "users": {
    "user_1": { "name": "John", "age": 25 },
    "user_2": { "name": "Jane", "age": 28 }
  },
  "products": {
    "product_1": { "name": "Laptop", "price": 1200 }
  }
}
```

Every value in the tree has a path:

| Path | Value |
|---|---|
| `/users/user_1/name` | `"John"` |
| `/users/user_2` | `{ "name": "Jane", "age": 28 }` |
| `/products/product_1/price` | `1200` |

### Architecture

```mermaid
flowchart LR
    C[Clients] <--> M[Connection management]
    M --> R[Access rules]
    R --> E[Database engine]
    E <--> T[(In-memory JSON tree)]
    E --> S[Subscriptions]
    S -->|change events| M
    E -.->|Phase 2| P[(Snapshots and WAL)]
```

The database engine applies reads and writes to the in-memory tree. When data changes, the subscription layer works out which clients are listening to the affected paths and sends them the change.

### Persistence

The first version keeps data in memory only, so **data is lost when the process stops**. Snapshots, write-ahead logging (WAL), and recovery are planned for Phase 2, to combine in-memory speed with durable storage.

### Technology

| Area | Choice |
|---|---|
| Core backend | Rust |
| Initial data store | In-memory map |
| Data model | Hierarchical JSON tree |
| Realtime protocol | To be decided in Phase 1 |
| REST API design | To be decided in Phase 2 |
| First client SDK | JavaScript / TypeScript, in Phase 2 |

## Roadmap

The roadmap is indicative and will evolve with the project.

### Phase 1: Core Realtime Database

- [ ] Rust project and workspace setup
- [ ] In-memory database engine
- [ ] Hierarchical JSON data model
- [ ] Path-based create, read, update, and delete
- [ ] Realtime communication protocol
- [ ] Client connection management
- [ ] Path subscriptions
- [ ] Realtime event propagation
- [ ] Basic security and access rules

### Phase 2: Persistence and Developer Experience

- [ ] Database snapshots
- [ ] Write-ahead logging
- [ ] Database recovery
- [ ] Backup and restoration
- [ ] REST API
- [ ] JavaScript / TypeScript SDK
- [ ] Local development environment
- [ ] Database explorer and developer dashboard

### Phase 3: Backend Ecosystem

- [ ] Authentication
- [ ] Object storage
- [ ] Serverless functions
- [ ] Additional client SDKs
- [ ] Expanded management dashboard

### Phase 4: Production Infrastructure

- [ ] Performance optimization
- [ ] Monitoring and observability
- [ ] Backup and recovery improvements
- [ ] Scalability improvements
- [ ] Production deployment tooling
- [ ] High-availability architecture

## Principles

- **Open source first.** The code stays accessible, transparent, and community-driven.
- **Self-hosted by design.** You can run and manage Ishana on your own infrastructure.
- **Data ownership.** You decide where your data lives and how it is managed.
- **Developer experience.** Building with Ishana should feel straightforward.
- **Performance.** We use Rust and efficient in-memory data structures to stay fast.
- **Incremental development.** We build, test, and improve one component at a time.
- **Reliability over hype.** We would rather ship dependable infrastructure than announce features early.

## Contributing

Ishana is at the stage where early contributors can shape its design. We welcome people interested in:

- Rust and systems programming
- Database engines and data structures
- Realtime communication and distributed systems
- Backend infrastructure and developer tooling

Contribution guidelines will be published as the project takes shape. Until then, open an issue to discuss an idea before starting work on it. You can also watch or star the repository to follow progress.

By contributing, you agree that your contributions are distributed under the project's license.

## License

Ishana is licensed under the **GNU Affero General Public License v3.0** (`AGPL-3.0-only`). You are free to use, study, modify, and distribute it under the terms of that license.

If you modify Ishana and let users interact with your version over a network, Section 13 of the license requires you to offer those users its corresponding source code. See [LICENSE](./LICENSE) for the complete terms.

---

<div align="center">

Built and maintained by [Codalaya](https://github.com/codalaya).

</div>
