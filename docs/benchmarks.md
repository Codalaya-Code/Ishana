# Benchmarks

These are the first numbers for the data engine alone, and for live updates through the whole server. Use them to compare one version with the next on the same machine, not as a promise of server speed.

Measured on 2026-12-29 with an AMD Ryzen 5 4600H laptop, 14 GB of RAM, Linux and Rust 1.101.0. Each number is Criterion's estimate of the typical time.

```bash
cargo bench -p ishana-core
```

## Engine

Each user has a name, an age, an online flag and a location. Source: [`benches/engine.rs`](../crates/ishana-core/benches/engine.rs).

| Operation | 100 users | 100,000 users |
|---|---|---|
| Get one value | 134 ns | 1.06 µs |
| Get one user as JSON text | 381 ns | 1.74 µs |
| Set one value | 436 ns | 1.81 µs |
| Update two values | 1.04 µs | 2.60 µs |
| Set one value after a snapshot | 1.29 µs | 4.71 µs |
| Take a snapshot | 21 ns | 21 ns |
| Whole tree as JSON text | 32 µs | 87.6 ms |

The last row is why large reads should be turned into JSON outside the engine task: a full read of the large tree would hold up every other client for about 88 ms.

## Choosing the map

The children of an object could be held in `imbl`'s `OrdMap`, or in the standard `BTreeMap` behind an `Arc`. Source: [`benches/maps.rs`](../crates/ishana-core/benches/maps.rs).

| Operation | Children | `imbl` | `BTreeMap` |
|---|---|---|---|
| Get | 10 | 54 ns | 100 ns |
| Get | 1,000 | 167 ns | 174 ns |
| Get | 100,000 | 488 ns | 378 ns |
| Replace | 10 | 114 ns | 92 ns |
| Replace | 1,000 | 212 ns | 184 ns |
| Replace | 100,000 | 449 ns | 384 ns |
| Replace after a snapshot | 10 | 258 ns | 309 ns |
| Replace after a snapshot | 1,000 | 1.04 µs | 21.6 µs |
| Replace after a snapshot | 100,000 | **2.36 µs** | **2.89 ms** |
| Read all | 10 | 28 ns | 34 ns |
| Read all | 1,000 | 3.04 µs | 3.37 µs |
| Read all | 100,000 | 1.01 ms | 349 µs |

**We use `imbl`.** After a snapshot, `BTreeMap` has to copy every child of the object before it can change one, which takes milliseconds on a large object. `imbl` copies only a few small pieces. In return, it is up to about 30% slower at single operations and about three times slower at reading very large objects from end to end.

## Live updates

1,000 clients in groups of 10 make 500 small writes a second for 20 seconds, and each write reaches the 10 clients of its group. The time is from just before a client sends a write until another has read the event. Source: [`examples/load.rs`](../crates/ishana-server/examples/load.rs).

```bash
cargo run --release -p ishana-server
cargo run --release -p ishana-server --example load
```

| Result | Run 1 | Run 2 |
|---|---|---|
| Events that arrived | 100,000 of 100,000 | 100,000 of 100,000 |
| Half of the events within | 0.48 ms | 0.47 ms |
| 99% of the events within | 1.04 ms | 1.04 ms |
| Slowest event | 7.16 ms | 5.36 ms |

Over both runs together, the server used at most 153 MB of memory and 15 seconds of processor time, including connecting the clients.

These runs were in open mode, before access keys existed. With a key and its checks, two later runs gave 99% within 0.98 ms, and the slowest event took 9.8 ms. So the checks make no difference that this test can measure.

The Phase 1 target is 99% within 50 ms on a local network. Here the server and all clients shared one laptop, so there was no real network in between. M6 will repeat this between two machines.
