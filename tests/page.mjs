import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { createHash } from "node:crypto";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [pageDir, savedPath, filmDir, native] = process.argv.slice(2, 6).map((path) => resolve(path));
const recording = process.argv[6] === "--record";
const saved = recording ? {} : JSON.parse(readFileSync(savedPath, "utf8"));
const page = await import(pathToFileURL(join(pageDir, "pkg/sync2gether_web.js")).href);
await page.default(readFileSync(join(pageDir, "pkg/sync2gether_web.wasm")));

const failures = [];
const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");

function plain(value) {
  if (value instanceof Uint8Array) return `${value.length}:${digest(value)}`;
  if (ArrayBuffer.isView(value)) return Array.from(value);
  if (typeof value === "string" && /^[[{]/.test(value)) {
    try { return JSON.parse(value); } catch {}
  }
  return value;
}

function sorted(value) {
  if (Array.isArray(value)) return value.map(sorted);
  if (value === null || typeof value !== "object") return value === undefined ? "undefined" : value;
  return Object.fromEntries(Object.keys(value).sort().map((key) => [key, sorted(value[key])]));
}

function outcome(run) {
  try {
    return JSON.stringify(sorted(plain(run())), (_, v) => (v === Infinity ? "Infinity" : v));
  } catch (error) {
    if (error instanceof WebAssembly.RuntimeError) return `trap ${error.message}`;
    return `error ${error.message}`;
  }
}

function random(seed) {
  let state = seed >>> 0;
  return (limit) => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) % limit;
  };
}

const EVERY = 100;
const seen = new Set();

function known(label, answer) {
  seen.add(label);
  if (recording) saved[label] = answer;
  else if (JSON.stringify(saved[label]) !== JSON.stringify(answer)) return false;
  return true;
}

class Trail {
  constructor(label, item) {
    Object.assign(this, { label, item, steps: [], marks: [], count: 0, hash: createHash("sha256") });
  }

  call(name, ...args) {
    let last;
    const answer = outcome(() => {
      last = this.item[name](...args);
      return last;
    });
    this.count += 1;
    this.steps.push(`${name}(${args.map((a) => (ArrayBuffer.isView(a) ? `<${a.length}>` : a)).join(", ")}) = ${answer.slice(0, 200)}`);
    this.hash.update(`${answer}\n`);
    if (this.count % EVERY === 0) this.marks.push(this.hash.copy().digest("hex").slice(0, 8));
    return last;
  }

  free() {
    this.item.free();
    this.marks.push(this.hash.digest("hex").slice(0, 8));
    if (known(this.label, this.marks.join(" "))) return;
    failures.push(this.label);
    const expected = String(saved[this.label]).split(" ");
    const at = this.marks.findIndex((mark, i) => mark !== expected[i]);
    console.log(`${this.label}: first difference in calls ${at * EVERY + 1} to ${(at + 1) * EVERY}\n  ${this.steps.slice(at * EVERY, at * EVERY + 6).join("\n  ")}`);
  }
}

function mseIndex(count, next) {
  const bytes = new Uint8Array(4 + count * 12);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, count);
  let at = 0;
  for (let i = 0; i < count; i += 1) {
    const length = 1000 + next(7000);
    view.setBigUint64(4 + i * 12, BigInt(at));
    view.setUint32(12 + i * 12, length);
    at += length;
  }
  return [bytes, at / 1000];
}

