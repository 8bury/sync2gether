import { WebHost } from "./pkg/sync2gether_web.js";
import { now } from "./player.js";
import { hex, unhex } from "./ui.js";

const HOST_STORE = "sync2gether.host";
const SAVE_MS = 1000;
const RETRY_MS = 2000;

let savedText = null;
let savedAt = 0;

export function loadSavedHost() {
  try {
    return JSON.parse(sessionStorage.getItem(HOST_STORE) || "null");
  } catch {
    return null;
  }
}

export function clearSavedHost() {
  savedText = null;
  savedAt = 0;
  try {
    sessionStorage.removeItem(HOST_STORE);
  } catch {}
}

function hostText(host) {
  return JSON.stringify({
    room: host.room() || null,
    secret: host.secret(),
    words: Array.from(host.words()),
    keys: hex(host.resume_keys()),
  });
}

function saveHost(host, force = false) {
  const time = now();
  if (!force && time - savedAt < SAVE_MS) return;
  try {
    const text = hostText(host);
    savedAt = time;
    if (text === savedText) return;
    savedText = text;
    sessionStorage.setItem(HOST_STORE, text);
  } catch {}
}

export function roomLink(code) {
  if (!code) return "";
  return `${location.origin}${location.pathname}#${code}`;
}

export async function copyText(value) {
  try {
    await navigator.clipboard.writeText(value);
    return true;
  } catch {}
  const area = document.createElement("textarea");
  area.value = value;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  let copied = false;
  try { copied = document.execCommand("copy"); } catch {}
  area.remove();
  return copied;
}

export class HostController {
  constructor({ player, relayUrl, onView, onStreamOffer, onStreamStop, onPersonNews, onReacted, onSaid, onTick }) {
    this.player = player;
    this.relayUrl = relayUrl;
    this.onView = onView;
    this.onStreamOffer = onStreamOffer;
    this.onStreamStop = onStreamStop;
    this.onPersonNews = onPersonNews;
    this.onReacted = onReacted;
    this.onSaid = onSaid;
    this.onTick = onTick;
    this.host = null;
    this.controlSocket = null;
    this.controlConnectAt = null;
    this.acceptSockets = new Map();
  }

  start(name, saved) {
    this.close();
    if (saved && saved.secret && Array.isArray(saved.words) && saved.words.length === 2) {
      this.host = WebHost.restore(
        name,
        saved.secret,
        saved.words[0],
        saved.words[1],
        saved.room || undefined,
        saved.keys ? unhex(saved.keys) : undefined,
      );
    } else {
      this.host = new WebHost(name);
    }
    saveHost(this.host, true);
    this.host.start(now());
    this.pump();
  }

  active() {
    return this.host !== null;
  }

  close() {
    this.closeAll();
    this.forget();
  }

  forget() {
    const host = this.host;
    this.host = null;
    if (host) {
      try { host.free(); } catch {}
    }
  }

  call(action) {
    if (!this.host) return;
    action(this.host);
    this.pump();
  }

  tick() {
    if (!this.host) return;
    this.player.pollSchedule?.();
    if (this.controlConnectAt !== null && !this.controlSocket && now() >= this.controlConnectAt) {
      this.controlConnectAt = null;
      this.connectControl();
    }
    this.host.player_status(JSON.stringify(this.player.status()), now());
    this.host.tick(now());
    this.onTick?.();
    this.pump();
  }

