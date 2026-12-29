// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * A small client for the Ishana realtime protocol, version 1. It runs in
 * browsers, and in Node.js 22 or later.
 *
 * It reconnects by itself, and then subscribes again. It has no offline support:
 * a request made without a connection fails at once.
 */

/** Seconds without any message before we ask whether the server is there. */
const QUIET = 20;
/** Seconds without any message before we treat the connection as lost. */
const LOST = 30;

/** Write this where the server should store its own clock. */
export const serverTime = Object.freeze({ ".sv": "timestamp" });

/** A new key. Keys made later sort later, so lists stay in order. */
export function newKey() {
  const time = Date.now().toString(36).padStart(9, "0");
  const random = crypto.getRandomValues(new Uint32Array(2));
  return `k${time}${[...random].map((n) => n.toString(36).padStart(7, "0")).join("")}`;
}

export class IshanaError extends Error {
  constructor(code, message) {
    super(message);
    this.name = "IshanaError";
    /** One of the error codes in the protocol, or "disconnected". */
    this.code = code;
  }
}

export class Ishana {
  #url;
  #key;
  #socket = null;
  #ready = false;
  #lastId = 0;
  #lastMessage = 0;
  #failures = 0;
  #timer;
  #watchdog;
  /** Requests without an answer: id → { resolve, reject, onReply }. */
  #waiting = new Map();
  /** Everything we watch, whether connected or not. */
  #watches = new Set();
  /** The same, by the number the server gave it on this connection. */
  #subs = new Map();
  #onConnect;
  #onStatus;

  /**
   * @param {string} url such as "ws://localhost:5656/ws"
   * @param {object} [options]
   * @param {string} [options.key] the access key
   * @param {(db: Ishana) => void | Promise<void>} [options.onConnect] runs after every
   *   connection, including later ones. Register `onDisconnect` writes here,
   *   because the server forgets them when a connection ends.
   * @param {(status: "connecting" | "connected" | "disconnected") => void}
   *   [options.onStatus]
   */
  constructor(url, { key, onConnect = () => {}, onStatus = () => {} } = {}) {
    this.#url = url;
    this.#key = key;
    this.#onConnect = onConnect;
    this.#onStatus = onStatus;
    this.#connect();
  }

  async get(path) {
    return (await this.#request({ op: "get", path })).value;
  }

  async set(path, value) {
    await this.#request({ op: "set", path, value });
  }

  async update(path, values) {
    await this.#request({ op: "update", path, values });
  }

  async delete(path) {
    await this.#request({ op: "delete", path });
  }

  /** Writes that the server makes when this connection ends. */
  onDisconnect = {
    set: (path, value) => this.#onDisconnectRequest("set", { path, value }),
    update: (path, values) => this.#onDisconnectRequest("update", { path, values }),
    delete: (path) => this.#onDisconnectRequest("delete", { path }),
    cancel: (path) => this.#onDisconnectRequest("cancel", { path }),
  };

  /**
   * Calls `onValue` with the value at a path now, and again after each change.
   * It gets `null` if there is nothing, and must not change what it gets.
   *
   * @returns {() => void} stops watching
   */
  subscribe(path, onValue, onError = console.error) {
    const watch = { path, onValue, onError, sub: null, value: null };
    this.#watches.add(watch);
    if (this.#ready) this.#watch(watch);
    return () => {
      this.#watches.delete(watch);
      if (watch.sub !== null) this.#unwatch(watch);
    };
  }

  /** Ends the connection for good. */
  close() {
    this.#watches.clear();
    this.#disconnect("closed by this client", false);
  }

  #connect() {
    this.#onStatus("connecting");
    const socket = new WebSocket(this.#url);
    this.#socket = socket;
    this.#lastMessage = Date.now();
    this.#watchdog = setInterval(() => this.#checkConnection(), 1000);
    socket.onopen = () => {
      this.#send({ op: "auth", version: 1, key: this.#key }, () => {
        this.#ready = true;
        this.#failures = 0;
        for (const watch of this.#watches) this.#watch(watch);
        this.#onStatus("connected");
        // An error here must not end a Node.js program. If the connection was
        // lost again, `onConnect` gets another chance.
        (async () => this.#onConnect(this))().catch((error) => {
          if (error.code !== "disconnected") console.error(error);
        });
      }).catch(() => {}); // The connection closes next, with the reason.
    };
    socket.onmessage = ({ data }) => this.#receive(JSON.parse(data));
    socket.onclose = ({ code, reason }) => {
      // With a wrong key or version, trying again cannot help.
      const retry = code !== 4001 && code !== 4002;
      this.#disconnect(reason || "the connection was lost", retry);
    };
  }

