# Configuration

The server needs no config file. Without one, it runs in open mode on `127.0.0.1:5656`.

To change something, copy [`ishana.example.toml`](../ishana.example.toml) to `ishana.toml`, edit it, and pass it on:

```bash
ishana-server --config ishana.toml
```

The server never looks for the file by itself. A setting it does not know, or a value that makes no sense, stops it from starting and is explained.

## Commands

| Command | What it does |
|---|---|
| `ishana-server` | Starts in open mode with the default settings |
| `ishana-server --config FILE` | Starts with a config file |
| `ishana-server new-key NAME` | Makes an [access key](#access-keys) |
| `ishana-server --version` | Shows the version |

## Settings

You can leave out any of these except the mode: a config file must either list access keys or say `open = true`.

| Setting | Default | Meaning |
|---|---|---|
| `listen` | `"127.0.0.1:5656"` | Address and port. In open mode, only addresses of this computer are accepted |
| `open` | `false` | Turns on open mode |
| `[[keys]]` | none | Access keys, described below |
| `data.save` | `true` | [Saves the data to disk](#saved-data). Not in 0.1.0 |
| `data.folder` | `"ishana-data"` | Where to save it. Not in 0.1.0 |
| `logs.level` | `"info"` | `"error"`, `"warn"`, `"info"` or `"debug"` |
| `logs.format` | `"text"` | `"text"` for people, `"json"` for log collectors |
| `limits.message_bytes` | 1048576 | Largest message from a client. At least 1024 |
| `limits.read_bytes` | 16777216 | Largest value that a read returns, in bytes of JSON. At least 1024 |
| `limits.subscriptions` | 1000 | Subscriptions for each client |
| `limits.on_disconnect` | 100 | `onDisconnect` writes for each client |
| `limits.waiting_messages` | 10000 | Messages that can wait for a slow client before it is disconnected. At least 1000 |

There is no limit yet on the number of connections or on the total size of the data.

## Saved data

> [!NOTE]
> This is new since 0.1.0, which keeps data in memory only and loses it when the server stops.

The server saves what has changed about ten times a second, and loads it again when it starts. By default it uses a folder named `ishana-data`, in the folder where you start the server, and makes it if needed. For a service, set `data.folder` to a full path such as `/var/lib/ishana`.

- **A normal stop loses nothing.** The server saves everything before it exits.
- **A crash or a power cut can lose the last moment.** The server answers a write before it is saved, so usually the last 0.1 seconds or so are lost, and more if the disk is busy. What was saved before that is safe, and a write is never saved in part.
- **`onDisconnect` writes survive too.** After a crash, the server makes them when it starts, so nobody stays "online".
- **If saving fails,** for example because the disk is full, the server refuses writes and keeps answering reads. [What to do](#when-the-disk-is-full-or-fails).
- **All data still has to fit in memory.** The file can take several times the space of the data. When the server starts and much of the file is unused, it makes the file smaller first.
- **The files are not encrypted.** Only the user who runs the server can read them.
- **One folder is for one server.** A second one refuses to start.

To keep data in memory only, set `save = false` under `[data]`.

## Open mode

Open mode is for development on your own computer. Every program there can read and change everything, and no key is needed. Web pages can connect only if they come from `localhost`. The demo at `/demo` exists only in this mode.

Never put a server in open mode behind a proxy. It would see everyone as a program on the same computer, and let them in.

## Access keys

With access keys, a client can only reach the paths that its key opens. Make one for each app or service:

```bash
ishana-server new-key web
```

This prints the key once, and lines like these for the config file. Fill in the paths:

```toml
[[keys]]
name = "web"
hash = "sha256:..."
read = ["/public", "/status"]
write = ["/public/chat"]
```

- **The key itself never goes into the file,** only its hash. Keep the key in a password manager or a secret store. If you lose it, make a new one.
- **Everything is refused unless a path opens it.** A path opens everything below it, and `"/"` opens the whole database.
- **Writing does not include reading.** List a path in both if a client needs both.
- **A client cannot read or watch a parent** of the paths it has. With `/users/user_1` only, `/users` is refused.

> [!WARNING]
> A key inside a web page or an app is visible to everyone who uses it. Give such a key only what every visitor may see and change. Rules for each user come with user accounts, in a later phase.

The [protocol](./protocol.md#access) has the exact rules, and there is an [example to follow](./try-it.md#use-access-keys).

### Change keys while the server runs

The server can read its keys again without a restart, so other clients stay connected. Edit the file, then send it a hangup signal:

```bash
pkill -HUP -x ishana-server
```

Clients of a removed key are disconnected at once. Clients of a changed key reconnect and get their new access. Nobody else notices. If the file has a mistake, the server logs it and keeps the old keys.

This works on Linux and macOS, and only for keys: other settings need a restart. Because closing a terminal sends the same signal, a server with access keys keeps running when you do that.

## Logs and health

Logs go to standard error. They never include data or access keys. At the `debug` level they show each connection and the name of its key.

`GET /health` answers `ok` with status 200 while all is well. If the server cannot save, it answers with status 503 and the reason. Let your monitoring tell you about that, but do not restart the server because of it: it still answers reads, and a restart loses what it could not save.

### When the disk is full or fails

The server keeps running. It refuses writes with the error `cannot_save`, and reads and live updates go on. This also happens if one save takes longer than 30 seconds, because too much could be lost in a crash.

- **Make space on the disk, or repair it.** The server tries again by itself, after a second at first and at most a minute apart, and then accepts writes again. No restart is needed.
- **Deleting data in Ishana does not help,** because that is a write too, and the file does not shrink while the server runs.
- **Nothing that was accepted is lost,** as long as the server keeps running. If you stop it before it can save again, it loses the changes since the last save, says so in the log, and exits with an error.

## Stop the server

Press Ctrl+C, or send it a terminate signal. It answers the requests it has already read, closes every connection within 5 seconds, saves the data, and exits.