  pump() {
    const host = this.host;
    if (!host) return;
    const ctrlOut = host.take_control_output();
    if (ctrlOut.length && this.controlSocket && this.controlSocket.readyState === WebSocket.OPEN) {
      this.controlSocket.send(ctrlOut);
    }
    for (const [id, socket] of this.acceptSockets.entries()) {
      const out = host.take_accept_output(id);
      if (out.length && socket.readyState === WebSocket.OPEN) {
        socket.send(out);
      }
    }
    for (const command of JSON.parse(host.take_commands())) {
      if (command.kind === "connect_control") {
        this.controlConnectAt = command.at;
      } else if (command.kind === "close_control") {
        this.closeControl();
      } else if (command.kind === "open_accept") {
        this.openAccept(command.id);
      } else if (command.kind === "close_accept") {
        const socket = this.acceptSockets.get(command.id);
        if (socket && socket.readyState === WebSocket.OPEN) {
          const tail = host.take_accept_output(command.id);
          if (tail.length) socket.send(tail);
        }
        this.closeAccept(command.id);
      } else if (command.kind === "web_stream_offer") {
        this.onStreamOffer?.(command.id, command.sdp, command.name || null);
      } else if (command.kind === "stream_stop") {
        this.onStreamStop?.(command.id);
      } else if (command.kind === "person_news") {
        this.onPersonNews?.(command);
      } else if (command.kind === "reacted") {
        this.onReacted?.(command);
      } else if (command.kind === "said") {
        this.onSaid?.(command);
      } else {
        this.player.run(command);
      }
    }
    saveHost(host);
    this.onView(JSON.parse(host.view()));
  }

  connectControl() {
    let socket;
    try {
      socket = new WebSocket(this.relayUrl());
    } catch {
      this.controlConnectAt = now() + RETRY_MS;
      return;
    }
    socket.binaryType = "arraybuffer";
    this.controlSocket = socket;
    socket.onopen = () => {
      if (this.controlSocket !== socket) return;
      this.call((h) => h.control_open(now()));
    };
    socket.onmessage = (event) => {
      if (this.controlSocket !== socket || !(event.data instanceof ArrayBuffer)) return;
      this.call((h) => h.control_data(new Uint8Array(event.data), now()));
    };
    const closed = () => {
      if (this.controlSocket !== socket) return;
      this.controlSocket = null;
      this.call((h) => h.control_closed(now()));
    };
    socket.onclose = closed;
    socket.onerror = closed;
  }

  closeControl() {
    const socket = this.controlSocket;
    this.controlSocket = null;
    if (socket) {
      socket.onclose = null;
      socket.onerror = null;
      socket.onmessage = null;
      try { socket.close(); } catch {}
    }
  }

  openAccept(id) {
    const socket = new WebSocket(this.relayUrl());
    socket.binaryType = "arraybuffer";
    this.acceptSockets.set(id, socket);
    socket.onopen = () => {
      if (this.acceptSockets.get(id) !== socket) return;
      this.call((h) => h.accept_open(id, now()));
    };
    socket.onmessage = (event) => {
      if (this.acceptSockets.get(id) !== socket || !(event.data instanceof ArrayBuffer)) return;
      this.call((h) => h.accept_data(id, new Uint8Array(event.data), now()));
    };
    const closed = () => {
      if (this.acceptSockets.get(id) !== socket) return;
      this.acceptSockets.delete(id);
      this.call((h) => h.accept_closed(id, now()));
    };
    socket.onclose = closed;
    socket.onerror = closed;
  }

  closeAccept(id) {
    const socket = this.acceptSockets.get(id);
    this.acceptSockets.delete(id);
    if (socket) {
      socket.onclose = null;
      socket.onerror = null;
      socket.onmessage = null;
      try { socket.close(); } catch {}
    }
  }

  closeAll() {
    this.controlConnectAt = null;
    this.closeControl();
    for (const id of Array.from(this.acceptSockets.keys())) {
      this.closeAccept(id);
    }
  }

  leave() {
    if (this.host) {
      this.host.leave(now());
      for (const [id, socket] of this.acceptSockets.entries()) {
        const out = this.host.take_accept_output(id);
        if (out.length && socket.readyState === WebSocket.OPEN) {
          socket.send(out);
        }
      }
      this.closeAll();
      this.forget();
    }
    clearSavedHost();
  }

  pagehide() {
    if (!this.host) return;
    saveHost(this.host, true);
    this.host.leave(now());
    for (const [id, socket] of this.acceptSockets.entries()) {
      const out = this.host.take_accept_output(id);
      if (out.length && socket.readyState === WebSocket.OPEN) {
        socket.send(out);
      }
    }
  }
}