  #disconnect(reason, retry) {
    const socket = this.#socket;
    clearTimeout(this.#timer);
    if (socket) {
      socket.onopen = socket.onmessage = socket.onclose = null;
      socket.close();
      this.#socket = null;
      this.#ready = false;
      clearInterval(this.#watchdog);
      for (const watch of this.#subs.values()) watch.sub = null;
      this.#subs.clear();
      const waiting = [...this.#waiting.values()];
      this.#waiting.clear();
      for (const { reject } of waiting) reject(new IshanaError("disconnected", reason));
      this.#onStatus("disconnected");
    }
    if (retry) {
      const seconds = Math.min(2 ** this.#failures, 30) * (0.5 + Math.random() / 2);
      this.#failures += 1;
      this.#timer = setTimeout(() => this.#connect(), seconds * 1000);
    }
  }

  #checkConnection() {
    const quiet = (Date.now() - this.#lastMessage) / 1000;
    if (quiet > LOST) {
      this.#disconnect("the server does not answer", true);
    } else if (quiet > QUIET && this.#ready && this.#waiting.size === 0) {
      this.#request({ op: "ping" }).catch(() => {});
    }
  }

  #request(request) {
    if (!this.#ready) {
      return Promise.reject(new IshanaError("disconnected", "there is no connection"));
    }
    return this.#send(request);
  }

  #onDisconnectRequest(action, fields) {
    return this.#request({ op: "onDisconnect", action, ...fields }).then(() => {});
  }

  /** `onReply` runs at once, before any later message is handled. */
  #send(request, onReply = () => {}) {
    const id = ++this.#lastId;
    return new Promise((resolve, reject) => {
      this.#waiting.set(id, { resolve, reject, onReply });
      this.#socket.send(JSON.stringify({ id, ...request }));
    });
  }

  #receive(message) {
    this.#lastMessage = Date.now();
    if ("event" in message) {
      const watch = this.#subs.get(message.sub);
      if (!watch) return; // We stopped watching a moment ago.
      watch.value = applyEvent(watch.value, message);
      watch.onValue(watch.value);
      return;
    }
    const request = this.#waiting.get(message.id);
    if (!request) return;
    this.#waiting.delete(message.id);
    if (message.ok) {
      request.onReply(message);
      request.resolve(message);
    } else {
      request.reject(new IshanaError(message.error.code, message.error.message));
    }
  }

  #watch(watch) {
    this.#send({ op: "subscribe", path: watch.path }, ({ sub, value }) => {
      watch.sub = sub;
      if (!this.#watches.has(watch)) {
        // Stopped before the answer came.
        this.#unwatch(watch);
        return;
      }
      this.#subs.set(sub, watch);
      watch.value = value;
      watch.onValue(value);
    }).catch((error) => {
      // After a lost connection, we subscribe again by ourselves.
      if (error.code !== "disconnected") watch.onError(error);
    });
  }

  #unwatch(watch) {
    this.#subs.delete(watch.sub);
    this.#request({ op: "unsubscribe", sub: watch.sub }).catch(() => {});
  }
}

/** Returns the new value. It may reuse and change parts of the old one. */
export function applyEvent(value, { event, path, value: newValue, values }) {
  const keys = path.split("/").filter((key) => key !== "");
  if (event === "put") return put(value, keys, newValue);
  if (event === "merge") {
    for (const key of Object.keys(values)) value = put(value, [...keys, key], values[key]);
    return value;
  }
  throw new Error(`unknown event: ${event}`);
}

function put(value, keys, newValue) {
  if (keys.length === 0) return newValue;
  const [key, ...rest] = keys;
  const parent = value ?? {};
  // Plain assignment would go wrong with a key such as "__proto__".
  const child = put(Object.hasOwn(parent, key) ? parent[key] : null, rest, newValue);
  if (child === null) {
    delete parent[key];
  } else {
    Object.defineProperty(parent, key, {
      value: child,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  }
  return parent;
}
