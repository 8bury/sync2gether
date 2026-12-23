import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [bloodDir, rustDir] = process.argv.slice(2, 4).map((path) => resolve(path));
const url = process.argv[4];
const pkg = (dir) => import(pathToFileURL(join(dir, "pkg/sync2gether_web.js")).href);
const blood = await pkg(bloodDir);
const rust = await pkg(rustDir);
await blood.default(readFileSync(join(bloodDir, "pkg/sync2gether_web.wasm")));
await rust.default({ module_or_path: readFileSync(join(rustDir, "pkg/sync2gether_web_bg.wasm")) });
const now = () => performance.now();
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const MEDIA = { hash: "ab".repeat(32), bytes: 123456789 };
const SDP = "v=0\r\na=fingerprint:sha-256 AA:BB\r\n";
const VOLATILE = new Set(["code", "rtt_ms", "position", "scheduled_start_ms"]);
const FRESH = new Set(["host_position", "guest_position", "drift_ms"]);

class Player {
  constructor() { Object.assign(this, { position: 0, speed: 1, paused: true, at: now(), start: null, events: [] }); }
  place() { return this.position + (this.paused ? 0 : (now() - this.at) / 1000 * this.speed); }
  hold(change) { this.position = this.place(); this.at = now(); Object.assign(this, change); }
  run(command) {
    if (command.kind === "prepare") { this.hold({ paused: true }); this.position = command.position; this.events.push(["player_prepared", command.token]); }
    if (command.kind === "schedule") this.start = command;
    if (command.kind === "pause") { this.hold({ paused: command.paused }); if (command.paused) this.start = null; }
    if (command.kind === "seek") { this.hold({}); this.position = command.position; }
    if (command.kind === "speed") this.hold({ speed: command.speed });
  }
  tick() {
    if (this.start && now() >= this.start.at) {
      this.hold({ paused: false });
      this.events.push(["player_started", this.start.token, this.start.at]);
      this.start = null;
    }
    return this.events.splice(0);
  }
  status(generation) {
    return JSON.stringify({
      generation, measured_ms: now(), position: this.place(), duration: 5400, speed: this.speed, paused: this.paused,
      seeking: false, loaded: true, buffering: false, blocked: false, ended: false, buffered_until: 5400,
    });
  }
}

class Page {
  constructor(room) {
    Object.assign(this, { room, player: new Player(), sockets: new Map(), connectAt: null, seen: [], closed: false });
    this.timer = setInterval(() => this.tick(), 20);
    room.start(now());
    this.pump();
  }
  act(name, ...args) { const got = this.room[name](...args, now()); this.pump(); return got; }
  view() { return JSON.parse(this.room.view()); }
  tick() {
    if (this.connectAt !== null && now() >= this.connectAt) { this.connectAt = null; this.connect(); }
    this.room.player_status(this.player.status(this.room.generation()), now());
    for (const [name, ...args] of this.player.tick()) this.room[name](...args, now());
    this.room.tick(now());
    this.pump();
  }
  open(key, on) {
    const socket = new WebSocket(url);
    socket.binaryType = "arraybuffer";
    this.sockets.set(key, socket);
    const mine = (run) => (event) => { if (this.sockets.get(key) === socket) { run(event); this.pump(); } };
    socket.onopen = mine(() => on.open());
    socket.onmessage = mine((event) => on.data(new Uint8Array(event.data)));
    socket.onclose = mine(() => { this.sockets.delete(key); on.closed(); });
    socket.onerror = () => {};
  }
  send(key, bytes) {
    const socket = this.sockets.get(key);
    if (bytes.length && socket?.readyState === WebSocket.OPEN) socket.send(bytes);
  }
  close(key) { const socket = this.sockets.get(key); this.sockets.delete(key); socket?.close(); }
  stop() { clearInterval(this.timer); for (const key of [...this.sockets.keys()]) this.close(key); }
}

class GuestPage extends Page {
  connect() {
    this.close("it");
    this.open("it", {
      open: () => this.room.socket_open(now()),
      data: (bytes) => this.room.socket_data(bytes, now()),
      closed: () => this.room.socket_closed(now()),
    });
  }
  pump() {
    this.send("it", this.room.take_output());
    for (const command of JSON.parse(this.room.take_commands())) {
      if (command.kind === "connect") this.connectAt = command.at;
      else if (command.kind === "close") this.close("it");
      else { this.player.run(command); this.seen.push(command); }
    }
  }
}

