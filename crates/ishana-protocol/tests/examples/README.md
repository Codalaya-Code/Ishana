# Example messages

These files show every message in the [Ishana protocol](../../../../docs/protocol.md). Use them to test any client or server. They have the same license as this crate, `MIT OR Apache-2.0`.

**Every file except `refused.json`** is a list of valid messages. `from` says who sends the message, `client` or `server`:

```json
{ "from": "client", "message": { "id": 12, "op": "ping" } }
```

Compare messages as JSON values, not as text, because the order of fields does not matter. The messages are separate examples, not a recording of one connection.

**`refused.json`** is a list of messages that a server must refuse. `text` is what the client sends, and `id` and `code` are what the error reply must hold:

```json
{ "why": "no id", "text": "{\"op\":\"ping\"}", "id": null, "code": "bad_request" }
```
