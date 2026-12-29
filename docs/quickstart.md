# Quickstart

From nothing to a page that updates live in every browser tab, in about five minutes.

> [!WARNING]
> Ishana 0.1.0 keeps data in memory only. **All data is lost when the server stops**, so use it for trials, not for production.

## 1. Install the server

The download is one program for Linux. It needs nothing else.

```bash
version=0.1.0
name=ishana-server-$version-linux-$(uname -m)
curl -fLO https://github.com/Codalaya-Code/Ishana/releases/download/v$version/$name.tar.gz
tar -xzf $name.tar.gz
cd $name
```

There are builds for 64-bit Intel and AMD (`x86_64`) and 64-bit ARM (`aarch64`). To check a download, compare it with `SHA256SUMS` on the [release page](https://github.com/Codalaya-Code/Ishana/releases).

**On macOS, Windows or another system,** there is no download yet. [Build it from source](#build-from-source) instead.

## 2. Start it

```bash
./ishana-server
```

It listens on `ws://127.0.0.1:5656/ws` until you press Ctrl+C. Without a config file it runs in **open mode**: only this computer can connect, and every program on it can read and change everything.

## 3. See it live

Open <http://127.0.0.1:5656/demo> in two browser tabs. Move the slider or write a message in one, and watch the other. Then close one tab, and the other shows it as gone.

## 4. Build your own page

Make a new folder, and copy `ishana.js` from the download into it. Next to it, save this as `index.html`:

```html
<!doctype html>
<meta charset="utf-8">
<title>My first Ishana app</title>

<label>Message <input id="input"></label>
<p id="output"></p>

<script type="module">
  import { Ishana } from "./ishana.js";

  const db = new Ishana("ws://localhost:5656/ws");
  const input = document.querySelector("#input");
  const output = document.querySelector("#output");

  // Runs now, and again after every change by anyone.
  db.subscribe("/message", (value) => {
    output.textContent = value ?? "Nothing here yet";
  });

  input.addEventListener("input", () => {
    db.set("/message", input.value).catch(console.error);
  });
</script>
```

Browsers only load modules from a web server, so start one in that folder:

```bash
python3 -m http.server 8000
```

Open <http://localhost:8000> in two tabs and type in one of them.

## Next steps

- Read, update and delete data, and show who is online: [JavaScript client](./javascript-client.md).
- Decide who can read and write what: [Access keys](./configuration.md#access-keys).
- Let other computers connect: [Deployment](./deployment.md).

## Build from source

Install [Rust](https://rustup.rs) and Git, then:

```bash
git clone --branch v0.1.0 https://github.com/Codalaya-Code/Ishana.git
cd Ishana
cargo build --release --locked -p ishana-server
```

The program is `target/release/ishana-server`, and the JavaScript client is `examples/demo/ishana.js`. We test on Linux only, so please [tell us](https://github.com/Codalaya-Code/Ishana/issues) if something fails elsewhere.
