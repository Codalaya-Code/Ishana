# 0005: Realtime protocol

Accepted on 2026-12-29. The full protocol is in [protocol.md](../protocol.md).

## Decision

**Carrying messages**

- Version 1 sends JSON messages over WebSocket.
- The messages are defined apart from WebSocket, so another way to carry them can be added later.
- Binary frames are refused in version 1 and reserved for a compact format.

**Keeping in touch**

- The server pings every 20 seconds and ends a connection after 40 seconds of silence.
- Clients have a `ping` request of their own, because browser code cannot see WebSocket pings.

**Features**

- Server time is written as `{".sv":"timestamp"}`, the marker Firebase uses.
- Each path holds one `onDisconnect` write for each connection. Registering again replaces it.
- In open mode, the server refuses browser pages that are not from localhost.
- The size and count limits are defaults that the server's owner can change. M6 tests them.

## Why

- **WebSocket** is two-way and ordered, and works in every modern browser and through common proxies.
- **WebTransport** avoids one delay holding up everything behind it, but it is missing from older Safari versions, needs UDP and a TLS certificate even on localhost, and its standard is still a draft. We would need WebSocket as a fallback anyway.
- **Server-Sent Events** are one-way, so writes would need separate requests and their order would have to be rebuilt.
- **JSON** is built into browsers, is easy to read while debugging, and matches the data. MessagePack and CBOR are usually smaller but need a library in browsers.
- The server time marker cannot clash with real data, because keys cannot contain a dot.
- Browsers let any website open a WebSocket to localhost, so open mode needs its own check.

## Consequences

- One very large message delays everything behind it on the same connection, so reads have a size limit.
- After a network drop, a user can appear online for up to 40 seconds.
- We look at WebTransport again if fast games or live locations on poor networks need it, and at a compact format if load tests show that message size matters.
- The Phase 2 REST API should offer live updates through Server-Sent Events, so that scripts can watch a path.
