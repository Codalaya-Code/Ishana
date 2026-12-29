# 0004: Storage in Phase 2

Accepted on 2026-12-29. To be tested at the start of Phase 2.

## Decision

- [redb](https://github.com/cberner/redb) is the planned storage, with [fjall](https://github.com/fjall-rs/fjall) as the backup.
- Memory stays the live copy. The storage is a saved copy, loaded once at startup.
- Each value is stored under its path. One transaction saves the data, its revision and any `onDisconnect` registrations.
- Saving runs on its own thread and groups many writes into one commit. If a path changes many times between commits, only its last value is saved.
- The storage sits behind a small interface, so it can be replaced.

Nothing in Phase 1 depends on this.

## Why

- Crash recovery is hard to get right, and redb already provides crash-safe, all-or-nothing commits. This replaces the write-ahead log and snapshot files we had planned to write.
- fjall is faster at grouped writes in [redb's published benchmark](https://github.com/cberner/redb#benchmarks), but by default its writes may not be on disk until `persist` is called, and it merges files in the background.

## Consequences

- A redb file can grow well beyond the size of its data, so compaction must be planned.
- At the start of Phase 2 we test write speed on an ordinary server disk, file growth over time, and killing the server during a write. We switch to fjall only if redb fails one of these.
