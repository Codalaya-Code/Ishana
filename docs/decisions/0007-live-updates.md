# 0007: Live updates

Accepted on 2026-12-29. It changes one limit in [0005](./0005-protocol.md): how many messages can wait for a client.

## Decision

**Subscriptions**

- The engine keeps them in a second tree with the same shape as the data. A write looks only at watchers on its path, above it and below it.
- Subscribing and reading the first value are one step in the engine, so no change can fall between them.
- Everyone who watches the same path shares one event. Its JSON is built once, outside the engine.
- If the first value is too large to send, the client gets `too_large` and there is no subscription.

**Slow clients**

- 10,000 messages can wait for a client, instead of 1,000. One more disconnects it with code 4003. No event is ever dropped silently.
- The owner can change this, but not to less than 1,000.

**Server time**

- It never goes backwards while the server runs. If the computer's clock is set back, the server repeats the last time until the clock catches up.

**`onDisconnect`**

- The engine keeps the writes, not the connection. They still run if the connection's own code fails.

**Demo**

- The server serves the demo page at `/demo`, in open mode only.

## Why

- The engine can make 1,000 changes in about a millisecond. With room for only 1,000 messages, a short burst could disconnect a healthy client.
- A later write must not get an earlier time, or chat messages would change order.
- Browsers send no usable `Origin` for a page opened as a file, and the server refuses such pages. So the demo has to come from the server.

## Consequences

- A client that stops reading can hold up to 10,000 events in memory until it is disconnected. Events for the same path share their data, so this is much less than 10,000 copies for each client.
- When access keys arrive in M5, the server must stop serving the demo outside open mode.
