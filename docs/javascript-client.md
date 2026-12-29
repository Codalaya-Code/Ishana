# JavaScript client

`ishana.js` is one small file with no dependencies. It works in current browsers and in Node.js 22 or later. You find it in every Linux download, and in [`examples/demo`](../examples/demo/ishana.js). Its license is MIT or Apache-2.0, so you can copy it into any project.

This is an early client. A full SDK with types comes in Phase 2, and its functions may differ.

## Connect

```js
import { Ishana } from "./ishana.js";

const db = new Ishana("ws://localhost:5656/ws", {
  key: "ishana_...",
  onStatus: (status) => console.log(status),
  onConnect: (db) => console.log("ready"),
});
```

| Option | Meaning |
|---|---|
| `key` | The [access key](./configuration.md#access-keys). Not needed in open mode |
| `onStatus` | Called with `"connecting"`, `"connected"` or `"disconnected"` |
| `onConnect` | Called after every connection, including later ones |

The client connects by itself. After a lost connection it tries again, waiting longer each time, up to 30 seconds. It does not try again if the server refuses its key or protocol version. `db.close()` ends the connection for good.

In Node.js, use a file name that ends in `.mjs`, or set `"type": "module"` in `package.json`.

> [!IMPORTANT]
> There is no offline support. Without a connection, every request fails at once with the code `"disconnected"`. Make your first requests in `onConnect`. Subscriptions are different: you can start them at any time.

## Read and write

Each function returns a promise. A path starts with `/`, and its parts are keys.

```js
await db.set("/users/user_1", { name: "John", age: 25 });
await db.update("/users/user_1", { age: 26, city: "Pune" });
const user = await db.get("/users/user_1"); // { age: 26, city: "Pune", name: "John" }
await db.delete("/users/user_1/city");
```

| Function | What it does |
|---|---|
| `get(path)` | Returns the value, or `null` if there is nothing |
| `set(path, value)` | Replaces everything at the path |
| `update(path, values)` | Changes the named children and leaves the others alone |
| `delete(path)` | Removes everything at the path |

- Setting `null` deletes, and so does an empty object. A parent without children disappears too.
- An array is one value. You can only replace it as a whole, so use an object with keys for lists that several people change.
- Keys cannot contain `.` `$` `#` `[` `]` `/`. The [protocol](./protocol.md#paths-and-values) has all the rules.

## Watch for changes

```js
const stop = db.subscribe("/users/user_1", (user) => {
  console.log(user);
});

stop(); // later, when you no longer need it
```

The function gets the whole value now, and again after each change by anyone, including you. After a reconnect the client subscribes again by itself. Do not change the object you get, because the client keeps using it.

An optional third argument is called if the server refuses the subscription.

## Lists

`newKey()` makes a key that is different for everyone and sorts by time, so entries stay in order:

```js
import { newKey, serverTime } from "./ishana.js";

await db.set(`/chat/${newKey()}`, { text: "Hi", sentAt: serverTime });
```

`serverTime` is replaced by the server's clock, in milliseconds since 1970. Use it instead of `Date.now()`, because clocks on phones and laptops can be wrong.

## Show who is online

`onDisconnect` registers a write that the server makes when this client is gone, even if it crashes or loses its network:

```js
const db = new Ishana("ws://localhost:5656/ws", {
  async onConnect(db) {
    await db.onDisconnect.update("/status/user_1", { online: false, lastSeen: serverTime });
    await db.set("/status/user_1/online", true);
  },
});
```

Register it in `onConnect`, because the server forgets it when a connection ends. There are `onDisconnect.set`, `update` and `delete`, and `onDisconnect.cancel(path)` removes the write for that path. If the network drops silently, it can take the server up to 40 seconds to notice.

## Errors

A refused request rejects with an `IshanaError`. Its `code` is one of the [protocol's error codes](./protocol.md#errors), or `"disconnected"`:

```js
try {
  await db.set("/admin", true);
} catch (error) {
  if (error.code === "forbidden") console.log("this key cannot write here");
}
```

If a connection is lost before the answer arrives, the write may or may not have been made. Read the value to find out.
