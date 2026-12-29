import { Ishana, newKey, serverTime } from "/demo/ishana.js";

const find = (id) => document.getElementById(id);
const showTime = (time) => new Date(time).toLocaleTimeString([], { timeStyle: "short" });

// Each tab counts as one person.
const me = newKey();
const person = `/demo/people/${me}`;
let name = `Guest ${Math.floor(Math.random() * 900 + 100)}`;
let people = {};

const scheme = location.protocol === "https:" ? "wss" : "ws";
const db = new Ishana(`${scheme}://${location.host}/ws`, {
  onStatus(status) {
    const texts = {
      connecting: "Connecting…",
      connected: "Connected",
      disconnected: "Not connected. Trying again…",
    };
    find("status").textContent = texts[status];
    find("status").className = status;
    for (const field of document.querySelectorAll("input, button")) {
      field.disabled = status !== "connected";
    }
  },
  onConnect() {
    // First say what should happen when we are gone, then that we are here.
    send(db.onDisconnect.update(person, { online: false, lastSeen: serverTime }));
    send(db.set(person, { name, online: true }));
  },
});

function send(request) {
  request.catch((error) => {
    // The page already shows when there is no connection.
    if (error.code !== "disconnected") find("status").textContent = `Error: ${error.message}`;
  });
}

/** Text from other people is only ever added as text, never as HTML. */
function element(tag, className, ...content) {
  const node = document.createElement(tag);
  node.className = className;
  node.append(...content);
  return node;
}

// Who is here

find("name").value = name;
find("name").addEventListener("change", ({ target }) => {
  name = target.value.trim() || name;
  target.value = name;
  send(db.update(person, { name }));
});

db.subscribe("/demo/people", (value) => {
  people = value ?? {};
  const all = Object.entries(people);
  const here = all.filter(([, { online }]) => online);
  const gone = all
    .filter(([, { online }]) => !online)
    .sort(([, a], [, b]) => b.lastSeen - a.lastSeen)
    .slice(0, 3);
  find("people").replaceChildren(
    ...here.map(([key, { name }]) =>
      element("li", "online", element("span", "name", name), key === me ? "you" : "online"),
    ),
    ...gone.map(([, { name, lastSeen }]) =>
      element("li", "offline", element("span", "name", name), `left at ${showTime(lastSeen)}`),
    ),
  );
});

// Shared slider

const slider = find("slider");
let latest = 50;
let dragging = false;
let waiting = false;

function showSlider() {
  // While you drag, your own hand is ahead of what comes back.
  if (!dragging) slider.value = latest;
  find("number").textContent = slider.value;
}

slider.addEventListener("input", () => {
  dragging = true;
  showSlider();
  // At most one message for each frame, however fast the slider moves.
  if (waiting) return;
  waiting = true;
  requestAnimationFrame(() => {
    waiting = false;
    send(db.set("/demo/slider", Number(slider.value)));
  });
});
slider.addEventListener("change", () => {
  latest = Number(slider.value);
  dragging = false;
});

db.subscribe("/demo/slider", (value) => {
  latest = value ?? 50;
  showSlider();
});

// Chat

find("form").addEventListener("submit", (event) => {
  event.preventDefault();
  const text = find("text").value.trim();
  find("text").value = "";
  if (text) send(db.set(`/demo/chat/${newKey()}`, { name, text, sentAt: serverTime }));
});

db.subscribe("/demo/chat", (value) => {
  const last = Object.entries(value ?? {})
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .slice(-50);
  const list = find("messages");
  list.replaceChildren(
    ...last.map(([, { name, text, sentAt }]) =>
      element(
        "li",
        "",
        element("span", "name", name),
        element("time", "", showTime(sentAt)),
        element("p", "", text),
      ),
    ),
  );
  list.scrollTop = list.scrollHeight;
});