function plans(seed) {
  const next = random(seed);
  const [index, seconds] = mseIndex(1 + next(400), next);
  const budget = [0, 40, 90, 500][next(4)] * 1024 * 1024;
  const plan = new Trail(`plan ${seed}`, new page.MseDownloadPlan(index, budget));
  const flying = [];
  for (let i = 0; i < 260; i += 1) {
    const time = next(1000) / 990 * seconds;
    switch (next(16)) {
      case 0: plan.call("seek", time); break;
      case 1: plan.call("set_playhead", time); break;
      case 2: plan.call("failed", next(400)); break;
      case 3: plan.call("forget", next(500)); break;
      case 4: if (next(8) === 0) plan.call("switch_track"); else plan.call("cancel"); break;
      case 5: plan.call("set_budget", next(200) * 1024 * 1024); break;
      case 6: plan.call("set_prefetch", next(4) !== 0); break;
      case 7: plan.call("wait_seconds", time, next(3) === 0 ? 0 : next(40_000_000)); break;
      case 8: plan.call("progress", next(2 ** 31), next(9_000_000), next(2) === 0); break;
      case 9: plan.call("hydrate", next(450), next(9_000_000)); break;
      case 10: {
        const at = next(400);
        if (next(4) === 0) plan.call("skip", at);
        for (const name of ["is_skipped", "is_stored", "is_in_flight"]) plan.call(name, at);
        plan.call("segment_at", time);
        break;
      }
      default:
        flying.push(...(plan.call("next_requests") ?? []));
        if (flying.length > 0) plan.call("received", flying.splice(next(flying.length), 1)[0], 200_000 + next(4_000_000));
    }
    for (const name of ["len", "playhead", "in_flight", "complete"]) plan.call(name);
  }
  plan.free();
  return plan.count;
}

const HEADER = 14;
const PIECE = 16 * 1024 - HEADER;

function fragments(kind, index, payload) {
  const list = [];
  for (let at = 0; at === 0 || at < payload.length; at += PIECE) {
    const data = payload.subarray(at, at + PIECE);
    const bytes = new Uint8Array(HEADER + data.length);
    const view = new DataView(bytes.buffer);
    bytes[1] = kind;
    view.setUint32(2, index);
    view.setUint32(6, at);
    view.setUint32(10, payload.length);
    bytes.set(data, HEADER);
    list.push(bytes);
  }
  return list;
}

function requests(bytes) {
  const list = [];
  for (let at = 0; at < bytes.length;) {
    const size = { 1: 1, 2: 5, 3: 1, 4: 1, 5: 2, 6: 6 }[bytes[at]];
    list.push(bytes.slice(at, at + size));
    at += size;
  }
  return list;
}

function film(size, seed) {
  const bytes = new Uint8Array(size);
  const next = random(seed);
  for (let i = 0; i < size; i += 1) bytes[i] = next(256);
  return bytes;
}

const shared = film(9 * 256 * 1024 + 12345, 7);

function hashed(bytes) {
  const hasher = new page.FileHasher();
  for (let at = 0; at < bytes.length; at += 100_003) hasher.update(bytes.subarray(at, at + 100_003));
  const out = [hasher.finish(), hasher.digest(), hasher.take_hash_table()];
  hasher.free();
  return out;
}

const [media, tableDigest, table] = hashed(shared);

function fetching(seed) {
  const next = random(seed);
  const budget = [0, 2, 8, 64][next(4)] * 256 * 1024;
  const CHUNK = 256 * 1024;
  const client = new Trail(`client ${seed}`, new page.WebStreamClient(shared.length, CHUNK, tableDigest, budget));
  let wire = [];
  const take = () => {
    const asked = client.call("take_requests");
    for (const request of asked ? requests(asked) : []) {
      if (request[0] === 3) wire = [];
      else if (request[0] === 1) wire.push(...fragments(1, 0, table));
      else {
        const index = new DataView(request.buffer).getUint32(1);
        const data = shared.slice(index * CHUNK, (index + 1) * CHUNK);
        if (next(12) === 0) data[next(data.length)] ^= 1;
        wire.push(...fragments(2, index, data));
      }
    }
  };
  for (let i = 0; i < 400; i += 1) {
    take();
    const at = next(shared.length + 1000);
    const index = next(11);
    switch (next(60)) {
      case 0: client.call("reset_transport"); wire = []; break;
      case 1: client.call("mark_disk_cached", new Uint32Array([index, next(11)])); break;
      case 2: client.call("unmark_disk_cached", index); break;
      case 3: client.call("hydrate_chunk", index, shared.slice(index * CHUNK, (index + 1) * CHUNK)); break;
      case 4: client.call("fail_in_flight", index % 10); break;
      case 5: client.call("get_chunk", index); break;
      case 6: client.call("missing_disk_chunk", at, at + next(600_000)); break;
      case 7: client.call("on_message", new Uint8Array(next(20))); break;
      case 8: client.call("take_verified_indices"); break;
      case 9: wire.splice(next(wire.length + 1), 1); break;
      case 10: client.call("set_hash_table", next(2) ? table : table.slice(1)); break;
      case 11: case 12: case 13: client.call("read", at, next(2) ? Number.MAX_SAFE_INTEGER : at + next(700_000)); break;
      case 14: client.call("progress", next(1e6), next(2) === 0); break;
      case 15: client.call("set_speeds", Array.from({ length: next(6) }, () => next(20_000_000))); break;
      default: for (let n = 0; n < 5 && wire.length > 0; n += 1) client.call("on_message", wire.shift());
    }
    for (const name of ["ready", "error", "received_bytes", "ahead_bytes", "in_flight_indices"]) client.call(name);
  }
  client.call("progress", 0, false);
  client.call("hash_table_bytes");
  client.free();
  return client.count;
}

