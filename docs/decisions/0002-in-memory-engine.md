# 0002: In-memory engine

Accepted on 2026-12-29.

## Decision

- The data is one real JSON tree in memory, not tables and not a flat map of paths to values.
- One engine task owns the tree and applies operations one at a time. In the server it has [a thread of its own](./0006-server.md).
- The tree can hand out instant snapshots that later writes do not change.

## Why

- A small write touches only the nodes on its path, however large the rest of the tree is.
- A single owner gives every write a clear order, and leaves no gap between a subscriber's first value and its first event.
- With snapshots, a large read can be turned into JSON outside the engine task, so it does not hold up other clients. Phase 2 can save to disk the same way.

## Consequences

- All data must fit in memory.
- Objects hold their children in `imbl`'s `OrdMap`, which shares unchanged parts between snapshots. It was chosen over the standard `BTreeMap` in M1, based on [the benchmarks](../benchmarks.md#choosing-the-map).
