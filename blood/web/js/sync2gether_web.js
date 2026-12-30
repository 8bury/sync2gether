const NOTHING = -1;
const REFUSED = -2;
const BLOCK = 64 * 1024;
const BLOCKS = 16;
const EMPTY = new Uint8Array(0);
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const films = new Map();

let wasm = null;
let stash = 0n;
let starting = null;
let nextFilm = 1;

const memory = () => new Uint8Array(wasm.memory.buffer);
const whole = (value) => Math.min(Number.MAX_SAFE_INTEGER, Math.max(0, Math.trunc(Number(value) || 0)));
const text = (value) => (value === undefined || value === null ? null : String(value));

function filmRead(slot, at, out, size) {
  const film = films.get(slot);
  if (!film) return 0;
  let done = 0;
  while (done < size && at + done < film.size) {
    const start = Math.floor((at + done) / BLOCK) * BLOCK;
    let block = film.blocks.get(start);
    if (block) {
      film.blocks.delete(start);
    } else {
      try {
        block = new Uint8Array(film.readAt(start, Math.min(BLOCK, film.size - start)));
      } catch {
        return done;
      }
      if (film.blocks.size >= BLOCKS) film.blocks.delete(film.blocks.keys().next().value);
    }
    film.blocks.set(start, block);
    const from = at + done - start;
    const piece = block.subarray(from, Math.min(block.length, from + size - done));
    if (piece.length === 0) break;
    memory().set(piece, (out >>> 0) + done);
    done += piece.length;
  }
  return done;
}

async function compile(url, imports) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return WebAssembly.instantiate(await response.arrayBuffer(), imports);
}

async function load(source) {
  const page = typeof window !== "undefined" || source !== undefined;
  const bridge = page ? (await import("./sodium.js")).cryptoImports(memory) : {};
  const refuse = (name) => () => { throw new Error(`Função indisponível: ${name}`); };
  const known = { ...bridge, web_film_read: filmRead };
  const env = new Proxy(known, { get: (target, name) => target[name] ?? refuse(String(name)) });
  const imports = { env };
  const { instance } = source === undefined
    ? await compile(new URL("sync2gether_web.wasm", import.meta.url), imports)
    : await WebAssembly.instantiate(source, imports);
  wasm = instance.exports;
  wasm.__wasm_call_ctors?.();
  stash = wasm.web_stash_new();
  return wasm;
}

export default function init(source) {
  starting ??= load(source).catch((error) => {
    starting = null;
    throw error;
  });
  return starting;
}

function lend(values, run) {
  const held = [];
  try {
    const args = values.flatMap((value) => {
      const bytes = value ?? EMPTY;
      if (bytes.length === 0) return [0, 0];
      const at = wasm.blood_alloc(bytes.length, 16) >>> 0;
      if (at === 0) throw new Error("Memória insuficiente.");
      held.push([at, bytes.length]);
      memory().set(bytes, at);
      return [at, bytes.length];
    });
    return run(...args);
  } finally {
    for (const [at, size] of held) wasm.blood_free(at, size);
  }
}

function collect(size) {
  if (size <= 0) return new Uint8Array(0);
  const at = wasm.blood_alloc(size, 16) >>> 0;
  if (at === 0) throw new Error("Memória insuficiente.");
  try {
    wasm.web_stash_read(stash, at, size);
    return memory().slice(at, at + size);
  } finally {
    wasm.blood_free(at, size);
  }
}

function settle(status) {
  if (status <= REFUSED) throw new Error(decoder.decode(collect(REFUSED - status)));
  return status;
}

const reply = (status) => (settle(status) === NOTHING ? undefined : collect(status));
const written = (status) => {
  const bytes = reply(status);
  return bytes && decoder.decode(bytes);
};
const numbers = (bytes) => new Uint32Array(bytes.buffer, 0, bytes.length >> 2);
const float = (bytes) => bytes && new DataView(bytes.buffer).getFloat64(0, true);

class Held {
  #handle;
  #kind;

  constructor(kind, handle) {
    this.#kind = kind;
    this.#handle = handle;
  }

