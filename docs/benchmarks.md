# Benchmarks

These are the first numbers for the data engine alone, and for live updates through the whole server. Use them to compare one version with the next on the same machine, not as a promise of server speed.

Measured on 2026-12-29 with an AMD Ryzen 5 4600H laptop, 14 GB of RAM, Linux and Rust 1.101.0. Each number is Criterion's estimate of the typical time.

> [!NOTE]
> Everything measured on 2026-12-31 ran on a laptop that was also busy with other programs. Those numbers vary more between runs, and a computer that does nothing else would probably do better. Builds were compared in turns, so that this affected all of them alike.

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

## Writing as fast as possible

50 clients each write small values as fast as they can, with up to 100 writes waiting for an answer. Everything shares one laptop, so the clients take processor time from the server. Measured on 2026-12-31 with the Linux download build. Source: [`examples/flood.rs`](../crates/ishana-server/examples/flood.rs).

```bash
cargo run --release -p ishana-server
cargo run --release -p ishana-server --example flood
```

| Build | Writes a second | 99% answered within |
|---|---|---|
| As in 0.1.0, with musl's own memory allocator | 140,000 | 60 ms |
| With mimalloc | 513,000 | 16 ms |
| And the engine taking up to 64 requests at once | 655,000 | 15 ms |
| And link-time optimization | 704,000 | 14 ms |

Each number is the average of two or three runs, all with saving to disk. The same build gave between 590,000 and 715,000 at different times, so compare only runs made one after the other.

- **Saving to disk costs little.** Before these changes it took about 3 to 4% off. After them the difference is smaller than the noise between runs.
- **Read buffers of 4 KiB instead of 128 KiB** came later, and gave about 7% more in a comparison of their own.
- **The engine thread is now the limit.** It is fully busy, while the others are not.

## Reading as fast as possible

The same test, with 50 clients that write, read, or do some of each. "Before" is the version in which every read went through the engine thread. Each number is the average of 4 runs, measured on 2026-12-31 with the Linux download build, saving to disk.

```bash
cargo run --release -p ishana-server --example flood -- ws://127.0.0.1:5656/ws 5 5 45
```

| Clients that write | Clients that read | Writes a second, before and now | Reads a second, before and now | 99% of reads answered within, before and now |
|---|---|---|---|---|
| 0 | 50 | | 1,296,000 → 2,109,000 | 8.5 → 6.0 ms |
| 5 | 45 | 114,000 → 133,000 | 1,041,000 → 1,532,000 | 10.0 → 9.4 ms |
| 25 | 25 | 449,000 → 529,000 | 460,000 → 475,000 | 11.3 → 17.2 ms |
| 50 | 0 | 722,000 → 709,000 | | |

- **With only reads, the engine thread has nothing to do.** The limit is now the whole laptop, which also runs the clients.
- **With as many writes as reads, at full load,** the server does more in total, but the slowest answers take longer.
- **With only writes,** the difference is smaller than the noise between runs.
- **Under normal load nothing changes:** with 1,000 clients and 500 writes a second, 99% of events still arrive within about 1 ms.

## 10,000 clients

Each client watches one path and writes to it now and then. The server got only 2 or 4 of the laptop's 12 processor threads, and the clients used the others. Measured on 2026-12-31 with the Linux download build, saving to disk.

```bash
cargo run --release -p ishana-server --example load -- ws://127.0.0.1:5656/ws 10000 5000 10 6
```

| Threads | Writes a second | Clients for each event | Events a second | Processor use, in threads | Memory | 99% within |
|---|---|---|---|---|---|---|
| 2 | 1,000 | 10 | 10,000 | 0.4 | 172 MB | 1.3 ms |
| 2 | 5,000 | 10 | 50,000 | 1.6 | 204 MB | 23 ms |
| 2 | 10,000 | 10 | 100,000 | 2.0, all of it | 208 MB | 85 ms |
| 4 | 5,000 | 10 | 50,000 | 1.6 | 211 MB | 8 ms |
| 4 | 10,000 | 10 | 100,000 | 3.2 | 208 MB | 73 ms |
| 4 | 1,000 | 100 | 100,000 | 2.2 | 211 MB | 11 ms |

- Every event arrived in every run.
- Memory is what the connections take, about 17 to 20 KB each. The data comes on top, at about 0.5 KB for each small value.
- Before the read buffers were made smaller, the same 10,000 clients took 2.1 GB.
- There was no real network and no HTTPS proxy, and both add to this.

### Which server to choose

These are suggestions based on the numbers above, not tests on rented servers. A vCPU there is often slower than a thread of this laptop, so try your own app on the real server.

| 10,000 clients online | vCPUs | Memory |
|---|---|---|
| Each writes about every 10 seconds, and 10 clients watch each change | 2 | 2 GB |
| Each writes about every 2 seconds, and 10 clients watch each change | 4 | 4 GB |

To work it out for another app:

- **Memory:** 12 MB, plus 20 MB for every 1,000 clients, plus about 0.5 KB for each small value. Leave at least as much again free.
- **Processor:** multiply the writes a second by the number of clients that watch each change. 50,000 events a second took about 1.6 threads.
- **Network:** an event is roughly 150 to 200 bytes with everything around it. That is an estimate: about 15 Mbit/s for 10,000 events a second.
- **HTTPS:** the proxy needs processor time and memory for each connection too. We have not measured that.