function serving(seed) {
  const next = random(seed);
  const remuxes = next(2) === 0;
  const server = new Trail(`server ${seed}`, new page.WebStreamServer(shared.length, 256 * 1024, table.slice(), remuxes, next(5) !== 0));
  const path = [];
  let clock = 0;
  let arrived = 0;
  const receipt = () => {
    for (let n = next(path.length + 1); n > 0; n -= 1) arrived += path.shift();
    const bytes = new Uint8Array(11);
    const view = new DataView(bytes.buffer);
    bytes[0] = 7;
    view.setBigUint64(1, BigInt(next(40) === 0 ? 2 ** 40 : arrived));
    view.setUint16(9, next(20) === 0 ? 65535 : next(60));
    return bytes;
  };
  const ask = () => {
    const kind = 1 + next(6);
    const bytes = new Uint8Array(next(20) === 0 ? 3 : { 1: 1, 2: 5, 3: 1, 4: 1, 5: 2, 6: 6 }[kind]);
    bytes[0] = kind === 3 && next(6) !== 0 ? 1 : kind;
    if (bytes.length > 1) bytes[bytes.length - 1] = next(12);
    return bytes;
  };
  for (let i = 0; i < 300; i += 1) {
    clock += next(60) === 0 ? next(25_000) : next(120);
    for (let n = next(3); n > 0; n -= 1) server.call("on_request", ask(), clock);
    if (next(4) !== 0) server.call("on_request", receipt(), clock);
    const action = JSON.parse(server.call("next_action") ?? "null");
    if (action && next(15) !== 0) {
      const [index] = mseIndex(5, next);
      const data = film(next(60_000), i);
      const fail = next(5) === 0;
      if (action.kind === "read_chunk") fail ? server.call("fail_chunk", action.index) : server.call("provide_chunk", action.index, data);
      if (action.kind === "remux_index") fail ? server.call("fail_mse_index") : server.call("provide_mse_index", index);
      if (action.kind === "remux_init") fail ? server.call("fail_mse_init", action.track) : server.call("provide_mse_init", action.track, data);
      if (action.kind === "remux_segment") {
        if (fail) server.call("fail_mse_segment", action.track, action.segment);
        else server.call("provide_mse_segment", action.track, action.segment, data);
      }
    }
    const least = next(3) === 0 ? null : next(60);
    for (let n = next(24); n > 0; n -= 1) {
      const piece = server.call("take_fragment", clock, least);
      if (piece) path.push(piece.length);
    }
    for (const name of ["has_outgoing", "sent_bytes", "need", "take_cancel", "unique_chunks", "total_chunks"]) server.call(name);
    server.call("is_stalled", clock);
  }
  server.free();
  return server.count;
}

function same(label, run) {
  const text = outcome(run);
  const answer = text.length > 400 ? `${text.length}:${digest(text)}` : text;
  if (known(label, answer)) return;
  failures.push(label);
  console.log(`${label}\n  expected ${saved[label]}\n  got      ${answer}`);
}