class HostPage extends Page {
  connect() {
    this.open("control", {
      open: () => this.room.control_open(now()),
      data: (bytes) => this.room.control_data(bytes, now()),
      closed: () => this.room.control_closed(now()),
    });
  }
  pump() {
    this.send("control", this.room.take_control_output());
    for (const id of this.sockets.keys()) if (id !== "control") this.send(id, this.room.take_accept_output(id));
    for (const command of JSON.parse(this.room.take_commands())) {
      const { kind, id } = command;
      if (kind === "connect_control") this.connectAt = command.at;
      else if (kind === "close_control") this.close("control");
      else if (kind === "open_accept") {
        this.open(id, {
          open: () => this.room.accept_open(id, now()),
          data: (bytes) => this.room.accept_data(id, bytes, now()),
          closed: () => this.room.accept_closed(id, now()),
        });
      } else if (kind === "close_accept") { this.send(id, this.room.take_accept_output(id)); this.close(id); }
      else { this.player.run(command); this.seen.push(command); }
    }
  }
}

async function until(what, done) {
  const limit = now() + 20_000;
  while (!done()) {
    if (now() > limit) throw new Error(`esperando ${what}`);
    await sleep(10);
  }
}

function snap(notes, step, host, guest) {
  for (const [side, page] of [["host", host], ["guest", guest]]) {
    const view = page.view();
    notes.push([`${step} ${side}`, Object.fromEntries(Object.keys(view).sort()
      .filter((key) => !FRESH.has(key))
      .map((key) => [key, VOLATILE.has(key) ? typeof view[key] : view[key]]))]);
  }
}

