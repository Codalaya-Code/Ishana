# 0002: In-memory engine

Accepted on 2026-12-29.

## Decision

- The data is one real JSON tree in memory, not tables and not a flat map of paths to values.
- One engine task owns the tree and applies operations one at a time.
- The tree can hand out instant snapshots that later writes do not change.

## Why

- A small write touches only the nodes on its path, however large the rest of the tree is.
- A single owner gives every write a clear order, and leaves no gap between a subscriber's first value and its first event.
- With snapshots, a large read can be turned into JSON outside the engine task, so it does not hold up other clients. Phase 2 can save to disk the same way.

## Consequences

- All data must fit in memory.
- M1 compares `imbl`, which shares unchanged parts between snapshots, with the standard `BTreeMap`. The results decide which one is used.
