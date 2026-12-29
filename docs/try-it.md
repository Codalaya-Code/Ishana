# Try the server

There is no release yet, so you need [Rust](https://rustup.rs) and a copy of this repository. The first build takes a minute or two.

> [!WARNING]
> The server keeps data in memory only and has no access rules yet. It accepts connections from this computer only, and **all data is lost when it stops**.

**1. Start the server** in one terminal:

```bash
cargo run -p ishana-server
```

It listens on `ws://127.0.0.1:5656/ws`. Press Ctrl+C to stop it.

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

`update`, `delete` and `ping` work too. [The protocol](./protocol.md) describes them all. `subscribe` and `onDisconnect` are not built yet, so they are answered with `unknown_op`.

## Settings

The server needs no config file. To change something, copy [`ishana.example.toml`](../ishana.example.toml), which lists every setting, and pass it on:

```bash
cargo run -p ishana-server -- --config ishana.toml
```

`http://127.0.0.1:5656/health` answers `ok` while the server is running.