  get handle() {
    if (this.#handle === 0n) throw new Error("Objeto já liberado.");
    return this.#handle;
  }

  free() {
    if (this.#handle === 0n) return;
    wasm[`web_${this.#kind}_free`](this.#handle);
    this.#handle = 0n;
  }

  ask(kind, args = {}, data = null) {
    return lend([encoder.encode(JSON.stringify({ kind, ...args })), data], (...at) => (
      settle(wasm[`web_${this.#kind}`](this.handle, stash, ...at))
    ));
  }

  bytes(kind, args, data) {
    const status = this.ask(kind, args, data);
    return status === NOTHING ? undefined : collect(status);
  }

  text(kind, args, data) {
    const bytes = this.bytes(kind, args, data);
    return bytes && decoder.decode(bytes);
  }

  flag(kind, args, data) {
    return this.ask(kind, args, data) === 1;
  }
}

function opened(handle, status) {
  if (handle === 0n) throw new Error(status ?? "Não foi possível abrir.");
  return handle;
}

function openWith(name, spec) {
  const handle = lend([encoder.encode(JSON.stringify(spec))], (at, size) => wasm[name](at, size, stash));
  return opened(handle, handle === 0n ? refusal() : undefined);
}

function refusal() {
  const size = wasm.web_stash_len(stash);
  return decoder.decode(collect(size));
}

class Room extends Held {
  start(now) { this.ask("start", { now }); }
  tick(now) { this.ask("tick", { now }); }
  leave(now) { this.ask("leave", { now }); }
  play(now) { this.ask("play", { now }); }
  pause(now) { this.ask("pause", { now }); }
  seek(position, now) { if (Number.isFinite(position)) this.ask("seek", { position, now }); }
  generation() { return this.ask("generation"); }
  player_status(status, now) { this.ask("player_status", { now }, encoder.encode(status)); }
  player_prepared(token, now) { this.ask("player_prepared", { token, now }); }
  player_started(token, at, now) { this.ask("player_started", { token, at, now }); }
  player_missed(token, now) { this.ask("player_missed", { token, now }); }
  player_error(error, now) { this.ask("player_error", { error: String(error), now }); }
  take_commands() { return this.text("take_commands"); }
  view() { return this.text("view"); }
}

export class WebGuest extends Room {
  constructor(code, name) {
    super("guest", openWith("web_guest_new", { code, name }));
  }

  socket_open(now) { this.ask("socket_open", { now }); }
  socket_data(bytes, now) { this.ask("socket_data", { now }, bytes); }
  socket_closed(now) { this.ask("socket_closed", { now }); }
  set_media(hash, bytes, fileName) {
    return this.ask("set_media", { hash: text(hash), bytes: whole(bytes), file_name: text(fileName) });
  }

  set_loading(fileName, done, total) {
    this.ask("set_loading", { file_name: text(fileName), done: whole(done), total: whole(total) });
  }

  resume_key() { return this.bytes("resume_key"); }
  take_output() { return this.bytes("take_output"); }
  stream_offer(id, sdp, now) { return this.flag("stream_offer", { id, sdp, now }); }
  stream_started(hash, bytes, fileName) {
    return this.ask("stream_started", { hash, bytes: whole(bytes), file_name: fileName });
  }

  stream_progress(progress) { this.ask("stream_progress", {}, encoder.encode(progress)); }
  stop_stream(now) { this.ask("stop_stream", { now }); }
  request_subtitle(track, now) { this.ask("request_subtitle", { track, now }); }
  resume_with(key) { this.ask("resume_with", {}, key); }
  go_episode(id, now) { return this.flag("go_episode", { id: whole(id), now }); }
  cancel_countdown(now) { return this.flag("cancel_countdown", { now }); }
  react(face, now) { return this.flag("react", { face, now }); }
  say(words, now) { return this.flag("say", { text: String(words), now }); }
  set_local_files(files) { this.ask("set_local_files", {}, encoder.encode(files)); }
  local_file_hashed(local, hash) { this.ask("local_file_hashed", { local: whole(local), hash: text(hash) }); }
  current_awaits_hash() { return this.flag("current_awaits_hash"); }
  next_to_hash() {
    const local = this.ask("next_to_hash");
    return local === NOTHING ? undefined : local;
  }
}

export class WebHost extends Room {
  constructor(name, saved = {}) {
    super("host", openWith("web_host_new", {
      name,
      secret: text(saved.secret),
      words: saved.words ?? [],
      room: text(saved.room),
      resume_keys: Array.from(saved.keys ?? []),
    }));
  }

  static restore(name, secret, word0, word1, room, keys) {
    return new WebHost(name, { secret, words: [word0, word1], room, keys });
  }

  control_open(now) { this.ask("control_open", { now }); }
  control_data(bytes, now) { this.ask("control_data", { now }, bytes); }
  control_closed(now) { this.ask("control_closed", { now }); }
  accept_open(id, now) { this.ask("accept_open", { id, now }); }
  accept_data(id, bytes, now) { this.ask("accept_data", { id, now }, bytes); }
  accept_closed(id, now) { this.ask("accept_closed", { id, now }); }
  set_media(hash, bytes, fileName, now) {
    return this.ask("set_media", { hash: text(hash), bytes: whole(bytes), file_name: text(fileName), now });
  }

  set_loading(fileName, done, total, now) {
    this.ask("set_loading", { file_name: text(fileName), done: whole(done), total: whole(total), now });
  }

  use_index(index) { this.ask("use_index", {}, index); }
  key_before(position) { return float(this.bytes("key_before", { position: Number(position) || 0 })); }
  take_control_output() { return this.bytes("take_control_output"); }
  take_accept_output(id) { return this.bytes("take_accept_output", { id }); }
  room() { return this.text("room"); }
  secret() { return this.text("secret"); }
  words() { return this.bytes("words"); }
  resume_keys() { return this.bytes("resume_keys"); }
  set_stream_capability(webStream, webRemux, now) {
    this.ask("set_stream_capability", { web_stream: Boolean(webStream), web_remux: Boolean(webRemux), now });
  }

  stream_answer(answer, now) { return this.flag("stream_answer", { now }, encoder.encode(answer)); }
  stream_over(id, now) { this.ask("stream_over", { id: whole(id), now }); }
  stop_stream(id, now) { this.ask("stop_stream", { id: whole(id), now }); }
  end_stream(now) { this.ask("end_stream", { now }); }
  react(face, now) { return this.flag("react", { face, now }); }
  say(words, now) { return this.flag("say", { text: String(words), now }); }
  set_name(name, now) { this.ask("set_name", { name: String(name), now }); }
}

export class FileHasher extends Held {
  constructor() { super("hasher", wasm.web_hasher_new()); }
  static chunk_size() { return wasm.web_chunk_size() >>> 0; }
  update(data) { lend([data], (at, size) => wasm.web_hasher_update(this.handle, at, size)); }
  finish() { return written(wasm.web_hasher_finish(this.handle, stash)); }
  digest() { return written(wasm.web_hasher_take(this.handle, stash, 1)); }
  take_hash_table() { return reply(wasm.web_hasher_take(this.handle, stash, 0)); }
}

export class WebStreamClient extends Held {
  constructor(fileSize, chunkSize, digest, budget) {
    super("fetcher", openWith("web_fetcher_new", {
      file_size: whole(fileSize), chunk_size: chunkSize >>> 0, digest: String(digest), budget: whole(budget),
    }));
  }

  on_message(bytes) { this.ask("on_message", {}, bytes); }
  take_requests() { return this.bytes("take_requests"); }
  read(start, end) { return this.bytes("read", { start: whole(start), end: whole(end) }); }
  ready() { return this.flag("ready"); }
  error() { return this.text("error"); }
  file_size() { return float(this.bytes("file_size")); }
  received_bytes() { return float(this.bytes("received_bytes")); }
  ahead_bytes() { return float(this.bytes("ahead_bytes")); }
  set_speeds(speeds) { this.ask("set_speeds", { speeds: Array.from(speeds, (value) => whole(value)) }); }
  reset_transport() { this.ask("reset_transport"); }
  progress(bps, reconnecting) {
    return this.text("progress", { transfer_bps: whole(bps), reconnecting: Boolean(reconnecting) });
  }

  set_hash_table(bytes) { return this.flag("set_hash_table", {}, bytes); }
  hash_table_bytes() { return this.bytes("hash_table_bytes"); }
  mark_disk_cached(indices) { this.ask("mark_disk_cached", { indices: Array.from(indices) }); }
  is_disk_cached(index) { return this.flag("is_disk_cached", { index }); }
  unmark_disk_cached(index) { this.ask("unmark_disk_cached", { index }); }
  hydrate_chunk(index, bytes) { return this.flag("hydrate_chunk", { index }, bytes); }
  take_verified_indices() { return numbers(this.bytes("take_verified_indices")); }
  get_chunk(index) { return this.bytes("get_chunk", { index }); }
  missing_disk_chunk(start, end) {
    const index = this.ask("missing_disk_chunk", { start: whole(start), end: whole(end) });
    return index === NOTHING ? undefined : index;
  }

  in_flight_indices() { return numbers(this.bytes("in_flight_indices")); }
  fail_in_flight(index) { this.ask("fail_in_flight", { index }); }
}

export class WebStreamServer extends Held {
  constructor(fileSize, chunkSize, hashTable, remuxes, windowed = true) {
    super("server", lend([hashTable], (at, size) => (
      wasm.web_server_new(whole(fileSize), chunkSize, at, size, remuxes ? 1 : 0, windowed ? 1 : 0)
    )));
  }

  on_request(bytes, now) { this.ask("on_request", { now: Number(now) || 0 }, bytes); }
  next_action() { return this.text("next_action"); }
  provide_chunk(index, data) { this.ask("provide_chunk", { index }, data); }
  fail_chunk(index) { this.ask("fail_chunk", { index }); }
  provide_mse_index(data) { this.ask("provide_mse_index", {}, data); }
  fail_mse_index() { this.ask("fail_mse_index"); }
  provide_mse_init(track, data) { this.ask("provide_mse_init", { track }, data); }
  fail_mse_init(track) { this.ask("fail_mse_init", { track }); }
  provide_mse_segment(track, segment, data) { this.ask("provide_mse_segment", { track, segment }, data); }
  fail_mse_segment(track, segment) { this.ask("fail_mse_segment", { track, segment }); }
  take_fragment(now, least) {
    return this.bytes("take_fragment", { now: Number(now) || 0, least: least === null || least === undefined ? null : whole(least) });
  }

  has_outgoing() { return this.flag("has_outgoing"); }
  sent_bytes() { return float(this.bytes("sent_bytes")); }
  need() {
    const seconds = this.ask("need");
    return seconds === NOTHING ? null : seconds;
  }

  is_stalled(now) { return this.flag("is_stalled", { now: Number(now) || 0 }); }
  take_cancel() { return this.flag("take_cancel"); }
  unique_chunks() { return this.ask("unique_chunks"); }
  total_chunks() { return this.ask("total_chunks"); }
}

export class MseDownloadPlan extends Held {
  constructor(index, budget) {
    const handle = lend([index], (at, size) => wasm.web_plan_new(at, size, whole(budget), stash));
    super("plan", opened(handle, handle === 0n ? refusal() : undefined));
  }

  ask(kind, args = {}) {
    return lend([encoder.encode(JSON.stringify({ kind, ...args }))], (at, size) => (
      settle(wasm.web_plan(this.handle, stash, at, size))
    ));
  }

  len() { return this.ask("len"); }
  is_empty() { return this.len() === 0; }
  playhead() { return this.ask("playhead"); }
  segment_at(seconds) { return this.ask("segment_at", { seconds: Number(seconds) || 0 }); }
  set_prefetch(enabled) { this.ask("set_prefetch", { enabled: Boolean(enabled) }); }
  set_playhead(seconds) { this.ask("set_playhead", { seconds: Number(seconds) || 0 }); }
  seek(seconds) { return this.flag("seek", { seconds: Number(seconds) || 0 }); }
  next_requests() { return numbers(this.bytes("next_requests")); }
  in_flight() { return this.ask("in_flight"); }
  is_in_flight(segment) { return this.flag("is_in_flight", { segment }); }
  is_stored(segment) { return this.flag("is_stored", { segment }); }
  received(segment, bytes) { return numbers(this.bytes("received", { segment, bytes: whole(bytes) })); }
  hydrate(segment, bytes) { return this.received(segment, bytes); }
  forget(segment) { this.ask("forget", { segment }); }
  failed(segment) { this.ask("failed", { segment }); }
  skip(segment) { this.ask("skip", { segment }); }
  is_skipped(segment) { return this.flag("is_skipped", { segment }); }
  cancel() { this.ask("cancel"); }
  switch_track() { this.ask("switch_track"); }
  set_budget(budget) { return numbers(this.bytes("set_budget", { budget: whole(budget) })); }
  complete() { return this.flag("complete"); }
  wait_seconds(position, bps) {
    return float(this.bytes("wait_seconds", { position: Number(position) || 0, transfer_bps: whole(bps) }));
  }

  progress(total, bps, reconnecting) {
    return this.text("progress", {
      total_bytes: whole(total), transfer_bps: whole(bps), reconnecting: Boolean(reconnecting),
    });
  }
}

export class WasmMkvRemuxer extends Held {
  #film;

  constructor(film, handle) {
    super("remuxer", handle);
    this.#film = film;
  }

  static open(fileSize, readAt) {
    const film = nextFilm++;
    films.set(film, { size: whole(fileSize), readAt, blocks: new Map() });
    try {
      const handle = wasm.web_remuxer_open(film, whole(fileSize), stash);
      return new WasmMkvRemuxer(film, opened(handle, handle === 0n ? refusal() : undefined));
    } catch (error) {
      films.delete(film);
      throw error;
    }
  }

  free() {
    films.delete(this.#film);
    super.free();
  }

  mse_info() { return written(wasm.web_remuxer_about(this.handle, stash, 0)); }
  skipped_audio_codecs() { return written(wasm.web_remuxer_about(this.handle, stash, 1)); }
  encoded_index() { return reply(wasm.web_remuxer_about(this.handle, stash, 2)); }
  init_segment(track) { return reply(wasm.web_remuxer_init(this.handle, stash, track)); }
  media_segment(track, segment) { return reply(wasm.web_remuxer_segment(this.handle, stash, track, segment)); }
}

export function parse_subtitle(bytes) {
  return written(lend([bytes], (at, size) => wasm.web_subtitle_parse(at, size, stash)));
}

export function shift_subtitle(vtt, delayMs) {
  return written(lend([encoder.encode(vtt)], (at, size) => wasm.web_subtitle_shift(at, size, delayMs, stash)));
}
