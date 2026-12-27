<div align="center">

# Ishana

**The open-source Firebase alternative you run yourself. Built in Rust, starting with a realtime database.**

[![Server license: AGPL-3.0-only](https://img.shields.io/badge/server%20license-AGPL--3.0--only-blue.svg)](#license)
![Status: early development](https://img.shields.io/badge/status-early%20development-orange.svg)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-black.svg?logo=rust)

[Overview](#overview) · [How it works](#how-it-works) · [Roadmap](#roadmap) · [Contributing](#contributing) · [License](#license)

</div>

Why Ishana?

Traditional open-source backends like Supabase, Appwrite, and PocketBase are built around tables, documents, or records. Ishana takes a different approach.

Instead of organizing data into separate records, Ishana is built around a single, live JSON tree stored in memory.

Applications can subscribe to any path in the tree and receive real-time updates whenever that data changes. Think of it like Firebase Realtime Database, but self-hosted, open-source, and running on your own servers.

With Ishana, your data isn't just something you fetch and update — it's something your application can continuously watch.

> [!WARNING]
> Ishana is in early development and is **not ready for production**. There is no release to install yet, and APIs and internals will change.

## Overview

Ishana is a backend platform by [Codalaya](https://codalaya.com) that you run on your own infrastructure. It is inspired by the simplicity of Firebase and the freedom of open-source software: quick to build on, with full control over how your backend works and where your data lives.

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

The [Phase 1 plan](./phase-1-plan.md) has the proposed design, milestones, and open decisions. Feedback is welcome.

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

Built and maintained by [Codalaya](https://codalaya.com).

Ishana is an independent project and is not affiliated with or endorsed by Google. Firebase is a trademark of Google LLC.

</div>
