# 0003: Presence and open mode

Accepted on 2026-12-29.

## Decision

**`onDisconnect` is part of Phase 1**

- A client can register a `set`, `update` or `delete` in advance, and can cancel it.
- The server runs it when the connection ends for any reason: a normal close, a network drop or a failed ping.
- It goes through the engine like any other write.
- Access rules are checked when it is registered and again when it runs.

**Server time is part of Phase 1**

- A client can write a "current server time" value, which the server fills in when the write is applied.

**Open mode still uses `auth`**

- In open mode, which works only on localhost, clients still send `auth` first. The key is optional.

## Why

- Presence needs the server to act after a client is gone. `onDisconnect` can set "online" to false, and server time can record "last seen".
- Sending `auth` in every mode means every connection starts the same way and states its protocol version.

## Consequences

- The messages for `onDisconnect` and server time are defined in M2, and their behaviour is built in M4.
- Phase 2 must save `onDisconnect` registrations, so that they still run after a crash.