let calls = 0;
for (let seed = 1; seed <= 40; seed += 1) calls += plans(seed);
for (let seed = 1; seed <= 25; seed += 1) calls += fetching(seed);
for (let seed = 1; seed <= 40; seed += 1) calls += serving(seed);
console.log(`${calls} calls on plans, clients and servers`);

for (const size of [0, 1, 256 * 1024, shared.length]) {
  for (const part of [0, 1, 2]) same(`hash ${size} ${part}`, () => hashed(shared.subarray(0, size))[part]);
}
same("chunk size", () => page.FileHasher.chunk_size());

const encode = (text) => new TextEncoder().encode(text);
const srt = "\ufeff1\r\n00:00:01,000 --> 00:00:04,000\r\n<i>Olá</i> &amp; tchau\r\n\r\n2\r\n00:00:06,5 --> 01:00:09,500\r\nSegunda\r\n";
for (const text of [srt, "", "nada", "WEBVTT\n\n00:01.000 --> 00:02.000\nOi\n", "x".repeat(1 << 20), `${"x".repeat(1 << 20)}y`]) {
  same(`subtitle ${text.length}`, () => page.parse_subtitle(encode(text)));
}
same("latin subtitle", () => page.parse_subtitle(new Uint8Array([...encode("1\n00:00:01,000 --> 00:00:02,000\nn"), 0xe3, 0x6f])));
for (const delay of [0, 500, -1500, 90_000_000, -90_000_000]) {
  same(`shift ${delay}`, () => page.shift_subtitle(page.parse_subtitle(encode(srt)), delay));
}

const scratch = mkdtempSync(join(tmpdir(), "sync2gether-films-"));
for (const name of readdirSync(filmDir)) {
  const path = join(filmDir, name);
  const bytes = readFileSync(path);
  const readAt = (at, size) => new Uint8Array(bytes.subarray(at, at + size));
  const folder = join(scratch, name);
  mkdirSync(folder);
  const said = execFileSync(native, ["--film", path, folder], { encoding: "utf8" }).split("\n");
  const fact = (kind) => said.find((line) => line.startsWith(`${kind} `))?.slice(kind.length + 1);
  let remuxer;
  try { remuxer = page.WasmMkvRemuxer.open(bytes.length, readAt); } catch (error) {
    if (String(error.message ?? error) !== fact("refused")) failures.push(`film ${name}: ${error.message ?? error}, not ${fact("refused")}`);
    continue;
  }
  const equal = (file, made) => {
    if (!existsSync(join(folder, file)) || !readFileSync(join(folder, file)).equals(Buffer.from(made))) failures.push(`film ${name}: ${file}`);
  };
  if (remuxer.mse_info() !== fact("mse") || remuxer.skipped_audio_codecs() !== fact("skipped")) failures.push(`film ${name}: mse`);
  const info = JSON.parse(remuxer.mse_info());
  equal("index", remuxer.encoded_index());
  for (const track of [...info.audio_tracks.keys(), 255]) {
    equal(`init-${track}`, remuxer.init_segment(track));
    for (let i = 0; i < Math.min(info.segments, 20); i += 1) equal(`segment-${track}-${i}`, remuxer.media_segment(track, i));
    if (outcome(() => remuxer.media_segment(track, info.segments)) !== outcome(() => { throw new Error("Segmento fora do intervalo."); })) failures.push(`film ${name}: past the end`);
  }
  remuxer.free();
}
rmSync(scratch, { recursive: true });
console.log(`${readdirSync(filmDir).length} films`);

same("bad link", () => new page.WebGuest("nada", "x"));
for (const label of Object.keys(saved)) if (!seen.has(label)) failures.push(`${label}: not asked`);
if (recording) writeFileSync(savedPath, `${JSON.stringify(saved, null, 1)}\n`);
if (failures.length > 0) {
  console.log(`FAILED ${failures.length}: ${failures.slice(0, 12).join(", ")}`);
  process.exit(1);
}
console.log("ok the page gives the recorded answers");
