# Try the server

There is no release yet, so you need [Rust](https://rustup.rs) and a copy of this repository. The first build takes a minute or two.

> [!WARNING]
> The server keeps data in memory only and has no access rules yet. It accepts connections from this computer only, and **all data is lost when it stops**.

**1. Start the server** in one terminal:

```bash
cargo run -p ishana-server
```

It listens on `ws://127.0.0.1:5656/ws`. Press Ctrl+C to stop it.

**See it live:** open <http://127.0.0.1:5656/demo> in two browser tabs. Drag the slider or write a message in one, and watch the other. Then close a tab, and see it go offline. The code is in [`examples/demo`](../examples/demo).

The next steps use the protocol directly.

**2. Start a client** in a second terminal, and another in a third:

```bash
cargo run -p ishana-server --example client
```

Each one signs in by itself, then sends every line you type.

**3. Write a value** in the first client:

```json
{"id":2,"op":"set","path":"/users/user_1","value":{"name":"John","age":25}}
```

The server answers with the new revision:

```json
{"id":2,"ok":true,"rev":1}
```

**4. Read it** in the second client:

```json
{"id":2,"op":"get","path":"/users/user_1"}
```

```json
{"id":2,"ok":true,"rev":1,"value":{"age":25,"name":"John"}}
```

## More examples

These carry on from the steps above, so send them in order. In each pair, the first line is what you type and the second is the answer. `id` can be any number you like, and the answer repeats it.

### Update some fields

`update` changes the fields you name and leaves the others alone:

```json
{"id":3,"op":"update","path":"/users/user_1","values":{"age":26,"city":"Pune"}}
```

```json
{"id":3,"ok":true,"rev":2}
```

```json
{"id":4,"op":"get","path":"/users/user_1"}
```

```json
{"id":4,"ok":true,"rev":2,"value":{"age":26,"city":"Pune","name":"John"}}
```

A field set to `null` is removed:

```json
{"id":5,"op":"update","path":"/users/user_1","values":{"city":null}}
```

```json
{"id":5,"ok":true,"rev":3}
```

### Set one value

A path can lead straight to a single value:

```json
{"id":6,"op":"set","path":"/users/user_1/age","value":27}
```

```json
{"id":6,"ok":true,"rev":4}
```

`set` replaces everything at its path. Setting `/users/user_1` to `{"age":27}` would remove the name, so use `update` to keep it.

### Read several things at once

Add a second user, then read the parent of both:

```json
{"id":7,"op":"set","path":"/users/user_2","value":{"name":"Jane","age":28}}
```

```json
{"id":7,"ok":true,"rev":5}
```

```json
{"id":8,"op":"get","path":"/users"}
```

```json
{"id":8,"ok":true,"rev":5,"value":{"user_1":{"age":27,"name":"John"},"user_2":{"age":28,"name":"Jane"}}}
```

The path `/` reads the whole database.

### Delete

```json
{"id":9,"op":"delete","path":"/users/user_2"}
```

```json
{"id":9,"ok":true,"rev":6}
```

Reading something that is not there gives `null`:

```json
{"id":10,"op":"get","path":"/users/user_2"}
```

```json
{"id":10,"ok":true,"rev":6,"value":null}
```

Deleting it again is not an error. Nothing changes, so `rev` stays the same:

```json
{"id":11,"op":"delete","path":"/users/user_2"}
```

```json
{"id":11,"ok":true,"rev":6}
```

### Lists

A list is one value, so you replace it as a whole:

```json
{"id":12,"op":"set","path":"/colors","value":["red","green"]}
```

```json
{"id":12,"ok":true,"rev":7}
```

Changing one item by its position is refused:

```json
{"id":13,"op":"set","path":"/colors/0","value":"blue"}
```

```json
{"id":13,"ok":false,"error":{"code":"inside_array","message":"/colors is an array, so it can only be replaced as a whole"}}
```

### Mistakes

A mistake gets an error, and the connection stays open:

```json
{"id":14,"op":"set","path":"/colors"}
```

```json
{"id":14,"ok":false,"error":{"code":"bad_request","message":"\"value\" is missing"}}
```

```json
{"id":15,"op":"get","path":"colors"}
```

```json
{"id":15,"ok":false,"error":{"code":"invalid_path","message":"a path must start with \"/\""}}
```

### Check the connection

`time` is the server's clock, in milliseconds:

```json
{"id":16,"op":"ping"}
```

```json
{"id":16,"ok":true,"time":1798502460000}
```

[The protocol](./protocol.md) describes every operation and error.

## Live updates

These steps use both clients.

### Watch a path

In the **first** client, subscribe to a user. The answer has the value as it is now:

```json
{"id":17,"op":"subscribe","path":"/users/user_1"}
```

```json
{"id":17,"ok":true,"sub":1,"rev":7,"value":{"age":27,"name":"John"}}
```

In the **second** client, change the age:

```json
{"id":18,"op":"set","path":"/users/user_1/age","value":28}
```

```json
{"id":18,"ok":true,"rev":8}
```

The first client gets an event by itself. Its `path` starts from the one you subscribed to:

```json
{"sub":1,"event":"put","path":"/age","value":28,"rev":8}
```

An `update` arrives as one `merge` event, with only what changed:

```json
{"id":19,"op":"update","path":"/users/user_1","values":{"age":28,"city":"Pune","online":true}}
```

```json
{"id":19,"ok":true,"rev":9}
```

```json
{"sub":1,"event":"merge","path":"/","values":{"city":"Pune","online":true},"rev":9}
```

### Notice when a client is gone

In the **second** client, register a write for the moment it disconnects:

```json
{"id":20,"op":"onDisconnect","action":"set","path":"/users/user_1/online","value":false}
```

```json
{"id":20,"ok":true}
```

Now stop the second client with Ctrl+C. The first one sees it go offline:

```json
{"sub":1,"event":"put","path":"/online","value":false,"rev":10}
```

### Stop watching

In the **first** client:

```json
{"id":21,"op":"unsubscribe","sub":1}
```

```json
{"id":21,"ok":true}
```

### Server time

Write this marker in place of a value, and the server stores its own clock there:

```json
{"id":22,"op":"set","path":"/messages/m1","value":{"text":"Hi","sentAt":{".sv":"timestamp"}}}
```

```json
{"id":22,"ok":true,"rev":11}
```

Read `/messages/m1` to see the time it was given.

## Settings

The server needs no config file. To change something, copy [`ishana.example.toml`](../ishana.example.toml), which lists every setting, and pass it on:

```bash
cargo run -p ishana-server -- --config ishana.toml
```

`http://127.0.0.1:5656/health` answers `ok` while the server is running.
