# 0008: Access keys

Accepted on 2026-12-29. It adds to open mode in [0003](./0003-presence-and-open-mode.md), and replaces the rule in [0006](./0006-server.md) that the server only listens on localhost.

## Decision

**Keys**

- `ishana-server new-key` makes every key: 32 random bytes, written after `ishana_`. The owner cannot choose one.
- The config file holds the key's SHA-256 hash, never the key. Errors about the file hide anything that looks like a key.

**Access**

- Each key lists the paths it can read and the paths it can write. A path covers everything below it. Everything else is refused, and write access does not include read access.
- Whole keys in the path are compared, so `/users` does not cover `/users_private`.
- A path that is only partly allowed is refused, not filtered.
- The engine checks every request, right before it carries it out.
- Writing below a plain value replaces that value, so it needs write access there too.

**Open mode**

- Without a config file, the server runs in open mode on localhost. A config file must list keys or say `open = true`.
- With keys, the server can listen on any address, and accepts web pages from any site. It does not serve the demo.

**Changing keys**

- On a hangup signal (`kill -HUP`), the server reads the keys again. If the file has a mistake, the old keys stay.
- Clients of a removed key are disconnected with 4001, and those of a changed key with the new code 4004. Other clients notice nothing.

## Why

- Nobody can guess 32 random bytes, so a fast hash is safe. Passwords that people choose would need a slow one, and a limit on attempts.
- An owner who forgets the keys and puts the server behind a proxy would open the data to the internet. The server sees such a proxy as a program on the same computer, so it cannot tell the difference. That is why open mode has to be asked for.
- Until Phase 2, a restart loses all data. Removing a leaked key must not cost that much.
- With one place that checks, a new key list applies to everything at the same moment.
- Filtering a parent would make the same path look different to each client, and an incomplete value could be mistaken for the whole.

## Consequences

- A key inside a web page is visible to everyone who opens the page. Rules for each user need user accounts, which come in Phase 3.
- A client can learn from an error that an array or a plain value is above a path it can write, but not what it holds. `rev` also shows that something changed somewhere.
- With keys, closing the terminal no longer stops the server, because that sends the same hangup signal.
- Keys can only be changed while running on Linux and macOS. Windows has no hangup signal, so it needs a restart.
- The server does not limit connections or data size until M6, so it should not be on the open internet before that.