async function scenario(hostFrom, guestFrom) {
  const notes = [];
  let host = new HostPage(new hostFrom.WebHost("Ana no Firefox"));
  let guest = null;
  const pages = [host];
  try {
    await until("código", () => host.view().code);
    const code = host.view().code;
    const wrong = new GuestPage(new guestFrom.WebGuest(code.replace(/-.*/, "-gato-gato"), "Errado"));
    pages.push(wrong);
    await until("código recusado", () => wrong.view().error);
    notes.push(["errado", [wrong.view().error, wrong.view().ended]]);
    wrong.stop();
    await until("aviso", () => host.view().notice);
    guest = new GuestPage(new guestFrom.WebGuest(code, "Beto no Chrome"));
    pages.push(guest);
    const joined = () => host.view().connected && guest.view().connected && host.view().clock_ready && guest.view().clock_ready;
    await until("entrada", joined);
    host.act("set_loading", "filme.mkv", 10, 20);
    await until("carregando", () => guest.view().host_loading);
    const load = (page) => page.room.set_media(MEDIA.hash, MEDIA.bytes, "filme.mkv", now());
    load(host);
    load(guest);
    const settled = () => host.view().ready && guest.view().matched && guest.view().ready && guest.view().host_ready;
    await until("prontos", settled);
    snap(notes, "prontos", host, guest);
    const together = async (step) => {
      await until(step, () => host.view().playing && guest.view().playing && !host.view().starting && !guest.view().starting
        && !guest.player.paused && !host.player.paused);
      await sleep(400);
      snap(notes, step, host, guest);
      await until(`${step}: posições`, () => [host.view().guest_position, host.view().drift_ms, guest.view().drift_ms].every(Number.isFinite));
      const gap = Math.abs(host.player.place() - guest.player.place());
      if (gap > 0.06) throw new Error(`${step}: ${gap.toFixed(3)}s de diferença`);
    };
    const stopped = () => host.view().paused && guest.view().paused && !host.view().starting && !guest.view().preparing
      && !host.view().preparing && host.player.paused && guest.player.paused;
    guest.act("play");
    await together("tocando");
    guest.act("pause");
    await until("pausa", stopped);
    await sleep(300);
    snap(notes, "pausado", host, guest);
    await until("posição do anfitrião", () => Number.isFinite(guest.view().host_position));
    host.act("seek", 61.5);
    await until("salto", () => Math.abs(guest.player.place() - 61.5) < 0.01 && Math.abs(host.player.place() - 61.5) < 0.01);
    await sleep(300);
    snap(notes, "salto", host, guest);

    host.act("set_stream_capability", true, true);
    host.act("invite_stream", true);
    await until("convite", () => guest.view().stream_invite && guest.view().host_web_remux);
    if (!guest.act("stream_offer", 77, SDP)) throw new Error("oferta recusada");
    await until("oferta", () => host.seen.some((c) => c.kind === "web_stream_offer" && c.id === 77 && c.sdp === SDP));
    const answer = {
      id: 77, sdp: SDP, media: MEDIA, file_name: "filme.mkv", duration: 5400, chunk_size: 262144, hash_table_digest: "cd".repeat(32),
      mse: { mime: 'video/mp4; codecs="avc1.42c01e"', duration: 5400, segments: 1350, audio_tracks: [], default_audio: null, audio_transcoded: false },
      subtitle_tracks: [{ index: 0, language: "por", title: null, codec: "subrip", default: true }],
    };
    if (host.act("stream_answer", JSON.stringify({ ...answer, id: 5 }))) throw new Error("resposta trocada aceita");
    if (!host.act("stream_answer", JSON.stringify(answer))) throw new Error("resposta recusada");
    await until("resposta", () => guest.seen.some((c) => c.kind === "stream_answer"));
    notes.push(["resposta", guest.seen.find((c) => c.kind === "stream_answer")]);
    guest.room.stream_started(MEDIA.hash, MEDIA.bytes, "filme.mkv");
    guest.room.stream_progress(JSON.stringify({
      cached_bytes: 10, total_bytes: 100, transfer_bps: 5, link_bps: null, buffered_ahead_bytes: 3,
      reconnecting: false, complete: false, cached_ranges: [[0, 100]],
    }));
    await until("andamento", () => host.view().guest_stream_progress);
    snap(notes, "transmitindo", host, guest);
    guest.act("request_subtitle", 0);
    await until("legenda", () => guest.seen.some((c) => c.kind === "subtitle_failed"));
    guest.act("stop_stream");
    await until("fim da transmissão", () => host.seen.some((c) => c.kind === "stream_stop"));
    load(guest);
    await until("prontos de novo", settled);

    guest.sockets.get("it").close();
    await until("queda", () => !guest.view().connected);
    await until("volta", joined);
    await until("prontos depois da queda", settled);
    await sleep(300);
    snap(notes, "voltou", host, guest);

    const saved = [host.room.secret(), ...host.room.words(), host.room.room(), host.room.resume_key()];
    host.stop();
    host = new HostPage(hostFrom.WebHost.restore("Ana no Firefox", ...saved));
    pages.push(host);
    load(host);
    await until("anfitrião de volta", joined);
    if (host.view().code !== code) throw new Error("código mudou");
    await until("prontos com o anfitrião de volta", settled);
    host.act("play");
    await together("tocando de novo");
    host.act("leave");
    await until("fim", () => guest.view().ended);
    snap(notes, "fim", host, guest);
    return notes;
  } finally {
    for (const page of pages) page.stop();
  }
}

const builds = { rust, blood };
const pairs = [["rust", "rust"], ["blood", "blood"], ["blood", "rust"], ["rust", "blood"]];
const results = await Promise.all(pairs.map(async ([host, guest]) => {
  try {
    return await scenario(builds[host], builds[guest]);
  } catch (error) {
    return error;
  }
}));
let bad = false;
pairs.forEach(([host, guest], i) => {
  const label = `${host} host, ${guest} guest`;
  if (results[i] instanceof Error) {
    bad = true;
    console.log(`FAILED ${label}: ${results[i].stack}`);
    return;
  }
  const wrong = [];
  if (Array.isArray(results[0])) {
    results[i].forEach(([step, value], n) => {
      const [a, b] = [results[0][n][1], value].map((each) => JSON.stringify(each));
      if (a === b) return;
      const keys = Object.keys({ ...results[0][n][1], ...value }).filter((key) => (
        JSON.stringify(results[0][n][1][key]) !== JSON.stringify(value[key])
      ));
      wrong.push(`${step}: ${keys.map((key) => `${key} ${JSON.stringify(results[0][n][1][key])} -> ${JSON.stringify(value[key])}`).join("; ")}`);
    });
  }
  bad ||= wrong.length > 0;
  console.log(`${wrong.length ? "FAILED" : "ok"} ${label}: ${results[i].length} views${wrong.map((w) => `\n  ${w}`).join("")}`);
});
process.exit(bad ? 1 : 0);
