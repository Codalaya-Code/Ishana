# Ishana realtime protocol, version 1

> [!NOTE]
> **Agreed on 2026-12-29.** Changes need a record in [`docs/decisions`](./decisions/README.md). The reasons for the main choices are in [decision 0005](./decisions/0005-protocol.md).

This document has everything needed to write a client. There are also [example messages](../crates/ishana-protocol/tests/examples/README.md) to test one with.

**Contents:** [Connecting](#connecting) · [Messages](#messages) · [Paths and values](#paths-and-values) · [Operations](#operations) · [Access](#access) · [Events](#events) · [Server time](#server-time) · [onDisconnect](#ondisconnect) · [Errors](#errors) · [Limits](#limits) · [Reconnecting](#reconnecting) · [WebSocket](#websocket) · [Versions](#versions)

## Connecting

The first message must be `auth`, sent within 10 seconds:

```text
client  {"id":1,"op":"auth","version":1,"key":"<access key>"}
server  {"id":1,"ok":true,"version":1,"time":1798502400000}
```

| Field | Meaning |
|---|---|
| `version` | The protocol version, `1` |
| `key` | The access key. In open mode it can be left out, and is ignored if sent |
| `time` | The server's clock, in milliseconds since 1970-01-01 UTC |

If `auth` fails, the server sends an error and closes the connection. A client may send more requests without waiting for the reply to `auth`. A second `auth` on the same connection is refused with `bad_request`.

**Open mode** is for local development. The server then listens only on localhost, and refuses browser pages whose `Origin` is not localhost. Without that check, any website open on the developer's machine could read and change the data.

## Messages

Every message is one JSON object. There are three kinds:

| Kind | From | Recognized by |
|---|---|---|
| Request | Client | `id` and `op` |
| Reply | Server | `id` and `ok` |
| Event | Server | `sub` and `event` |

- `id` is a whole number from 0 to 9007199254740991, chosen by the client. Use a different one for each request that is still waiting.
- Every request gets exactly one reply, unless the connection ends first. Match replies by `id`, not by order.
- The server applies one client's requests in the order they were sent.
- `rev` is the database's revision, which goes up by one with every write that changes data.
- Clients must ignore fields they do not know.

## Paths and values

**Paths** start with `/`, and `/` alone is the root. Each part between slashes is a key. There is no slash at the end, and no escaping.

**Keys** are 1 to 768 bytes of UTF-8. They cannot contain `.` `$` `#` `[` `]` `/` or ASCII control characters.

**Values** are any JSON, with these rules:

- `null` and `{}` mean "nothing here". Writing either one deletes, and reading an empty place returns `null`. Parents left empty are removed too.
- An array is one value. It can be read or replaced only as a whole. Its contents are kept exactly as sent, including `null` and `{}`. Reading a path inside an array returns `null`.
- Data can be 32 levels deep, counting the keys in the path and the levels inside arrays.
- `1` and `1.0` are the same value. Whole numbers beyond 9007199254740991 lose precision in JavaScript, so store those as strings.

**Key order.** Keys that are whole numbers from -2147483648 to 2147483647 come first, in number order, and a shorter key comes before a longer one with the same number (`7` before `07`). All other keys follow, compared by Unicode code point. The server sends children in this order, but many JSON libraries do not keep it, so sort the keys yourself if order matters.

## Operations

Every request below can fail with an [error](#errors). The replies show success.

| Operation | Fields | Reply | Needs |
|---|---|---|---|
| `get` | `path` | `rev`, `value` | Read access |
| `set` | `path`, `value` | `rev` | Write access |
| `update` | `path`, `values` | `rev` | Write access |
| `delete` | `path` | `rev` | Write access |
| `subscribe` | `path` | `sub`, `rev`, `value` | Read access |
| `unsubscribe` | `sub` | | |
| `onDisconnect` | `action`, `path`, and the action's fields | | Write access, except to cancel |
| `ping` | | `time` | |

A write that changes nothing succeeds and returns the current `rev`.

### get

```text
client  {"id":2,"op":"get","path":"/users/user_1"}
server  {"id":2,"ok":true,"rev":41,"value":{"age":25,"name":"John"}}
```

### set

Replaces everything at the path. `value` is required, so that forgetting it cannot delete data. If a plain value is in the way, it is replaced: when `/a` is `5`, setting `/a/b` turns `/a` into an object.

```text
client  {"id":3,"op":"set","path":"/users/user_1/age","value":26}
server  {"id":3,"ok":true,"rev":42}
```

### update

Sets the named children and leaves the others alone, in one step. A child set to `null` is deleted. The names in `values` are keys, not paths.

```text
client  {"id":4,"op":"update","path":"/users/user_1","values":{"age":27,"city":"Pune","name":null}}
server  {"id":4,"ok":true,"rev":43}
```

### delete

The same as setting `null`. Deleting something that is not there succeeds.

```text
client  {"id":5,"op":"delete","path":"/users/user_1/city"}
server  {"id":5,"ok":true,"rev":44}
```

### subscribe

Returns the current value, then sends an [event](#events) for every later change. No change is missed or repeated between the two. `sub` names the subscription in later messages. It is unique within the connection and never used again. Subscribing twice to one path makes two subscriptions.

```text
client  {"id":6,"op":"subscribe","path":"/users/user_1"}
server  {"id":6,"ok":true,"sub":1,"rev":44,"value":{"age":27}}
```

### unsubscribe

Events may still arrive until the reply does, and none come after it.

```text
client  {"id":7,"op":"unsubscribe","sub":1}
server  {"id":7,"ok":true}
```

### ping

Checks that the connection still works. `time` is the server's clock, as in the reply to `auth`.

```text
client  {"id":12,"op":"ping"}
server  {"id":12,"ok":true,"time":1798502460000}
```

A connection can fail without the client being told, and its data then silently goes out of date. To notice, send a `ping` when nothing has arrived for 20 seconds. If nothing at all arrives in the next 10 seconds, treat the connection as lost: tell the user, close it and [reconnect](#reconnecting).

## Access

Each access key lists the paths it can read and the paths it can write. Anything else gets `forbidden`, and the connection stays open.

- A path covers everything below it, and `/` covers the whole database. `/users` does not cover `/users_private`.
- Write access does not include read access.
- A path that is only partly allowed is refused as a whole. With access to `/users/user_1` only, a client cannot read or subscribe to `/users`, or `update` it.
- `forbidden` does not say whether there is anything at the path.
- Writing below a plain value replaces that value. If the key cannot write there, the write gets `forbidden`.
- If the owner removes or changes a key, its clients are disconnected with [close code](#close-codes) 4001 or 4004.

In open mode, every client can read and write everything.

## Events

An event says how to change the client's copy of a subscribed value. Its `path` is relative to the subscription, so `/` is the subscribed value itself.

```text
server  {"sub":1,"event":"put","path":"/age","value":28,"rev":45}
server  {"sub":1,"event":"merge","path":"/","values":{"age":29,"city":"Pune"},"rev":46}
```

**To apply `put`:** replace the value at `path` with `value`, adding missing parents. If `value` is `null`, remove it.

**To apply `merge`:** do the same for each child of `path` named in `values`, and leave its other children alone. Apply all of them before showing the result.

Nothing else is needed. If a write also removes empty parents or replaces a plain value, the event's `path` already covers it.

This is what a subscription to `/users/user_1` receives:

| Write | Event |
|---|---|
| `set` on `/users/user_1/age` | `put` at `/age` |
| `update` on `/users/user_1` | `merge` at `/`, with only the children that changed |
| `set` on `/users` | `put` at `/`, only if `user_1` changed |
| `delete` on `/users/user_1` | `put` at `/` with `null` |
| Deleting the only child of `/users/user_1` | `put` at `/` with `null` |
| Any write under `/products` | Nothing |

- One write sends at most one event to each subscription.
- Events arrive in `rev` order. Gaps in `rev` are normal, because other writes may not affect the subscription.
- Clients also get events for their own writes, after the reply to the write.

## Server time

Write `{".sv":"timestamp"}` in place of a value, and the server stores its own clock there, in milliseconds since 1970-01-01 UTC. It never goes backwards, except that a crash can lose the last moment. Firebase uses the same marker.

```text
client  {"id":8,"op":"set","path":"/messages/m1","value":{"text":"Hi","sentAt":{".sv":"timestamp"}}}
server  {"id":8,"ok":true,"rev":47}
```

- It works in `set`, `update` and `onDisconnect`, but not inside arrays.
- Every marker in one write gets the same time.
- With `onDisconnect`, the time is when the write runs, not when it was registered.

## onDisconnect

Registers a write that the server makes when this connection ends, for any reason. This example marks a user as offline:

```text
client  {"id":9,"op":"onDisconnect","action":"update","path":"/status/user_1","values":{"online":false,"lastSeen":{".sv":"timestamp"}}}
server  {"id":9,"ok":true}
client  {"id":10,"op":"set","path":"/status/user_1/online","value":true}
server  {"id":10,"ok":true,"rev":48}
```

| `action` | Other fields | Effect |
|---|---|---|
| `set` | `path`, `value` | Registers a `set` |
| `update` | `path`, `values` | Registers an `update` |
| `delete` | `path` | Registers a `delete` |
| `cancel` | `path` | Removes the write registered at exactly this path, if there is one |

- Each path holds one registered write. Registering again at the same path replaces it.
- The path, the values and write access are checked when the write is registered, and access is checked again when it runs.
- The writes run in the order they were registered, with no other client's write in between. If one can no longer be made, it is skipped and the others still run.
- They also run after a normal close. To leave without them, cancel them first.
- If the network drops without a close, the server notices only when the connection has been silent for too long, so the writes can run up to 40 seconds later.

## Errors

```text
client  {"id":11,"op":"set","path":"/list/0","value":1}
server  {"id":11,"ok":false,"error":{"code":"inside_array","message":"/list is an array, so it can only be replaced as a whole"}}
```

Programs should use `code`. The text in `message` is for people and can change. A refused request changes nothing.

| Code | Meaning | Connection |
|---|---|---|
| `bad_request` | Not a JSON object, or a field is missing or has the wrong type | Stays open |
| `unknown_op` | The server does not know this `op` | Stays open |
| `invalid_path` | The path breaks the rules for paths or keys | Stays open |
| `invalid_value` | The value has a bad key, is too deep, or has a server time marker in the wrong place | Stays open |
| `inside_array` | The write goes inside an array | Stays open |
| `forbidden` | The access key does not allow this | Stays open |
| `unknown_subscription` | There is no subscription with this `sub` | Stays open |
| `too_large` | The value to be returned is over the size limit | Stays open |
| `limit_reached` | Too many subscriptions or `onDisconnect` writes | Stays open |
| `storage_full` | The write would take the database over its size limit | Stays open |
| `cannot_save` | The server cannot save at the moment, for example because its disk is full. It refuses every write, `onDisconnect` and `cancel`, and still answers reads. The same request can work later | Stays open |
| `internal` | Something went wrong in the server | Stays open |
| `auth_required` | The first message was not a valid `auth` | Closes |
| `auth_failed` | The access key is not valid | Closes |
| `unsupported_version` | The server does not support this version. The error also has `versions`, a list of those it does | Closes |

If the server cannot read a request's `id`, the reply has `"id":null`. Treat a code you do not know like `internal`.

## Limits

The key and depth limits are fixed. The rest are proposed defaults that the server's owner can change, and the load test in M6 will confirm them.

| Limit | Default |
|---|---|
| Key length | 768 bytes, fixed |
| Depth | 32 levels, fixed |
| Message from a client | 1 MiB |
| Value returned by `get` or `subscribe` | 16 MiB |
| Subscriptions for each connection | 1,000 |
| `onDisconnect` writes for each connection | 100 |
| Messages waiting to be sent to one client | 10,000 |

## Reconnecting

Nothing carries over to a new connection. The client must send `auth`, subscribe again, and register its `onDisconnect` writes again. The value in each `subscribe` reply replaces the client's old copy.

- Wait before each new attempt: about 1 second at first, doubling up to 30 seconds, with some randomness so that clients do not all return at once.
- If the connection ended before a reply came, the write may or may not have been made. Read the value to find out.
- Do not compare `rev` between connections. It can go back when the server restarts: a crash can lose the last writes, and a server that keeps data in memory only starts again at 0.

## WebSocket

The messages above do not depend on how they are carried. In version 1 they are carried by WebSocket.

- **Address:** `/ws` on the server, for example `wss://db.example.com/ws`. Ishana itself does not handle TLS, so use a reverse proxy to provide `wss`.
- **Text frames:** each message is one JSON object in one text message.
- **Binary frames:** reserved for a more compact format later. In version 1 the server closes the connection if it gets one.
- **Server pings:** the server sends a WebSocket ping every 20 seconds and ends a connection that has been silent for 40 seconds. Browsers and most libraries answer by themselves. Browser code cannot see these pings, so clients also need the [`ping` operation](#ping).

### Close codes

| Code | Reason | What a client should do |
|---|---|---|
| 1001 | The server is shutting down | Reconnect after a delay |
| 1003 | The client sent a binary frame | Fix the client |
| 1009 | The client sent a message over the size limit | Send less at once |
| 4001 | `auth` was missing, late or refused, or the access key was removed | Do not retry with the same key |
| 4002 | The protocol version is not supported | Update the client |
| 4003 | The client read too slowly and its send queue filled up | Reconnect |
| 4004 | The owner changed what the access key allows | Reconnect |

A client that is cut off may see no code at all, or 1006. It should then reconnect.

## Versions

New operations, optional fields, error codes and close codes can be added within version 1. Any change that could break a working client needs a new version number.
