# Phase 1 plan: Core Realtime Database

Phase 1 delivers **Ishana v0.1.0**: one Rust server that holds a JSON tree in memory, lets clients read and write it by path, and pushes every change to the clients watching that path.

> [!NOTE]
> Version 0.1.0 was released on 2026-12-29. [What is left of M6](#m6-release-v010) comes in the next versions.
>
> This plan is a proposal under review. Only the choices recorded in [`docs/decisions`](./docs/decisions/README.md) are approved. If you see a problem or a better option, please open an issue. For the overall roadmap, see the [README](./README.md#roadmap).

**Contents:** [Definition of done](#definition-of-done) · [Build order](#build-order) · [Proposed decisions](#proposed-decisions) · [Core design](#core-design) · [Milestones](#milestones) · [Outside Phase 1](#outside-phase-1) · [Before production](#before-production) · [Risks](#risks)

## Definition of done

A new user can start the server, open two browser tabs, change a value in one and see it change in the other. Phase 1 is finished when that works and all of these are true:

- Clients can read, set, update, and delete values by path over one connection.
- A subscriber gets the current value first, then every later change in order, with none missing.
- A client without permission for a path cannot read, write, or subscribe to it.
- When a client disconnects for any reason, the server makes the writes it registered with `onDisconnect`.
- Bad input, a slow client, or a dropped connection never crashes the server or disturbs other clients.
- With 1,000 connected clients and 500 small writes per second, each going to 10 subscribers, 99% of events arrive within 50 ms on a local network. This is a proposed target, to be confirmed with the first benchmark.

Data is still lost when the server stops, so v0.1.0 is for trials, **not production**.

## Build order

```mermaid
flowchart LR
    M0["M0: Repo setup"] --> M1["M1: Data engine"]
    M0 --> M2["M2: Protocol"]
    M1 --> M3["M3: Server"]
    M2 --> M3
    M3 --> M4["M4: Live updates"]
    M3 --> M5["M5: Access rules"]
    M4 --> M6["M6: Release v0.1.0"]
    M5 --> M6
```

M1 and M2 can be built side by side, and so can M4 and M5. There are two checkpoints: the protocol is agreed at the end of M2, before any server code depends on it, and two browser tabs stay in sync at the end of M4.

## Proposed decisions

These choices shape all later code. Each one is a recommendation until it is approved and recorded in [`docs/decisions`](./docs/decisions/README.md), which also has more detail on values, arrays, and storage.

| Decision | Recommendation | Why |
|---|---|---|
| Realtime protocol | JSON messages over WebSocket | Works in every browser and is easy to read while debugging |
| Handling writes | One engine task owns the tree and applies operations one at a time | Gives one clear order, with no gap between a subscriber's first value and its first event |
| Revision number | Every write that changes data gets the next number | Clients can order events, and Phase 2 can save it with the data |
| Null and empty objects | Writing `null` deletes; empty objects are removed | There is only one way to say "nothing here", and Firebase users already know it |
| Arrays | Stored and replaced as one value, with no paths inside them | Two clients editing by index would overwrite each other |
| `update` | Merges the direct children of one path in a single step | Covers the common case and stays easy to explain |
| Key and path limits | Keys up to 768 bytes, paths up to 32 levels, and no `.` `$` `#` `[` `]` `/` or control characters in keys | Matches [Firebase's limits](https://firebase.google.com/docs/database/usage/limits), which makes moving data across easier |
| Slow clients | Each connection has a limited send queue; when it fills, the server disconnects that client | Protects memory and never drops an event silently; the client reconnects and gets a fresh value |
| Server libraries | tokio, axum, and serde | axum has [WebSocket support](https://docs.rs/axum/latest/axum/extract/struct.WebSocketUpgrade.html) and can also serve the Phase 2 REST API |
| Access control | Named access keys, each with a list of readable and writable paths; everything else is denied | Works before user accounts exist, which is Phase 3 |

## Core design

The database logic stays separate from the network code, so it can be tested without a running server.

### Workspace

| Crate | Holds | License |
|---|---|---|
| `ishana-core` | Paths, the JSON tree, operations, subscription matching, and access checks; no network or async code | Apache-2.0 |
| `ishana-protocol` | Message types and error codes | MIT OR Apache-2.0 |
| `ishana-server` | WebSocket connections, the engine task, configuration, and logs | Apache-2.0 |

### Protocol

The agreed protocol is in [`docs/protocol.md`](./docs/protocol.md). Clients send nine operations: `auth`, `get`, `set`, `update`, `delete`, `subscribe`, `unsubscribe`, `onDisconnect`, and `ping`. Each request carries an `id`, and the reply repeats it. In this example, a client signs in, watches a user, and changes that user's age:

```text
client  {"id":1,"op":"auth","version":1,"key":"<access key>"}
server  {"id":1,"ok":true}
client  {"id":2,"op":"subscribe","path":"/users/user_1"}
server  {"id":2,"ok":true,"sub":1,"rev":41,"value":{"name":"John","age":25}}
client  {"id":3,"op":"set","path":"/users/user_1/age","value":26}
server  {"id":3,"ok":true,"rev":42}
server  {"sub":1,"event":"put","path":"/age","value":26,"rev":42}
```

### Which writes trigger which events

Event paths are relative to the subscription. This is what a client subscribed to `/users/user_1` receives:

| Write | Event |
|---|---|
| `set` on `/users/user_1/age` | `put` at `/age` with the new age |
| `update` on `/users/user_1` | `merge` at `/` with only the changed children |
| `set` on `/users` | `put` at `/` with the new `user_1`, only if it changed |
| `delete` on `/users/user_1` | `put` at `/` with `null` |
| Any write under `/products` | Nothing |

Clients also receive events for their own writes. A write that changes nothing is confirmed but sends no event.

## Milestones

A milestone is closed only when its "finished when" test passes.

### M0: Repo setup

- [x] Publish the README and the AGPL-3.0 `LICENSE` file
- [x] Create the Rust workspace with the three crates
- [x] Add MIT and Apache-2.0 license files to `ishana-protocol`
- [x] Run formatting, lint, and test checks on every pull request and every push to `main`
- [x] Record the approved decisions in `docs/decisions`
- [x] Publish `CONTRIBUTING.md`, with a sign-off on each commit instead of a contributor agreement

**Finished when** the checks pass on `main`. Until v0.1.0, work goes straight to `main`.

### M1: Data engine

- [x] Parse and validate paths, including key and depth limits
- [x] Build the JSON tree on an ordered map that can hand out snapshots
- [x] Implement get, set, update, and delete, with a revision number for each change
- [x] Remove empty parents after a delete
- [x] Compare thousands of random operations against a simple reference model
- [x] Benchmark reads and writes on small and large trees, comparing `imbl` with `BTreeMap`

**Finished when** the random tests pass and the first benchmark numbers are recorded in the repo.

### M2: Protocol

- [x] Write `docs/protocol.md` with every message, error code, and limit
- [x] Define the message types in `ishana-protocol`
- [x] Include `onDisconnect` and server time
- [x] Save example messages as test files that future SDKs can reuse
- [x] Define what happens when the client's protocol version is not supported

**Finished when** someone could write a client from the document alone. The protocol is then agreed, and later changes need a written decision.

### M3: Server

- [x] Accept WebSocket connections and require `auth` as the first message
- [x] Run the engine task and pass requests to it through a queue
- [x] Support get, set, update, and delete from a client
- [x] Detect dead connections with regular pings
- [x] Return a clear error for bad messages without stopping the server
- [x] Add a config file, structured logs, and clean shutdown

**Finished when** an automated test connects two clients and one reads what the other wrote.

### M4: Live updates

- [x] Match each write to the subscriptions it affects
- [x] Send the current value on subscribe, with no gap before the first event
- [x] Send `put` and `merge` events in revision order
- [x] Clean up on unsubscribe and disconnect
- [x] Run `onDisconnect` writes when a connection ends, and fill in server time
- [x] Disconnect clients whose send queue is full
- [x] Build a small HTML demo page

**Finished when** two browser tabs stay in sync, a client that is cut off is seen going offline, and a random test shows every subscriber's copy matches the server.

### M5: Access rules

- [x] Load named keys and their allowed paths from the config file
- [x] Store only a hash of each key
- [x] Check rules on every read, write, subscription, and `onDisconnect` write
- [x] Compare whole path segments, so access to `/users` never opens `/users_private`
- [x] Add an open mode for local development that works only on localhost and refuses browser pages from anywhere else

**Finished when** tests show each operation is refused without the right permission, including subscribing to a parent of an allowed path.

### M6: Release v0.1.0

- [x] Set limits for message size and subscriptions
- [ ] Set limits for connections and total data size
- [x] Send random broken input to the path and message parsers
- [x] Run the load test from the definition of done on one computer, and publish the results
- [ ] Repeat the load test between two computers
- [x] Write a quickstart, a configuration guide, and a guide to running behind HTTPS
- [x] Publish a Linux binary
- [ ] Publish a container image
- [x] Update the README status and roadmap
- [ ] Protect `main`, so that a pull request with a failing test is blocked

**Finished when** someone outside the team follows the quickstart and reaches a working demo without help.

## Outside Phase 1

New ideas go to a later phase unless the definition of done fails without them.

- **Phase 2:** saving data to disk, backups, the REST API, the JavaScript / TypeScript SDK, and the dashboard.
- **Phase 3:** user accounts and rules for each user.
- **Phase 4:** running across several servers.
- **After Phase 2:** transactions, then sorting and filtering, then offline support.
- **Handled outside Ishana:** HTTPS, through a reverse proxy such as Caddy or Nginx.

## Before production

Do not use Ishana for real data until a release is clearly marked as ready for production. This is the proposed checklist for that release:

- [ ] Data survives a crash or restart
- [ ] A backup has been restored successfully in a test
- [ ] User accounts and rules for each user are available
- [ ] Monitoring and alerts are available
- [ ] Load tests pass at realistic traffic
- [ ] An independent security review is complete, with serious findings fixed
- [ ] A real application has completed a trial run

## Risks

| Risk | How the plan handles it |
|---|---|
| An access key placed in a web page is visible to anyone who opens it | The docs say so clearly; no private user data until user accounts exist |
| Data grows until the server runs out of memory | A total data limit in M6; writes over it are refused with a clear error |
| One engine task becomes the bottleneck, especially on very large reads | Measured in M1 and M6; reads get a size limit |
| The protocol changes after people build on it | A version number in `auth`, agreement at M2, and reusable test examples |
| Scope grows and v0.1.0 never ships | The definition of done decides what gets in |
