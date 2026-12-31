# 0006: Server

Accepted on 2026-12-29.

## Decision

**Safe by default**

- Until access rules exist (M5), the server only listens on localhost addresses.
- It refuses browser pages that are not from localhost. Programs that send no `Origin` are allowed.
- The default port is 5656. The config file is optional, and a setting the server does not know stops it from starting.
- Logs never include data or access keys.

**Engine** (since [0011](./0011-parallel-reads.md), connections answer most reads themselves)

- The engine runs on a thread of its own and takes requests from one queue of fixed size. A full queue slows clients down instead of using more memory.
- Connections check messages and convert values before the engine sees them, and turn its answers into JSON.
- If the engine fails, the server exits with an error.

**Connections**

- Everything for one client goes through one send queue, so answers and events cannot overtake each other.
- The server stops reading from a client with 100 unanswered requests until it has sent some answers.
- A second `auth` on a connection is refused with `bad_request`.

**Stopping**

- On Ctrl+C or a stop signal, the server takes no new requests, answers those it has read, closes every connection with code 1001, and exits within 5 seconds.
- `GET /health` answers `ok`, for containers and monitoring.

## Why

- Browsers let any website open a WebSocket to localhost, so the server has to check where a page is from.
- We first ran the engine as a task among the connections. While it worked through a burst, finished answers could not be sent. With its own thread, 50 clients writing as fast as they could got 889,000 writes a second instead of 352,000, on the laptop described in [the benchmarks](../benchmarks.md). A single request took 81 µs instead of 65 µs, which is a small price.

## Consequences

- One very large reply can take longer to arrive than a client waits. The server cuts off a client after 40 seconds of silence, and clients give up after 30, so a 16 MiB reply needs a connection of about 5 Mbit/s. Apps for slow networks should read smaller parts.
