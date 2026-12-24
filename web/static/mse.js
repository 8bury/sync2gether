import { MseDownloadPlan } from "./pkg/sync2gether_web.js";
import { SegmentStore, isMobileDevice } from "./segment-store.js";

const HEADER = 14;
const STATUS_OK = 0;
const OP_CANCEL = 3;
const OP_MSE_INDEX = 4;
const OP_MSE_INIT = 5;
const OP_MSE_SEGMENT = 6;
const NO_AUDIO_TRACK = 255;
const MAX_MSE_SEGMENT_BYTES = 96 * 1024 * 1024;
const EVICT_BEHIND_SECS = 20;
const LOCAL_BUDGET = 64 * 1024 * 1024;
const RATE_SMOOTHING = 0.2;
const MOBILE_FEED_AHEAD = 4;
const DESKTOP_FEED_AHEAD = 6;
const MOBILE_AHEAD_SECS = 24;
const DESKTOP_AHEAD_SECS = 36;
const MOBILE_AHEAD_BYTES = 24 * 1024 * 1024;
const DESKTOP_AHEAD_BYTES = 60 * 1024 * 1024;
const LEAST_AHEAD_BYTES = 16 * 1024 * 1024;
const MAX_SEGMENT_RETRIES = 3;
const MAX_CONTROL_RETRIES = 3;
const CONTROL_TIMEOUT_MS = 10000;
const SEGMENT_TIMEOUT_MS = 12000;
const MAX_TIMEOUT_BURST = 3;
const MAX_QUOTA_RETRIES = 4;
const MAX_STORE_MISSES = 3;
const SEEK_KEEP_SEGMENTS = 2;
const GAP_JUMP_SECS = 0.4;
const HOLE_JUMP_SECS = 1.5;
const HOLE_EDGE_SECS = 0.25;
const AHEAD_SEGMENTS = 64;
const EMPTY_IN_A_ROW = 3;
const WHOLE_SHARE = 0.6;

export function mediaSourceCtor() {
  if (typeof window === "undefined") return null;
  return window.MediaSource || window.ManagedMediaSource || null;
}

export function isMseSupported(mime) {
  const Ctor = mediaSourceCtor();
  return Boolean(Ctor && typeof Ctor.isTypeSupported === "function" && Ctor.isTypeSupported(mime));
}

function clock() {
  if (typeof performance !== "undefined" && typeof performance.now === "function") return performance.now();
  return Date.now();
}

function encodeCancel() {
  return new Uint8Array([OP_CANCEL]);
}

function encodeMseIndex() {
  return new Uint8Array([OP_MSE_INDEX]);
}

function encodeMseInit(track) {
  return new Uint8Array([OP_MSE_INIT, track & 0xff]);
}

function encodeMseSegment(track, segment) {
  const out = new Uint8Array(6);
  const view = new DataView(out.buffer);
  out[0] = OP_MSE_SEGMENT;
  out[1] = track & 0xff;
  view.setUint32(2, segment >>> 0, false);
  return out;
}

function decodeFragment(buffer) {
  if (buffer.byteLength < HEADER) return null;
  const view = new DataView(buffer);
  const ok = view.getUint8(0) === STATUS_OK;
  const kind = view.getUint8(1);
  const index = view.getUint32(2, false);
  const offset = view.getUint32(6, false);
  const total = view.getUint32(10, false);
  const data = new Uint8Array(buffer, HEADER);
  return { ok, kind, index, offset, total, data };
}

function decodeIndex(bytes) {
  if (bytes.byteLength < 4) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = view.getUint32(0, false);
  if (bytes.byteLength !== 4 + count * 12) return null;
  const out = [];
  for (let i = 0; i < count; i++) {
    const base = 4 + i * 12;
    const hi = view.getUint32(base, false);
    const lo = view.getUint32(base + 4, false);
    const startMs = hi * 4294967296 + lo;
    const durationMs = view.getUint32(base + 8, false);
    out.push({ startMs, durationMs });
  }
  return out;
}

function controlKey(kind, index) {
  return `${kind}:${index}`;
}

function boxAt(bytes, at, received) {
  if (at + 8 > received) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let size = view.getUint32(at, false);
  let head = 8;
  if (size === 1) {
    if (at + 16 > received) return null;
    size = view.getUint32(at + 8, false) * 4294967296 + view.getUint32(at + 12, false);
    head = 16;
  } else if (size === 0) {
    return null;
  }
  if (size < head || at + size > received) return null;
  const name = String.fromCharCode(bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]);
  return { total: size, name };
}

function pairEnd(bytes, from, received) {
  let at = from;
  while (true) {
    const box = boxAt(bytes, at, received);
    if (!box) return null;
    if (box.name === "moof") {
      const second = boxAt(bytes, at + box.total, received);
      if (!second || second.name !== "mdat") return null;
      return at + box.total + second.total;
    }
    if (box.name === "mdat") return null;
    at += box.total;
  }
}

export class MseController {
  constructor({
    answer,
    video,
    player,
    guest,
    send,
    fail,
    onTracksChange,
    preferredAudioTrack,
    ask,
    store,
    onStall,
    initialPosition,
  }) {
    this.answer = answer;
    this.mse = answer.mse;
    this.video = video;
    this.player = player;
    this.guest = guest;
    this.initialPosition = Math.max(0, Number(initialPosition) || 0);
    this.seedPosition = this.initialPosition;
    this.send = send;
    this.fail = fail;
    this.onTracksChange = onTracksChange;
    this.ask = ask;
    this.onStall = onStall;
    this.store = store || SegmentStore.memoryOnly(LOCAL_BUDGET);
    this.ownsStore = !store;

    const mobile = isMobileDevice();
    this.feedAhead = mobile ? MOBILE_FEED_AHEAD : DESKTOP_FEED_AHEAD;
    this.aheadSecs = mobile ? MOBILE_AHEAD_SECS : DESKTOP_AHEAD_SECS;
    this.aheadBytes = mobile ? MOBILE_AHEAD_BYTES : DESKTOP_AHEAD_BYTES;
    this.sampledBytes = 0;
    this.sampledMs = 0;

    this.tracks = Array.isArray(this.mse.audio_tracks) ? this.mse.audio_tracks : [];
    const preferred = typeof preferredAudioTrack === "function" ? preferredAudioTrack(this.tracks) : null;
    this.activeTrack = preferred !== null && preferred !== undefined && this.tracks.some((t) => t.index === preferred)
      ? preferred
      : (this.mse.default_audio !== null && this.mse.default_audio !== undefined
        ? this.mse.default_audio
        : NO_AUDIO_TRACK);

    this.segments = null;
    this.plan = null;
    this.budget = 0;
    this.initCache = new Map();
    this.awaiting = new Map();
    this.awaitingSentAt = new Map();
    this.controlRetries = new Map();
    this.inFlightSince = new Map();
    this.failures = new Map();
    this.storeMisses = new Map();
    this.writeFailures = new Set();
    this.assembly = null;
    this.reading = new Set();
    this.appended = new Set();
    this.queuedAppend = new Set();
    this.epoch = 0;
    this.transportEpoch = 0;
    this.receivedBytes = 0;
    this.rate = 0;
    this.started = false;
    this.closed = false;
    this.needInitAppend = true;
    this.clearAfterSwitch = false;
    this.endedSignaled = false;
    this.timeoutBurst = 0;
    this.stallReported = false;
    this.generation = null;
    this.restore = this.initialPosition > 0 ? { position: this.initialPosition } : null;
    this.restoreMetaHandler = null;
    this.lastGapJump = -1;
    this.switchingAudioTrack = false;
    this.switchFromSegment = -1;
    this.switchFromTime = 0;
    this.switchThroughSegment = -1;

    this.mediaSource = null;
    this.objectUrl = null;
    this.sourceBuffer = null;
    this.appendQueue = [];
    this.appendingSeg = null;
    this.appendingOp = null;
    this.liveQueued = new Map();
    this.liveBroken = new Set();
    this.opened = false;
    this.isManaged = false;
    this.streamingAllowed = true;
    this._msHandlers = [];

    this._onSeeking = () => this.onSeek();
    this._onTimeUpdate = () => this.pump();
    this.video.addEventListener("seeking", this._onSeeking);
    this.video.addEventListener("timeupdate", this._onTimeUpdate);
  }

  async onOpen() {
    if (this.closed) return;
    const epoch = ++this.transportEpoch;
    this.assembly = null;
    this.awaiting.clear();
    this.awaitingSentAt.clear();
    this.controlRetries.clear();
    this.inFlightSince.clear();
    this.failures.clear();
    this.timeoutBurst = 0;
    this.stallReported = false;
    if (!this.segments || !this.initCache.has(this.activeTrack)) {
      await this.hydrateFromStore();
      if (this.closed || epoch !== this.transportEpoch) return;
    }
    if (!this.segments) this.requestControl(OP_MSE_INDEX, 0, encodeMseIndex());
    if (!this.initCache.has(this.activeTrack)) {
      this.requestControl(OP_MSE_INIT, this.activeTrack, encodeMseInit(this.activeTrack));
    }
    this.schedule();
    this.maybeStart();
    this.pump();
  }

  onTransportLost() {
    if (this.closed) return;
    this.transportEpoch++;
    this.assembly = null;
    this.awaiting.clear();
    this.awaitingSentAt.clear();
    this.controlRetries.clear();
    this.inFlightSince.clear();
    this.failures.clear();
    this.timeoutBurst = 0;
    this.stallReported = false;
    try { this.plan?.cancel(); } catch {}
  }

  sourceToken() {
    const media = this.answer.media || {};
    return `${media.hash || ""}:${Number(media.bytes) || 0}`;
  }

  async cacheTrusted() {
    const token = this.sourceToken();
    let cached = null;
    try {
      cached = await this.store.getMeta("source");
    } catch {
      cached = null;
    }
    if (cached && cached.byteLength > 0) {
      let text = "";
      try {
        text = new TextDecoder().decode(cached);
      } catch {
        text = "";
      }
      if (text === token) return true;
    }
    try {
      await this.store.putMeta("source", new TextEncoder().encode(token));
    } catch {}
    return false;
  }

  async hydrateFromStore() {
    if (!await this.cacheTrusted()) return;
    if (this.closed) return;
    if (!this.segments) {
      const cached = await this.store.getMeta("index");
      if (cached && !this.closed) {
        const parsed = decodeIndex(cached);
        if (parsed && this.buildPlan(cached, parsed)) this.hydrateTrack(this.activeTrack);
      }
    }
    if (!this.initCache.has(this.activeTrack)) {
      const init = await this.store.getMeta(`init-${this.activeTrack}`);
      if (init && !this.closed) this.initCache.set(this.activeTrack, init);
    }
    if (this.closed) return;
    this.maybeStart();
    this.pump();
  }

  hydrateTrack(track) {
    if (!this.plan || typeof this.plan.hydrate !== "function") return;
    for (const item of this.store.listTrackSegments(track)) {
      try {
        this.plan.hydrate(item.segment, item.size);
      } catch {
        break;
      }
    }
  }

  buildPlan(payload, parsed) {
    try {
      this.budget = this.store.budget();
      this.plan = new MseDownloadPlan(payload, this.budget);
    } catch {
      this.fail("O índice de busca do filme é inválido.", true);
      return false;
    }
    this.segments = parsed;
    if (this.ownsStore) this.plan.set_prefetch(false);
    const position = this.seedPosition === null
      ? Number(this.video.currentTime) || 0
      : this.seedPosition;
    if (position > 0) this.plan.set_playhead(position);
    return true;
  }

  requestControl(kind, index, bytes) {
    const key = controlKey(kind, index);
    if (this.awaiting.has(key)) return;
    if (!this.send(bytes)) return;
    this.awaiting.set(key, bytes);
    this.awaitingSentAt.set(key, clock());
  }

  expects(kind, index) {
    if (kind === OP_MSE_SEGMENT) {
      const track = (index >>> 24) & 0xff;
      return Boolean(this.plan) && track === this.activeTrack && this.plan.is_in_flight(index & 0x00ffffff);
    }
    return this.awaiting.has(controlKey(kind, index));
  }

  onMessage(buffer) {
    if (this.closed) return;
    const frag = decodeFragment(buffer);
    if (!frag) {
      this.fail("O filme chegou com dados inválidos.", true);
      return;
    }
    if (!this.expects(frag.kind, frag.index)) return;
    this.noteFragment();
    this.receivedBytes += frag.data.byteLength;
    if (frag.kind === OP_MSE_SEGMENT) {
      this.inFlightSince.set(frag.index & 0x00ffffff, clock());
    } else {
      this.awaitingSentAt.set(controlKey(frag.kind, frag.index), clock());
    }
    if (!frag.ok) {
      this.fragmentFailed(frag);
      return;
    }
    if (frag.total > MAX_MSE_SEGMENT_BYTES) {
      this.fail("O filme chegou com um trecho grande demais.", true);
      return;
    }
    if (frag.offset === 0 || !this.assembly || this.assembly.kind !== frag.kind || this.assembly.index !== frag.index) {
      if (frag.offset !== 0) {
        this.fragmentFailed(frag);
        return;
      }
      this.assembly = {
        kind: frag.kind,
        index: frag.index,
        buf: new Uint8Array(frag.total),
        received: 0,
        scanned: 0,
        interrupted: false,
      };
    }
    if (frag.offset !== this.assembly.received || frag.offset + frag.data.byteLength > this.assembly.buf.byteLength) {
      this.assembly = null;
      this.fragmentFailed(frag);
      return;
    }
    this.assembly.buf.set(frag.data, frag.offset);
    this.assembly.received += frag.data.byteLength;
    this.appendPieces(this.assembly);
    if (this.assembly.received < this.assembly.buf.byteLength) return;

    const { kind, index, buf: payload, scanned, interrupted } = this.assembly;
    const whole = !interrupted && scanned > 0 && scanned >= this.assembly.received;
    this.assembly = null;
    if (kind === OP_MSE_SEGMENT) {
      this.segmentArrived(index & 0x00ffffff, payload, whole);
    } else {
      this.awaiting.delete(controlKey(kind, index));
      this.awaitingSentAt.delete(controlKey(kind, index));
      this.controlRetries.delete(controlKey(kind, index));
      if (kind === OP_MSE_INDEX) {
        this.indexArrived(payload);
      } else if (kind === OP_MSE_INIT) {
        this.initCache.set(index & 0xff, payload);
        this.store.putMeta(`init-${index & 0xff}`, payload).catch(() => {});
      }
    }
    if (this.closed) return;
    this.maybeStart();
    this.pump();
  }

  noteFragment() {
    this.timeoutBurst = 0;
    this.stallReported = false;
  }

  fragmentFailed(frag) {
    if (frag.kind !== OP_MSE_SEGMENT) {
      const key = controlKey(frag.kind, frag.index);
      this.awaiting.delete(key);
      this.awaitingSentAt.delete(key);
      this.controlRetries.delete(key);
      this.fail("Quem abriu a sala não conseguiu preparar este trecho do filme.", true);
      return;
    }
    const segment = frag.index & 0x00ffffff;
    this.assembly = null;
    this.inFlightSince.delete(segment);
    this.activateSegmentTimeout();
    const failures = (this.failures.get(segment) || 0) + 1;
    this.failures.set(segment, failures);
    try { this.plan?.failed(segment); } catch {}
    if (failures > MAX_SEGMENT_RETRIES) {
      this.emptySegment(segment);
      return;
    }
    this.pump();
  }

  emptySegment(segment) {
    try { this.plan?.skip(segment); } catch {}
    this.failures.delete(segment);
    this.reading.delete(segment);
    this.queuedAppend.delete(segment);
    this.inFlightSince.delete(segment);
    if (this.emptyRun()) {
      this.fail("Quem abriu a sala não conseguiu preparar esta parte do filme.", true);
      return;
    }
    this.pump();
  }

  emptyRun() {
    if (!this.plan) return true;
    const base = this.plan.segment_at(this.playheadSeconds());
    for (let i = 0; i < EMPTY_IN_A_ROW; i++) {
      if (!this.plan.is_skipped(base + i)) return false;
    }
    return true;
  }

  crossHole() {
    if (this.closed || !this.plan || !this.segments) return;
    const cur = Number(this.video.currentTime) || 0;
    const base = this.plan.segment_at(cur);
    if (!this.plan.is_skipped(base)) return;
    const next = base + 1;
    if (!this.isFed(next)) return;
    const info = this.segments[next];
    const start = info.startMs / 1000;
    if (!(start > cur)) return;
    try { this.video.currentTime = start + 0.01; } catch {}
  }

  indexArrived(payload) {
    const parsed = decodeIndex(payload);
    if (!parsed || parsed.length === 0) {
      this.fail("O índice de busca do filme é inválido.", true);
      return;
    }
    if (!this.buildPlan(payload, parsed)) return;
    this.store.putMeta("index", payload).catch(() => {});
    this.hydrateTrack(this.activeTrack);
  }

  segmentArrived(segment, payload, whole) {
    const track = this.activeTrack;
    this.sampledBytes += payload.byteLength;
    this.sampledMs += (this.segments?.[segment]?.durationMs) || 0;
    const broken = this.liveBroken.delete(segment);
    if (whole && !broken) this.appended.add(segment);
    for (const evicted of this.plan.received(segment, payload.byteLength)) {
      this.store.delete(track, evicted);
    }
    this.failures.delete(segment);
    this.storeMisses.delete(segment);
    this.inFlightSince.delete(segment);
    this.activateSegmentTimeout();
    if (!this.plan.is_stored(segment)) return;
    this.store.put(track, segment, payload)
      .then((stored) => {
        if (this.closed) return;
        if (stored) {
          this.checkBudget();
          return;
        }
        this.forgetStoreMiss(segment);
        this.pump();
      })
      .catch(() => {
        if (!this.closed) this.forgetStoreMiss(segment);
      });
  }

  forgetStoreMiss(segment) {
    if (this.writeFailures.has(segment)) {
      this.reading.delete(segment);
      this.queuedAppend.delete(segment);
      return;
    }
    this.writeFailures.add(segment);
    try { this.plan?.forget(segment); } catch {}
  }

  checkBudget() {
    if (this.closed || !this.plan) return;
    const budget = this.store.budget();
    if (budget === this.budget) return;
    this.budget = budget;
    for (const evicted of this.plan.set_budget(budget)) {
      this.store.delete(this.activeTrack, evicted);
    }
    this.pump();
  }

  schedule() {
    if (this.closed || !this.plan) return;
    const track = this.activeTrack;
    for (const segment of this.plan.next_requests()) {
      if (!this.send(encodeMseSegment(track, segment))) {
        this.plan.failed(segment);
        break;
      }
      this.inFlightSince.set(segment, null);
    }
    this.activateSegmentTimeout();
  }

  activateSegmentTimeout() {
    const first = this.inFlightSince.keys().next();
    if (first.done || this.inFlightSince.get(first.value) !== null) return;
    this.inFlightSince.set(first.value, clock());
  }

  maybeStart() {
    if (this.opened || this.closed || !this.plan || !this.initCache.has(this.activeTrack)) return;
    const Ctor = mediaSourceCtor();
    if (!Ctor) {
      this.fail("Este navegador não suporta o formato de vídeo deste arquivo. Use o app.", true);
      return;
    }
    let ms = null;
    try {
      ms = new Ctor();
    } catch {
      this.fail("Este navegador não suporta o formato de vídeo deste arquivo. Use o app.", true);
      return;
    }
    const managed = Boolean(typeof window !== "undefined" && window.ManagedMediaSource && ms instanceof window.ManagedMediaSource);
    this.isManaged = managed;
    this.streamingAllowed = true;
    this._msHandlers = [];
    if (managed) {
      try { this.video.disableRemotePlayback = true; } catch {}
      const allow = () => {
        this.streamingAllowed = true;
        this.pump();
      };
      const block = () => {
        this.streamingAllowed = false;
      };
      ms.addEventListener("startstreaming", allow);
      ms.addEventListener("endstreaming", block);
      this._msHandlers.push(["startstreaming", allow], ["endstreaming", block]);
    }
    const onOpen = () => this.onSourceOpen(ms);
    ms.addEventListener("sourceopen", onOpen);
    this._msHandlers.push(["sourceopen", onOpen]);
    this.opened = true;
    this.mediaSource = ms;
    this.objectUrl = URL.createObjectURL(ms);

    const generation = this.generation !== null
      ? this.generation
      : this.guest.stream_started(this.answer.media.hash, this.answer.media.bytes, this.answer.file_name);
    this.generation = generation;
    this.player.load(this.objectUrl, generation);
    this.onTracksChange?.(this.tracks, this.activeTrack);
    this.markStarted();
    this.ask();
  }

  markStarted() {
    if (this.started || this.closed || !this.opened || !this.plan) return;
    const cur = this.playheadSeconds();
    if (this.bufferedAhead(cur) <= 0 && !this.isSegmentBuffered(this.plan.segment_at(cur))) return;
    this.started = true;
    this.ask();
  }

  onSourceOpen(ms) {
    if (this.closed || this.mediaSource !== ms || this.sourceBuffer) return;
    try {
      const duration = this.targetDuration();
      if (duration > 0) ms.duration = duration;
      const sb = ms.addSourceBuffer(this.mse.mime);
      sb.mode = "segments";
      this.sourceBuffer = sb;
      sb.addEventListener("updateend", () => {
        if (this.closed || this.sourceBuffer !== sb) return;
        const op = this.appendingOp;
        this.appendingOp = null;
        this.appendingSeg = null;
        if (op) {
          if (op.type === "piece") {
            this.finishPiece(op.segIdx, false);
            this.mend(op.segIdx);
          } else if (op.type === "segment") {
            this.queuedAppend.delete(op.segIdx);
          }
          if (this.switchingAudioTrack && op.segIdx !== undefined && op.segIdx >= this.switchThroughSegment) {
            this.switchingAudioTrack = false;
            this.switchFromSegment = -1;
            this.switchFromTime = 0;
          }
        }
        this.drainAppend();
        this.pump();
      });
      sb.addEventListener("error", () => {
        if (!this.closed && this.sourceBuffer === sb) {
          this.fail("O navegador não conseguiu decodificar o fluxo deste arquivo.", true);
        }
      });
      this.pump();
      this.scheduleRestore();
    } catch {
      this.fail("Este navegador não suporta o formato de vídeo deste arquivo. Use o app.", true);
    }
  }

  targetDuration() {
    const declared = Number(this.mse.duration);
    const end = this.lastSegmentEnd();
    const duration = Math.max(Number.isFinite(declared) ? declared : 0, end);
    return Number.isFinite(duration) && duration > 0 ? duration : 0;
  }

  lastSegmentEnd() {
    if (!this.segments || this.segments.length === 0) return 0;
    const last = this.segments[this.segments.length - 1];
    return (last.startMs + Math.max(0, last.durationMs)) / 1000;
  }

  scheduleRestore() {
    if (!this.restore) return;
    if (this.restoreMetaHandler) {
      this.video.removeEventListener("loadedmetadata", this.restoreMetaHandler);
      this.restoreMetaHandler = null;
    }
    if (this.video.readyState >= 1) {
      this.restorePlayback();
      return;
    }
    const onMeta = () => {
      this.video.removeEventListener("loadedmetadata", onMeta);
      this.restoreMetaHandler = null;
      if (!this.closed) this.restorePlayback();
    };
    this.restoreMetaHandler = onMeta;
    this.video.addEventListener("loadedmetadata", onMeta);
  }

  restorePlayback() {
    const restore = this.restore;
    this.restore = null;
    if (!restore) return;
    if (restore.position > 0) {
      try { this.video.currentTime = restore.position; } catch {}
    }
  }

  reopenMediaSource() {
    if (this.closed) return false;
    if (!mediaSourceCtor()) return false;
    const position = Number(this.video.currentTime) || 0;
    this.restore = { position };
    this.detachMediaSource();
    this.started = false;
    this.opened = false;
    this.endedSignaled = false;
    this.needInitAppend = true;
    this.clearAfterSwitch = true;
    this.appendingSeg = null;
    this.appendingOp = null;
    this.liveQueued.clear();
    this.liveBroken.clear();
    this.switchingAudioTrack = false;
    this.switchFromSegment = -1;
    this.switchFromTime = 0;
    this.reading.clear();
    this.appended.clear();
    this.queuedAppend.clear();
    this.appendQueue = [];
    try { this.plan?.set_playhead(position); } catch {}
    this.maybeStart();
    return true;
  }

  feed() {
    if (this.closed || !this.sourceBuffer || !this.plan) return;
    if (!this.streamingAllowed) return;
    const cur = this.playheadSeconds();
    if (this.needInitAppend) {
      if (!this.dataReady(this.plan.segment_at(cur))) return;
      if (!this.ensureInit()) return;
    }
    if (this.isAppendingLive()) return;
    if (!this.switchingAudioTrack && this.bufferedAhead(cur) >= this.aheadLimit(cur)) return;
    let base = this.plan.segment_at(cur);
    if (this.switchingAudioTrack && this.switchFromSegment > base && this.isSegmentBuffered(base)) {
      base = this.switchFromSegment;
    }
    const limit = Math.min(this.plan.len(), base + this.feedAhead);
    for (let segment = base; segment < limit; segment++) {
      if (!this.plan.is_stored(segment) || this.reading.has(segment) || this.queuedAppend.has(segment)) continue;
      if (this.liveQueued.has(segment) || this.isFed(segment)) continue;
      this.reading.add(segment);
      this.readTrack(segment);
    }
  }

  aheadLimit(cur) {
    const rate = this.bytesPerSecond();
    const room = rate > 0 ? this.aheadBytes / rate : this.aheadSecs;
    return Math.max(Math.min(this.aheadSecs, room), this.firmAhead(cur));
  }

  firmAhead(cur) {
    if (!this.plan || !this.segments) return 0;
    const base = this.plan.segment_at(cur);
    const info = this.segments[base + 1] || this.segments[base];
    if (!info) return 0;
    return Math.max(0, (info.startMs + Math.max(0, info.durationMs)) / 1000 - cur);
  }

  bytesPerSecond() {
    if (this.sampledMs > 0) return this.sampledBytes * 1000 / this.sampledMs;
    const total = Number(this.answer?.media?.bytes) || 0;
    const duration = Number(this.mse?.duration) || 0;
    return total > 0 && duration > 0 ? total / duration : 0;
  }

  dataReady(segment) {
    return this.liveQueued.has(segment) || this.plan.is_stored(segment) || this.plan.is_skipped(segment);
  }

  ensureInit() {
    if (!this.needInitAppend) return true;
    const init = this.initCache.get(this.activeTrack);
    if (!init) return false;
    this.needInitAppend = false;
    this.queueAppend({ type: "init", data: init, clearAhead: this.clearAfterSwitch });
    this.clearAfterSwitch = false;
    return true;
  }

  liveSegment(segment) {
    if (!this.plan) return false;
    const base = this.plan.segment_at(this.playheadSeconds());
    if (segment === base) return true;
    return segment === base + 1 && this.isFed(base);
  }

  isAppendingLive() {
    const assembly = this.assembly;
    return Boolean(assembly) && assembly.kind === OP_MSE_SEGMENT && assembly.scanned > 0
      && !assembly.interrupted && this.liveSegment(assembly.index & 0x00ffffff);
  }

  appendPieces(assembly) {
    if (assembly.kind !== OP_MSE_SEGMENT || assembly.interrupted || this.closed || !this.sourceBuffer) return;
    if (!this.streamingAllowed) return;
    const segment = assembly.index & 0x00ffffff;
    if (!this.liveSegment(segment)) {
      assembly.interrupted = assembly.scanned > 0;
      return;
    }
    if (assembly.scanned === 0 && this.reading.size > 0) return;
    if (!this.ensureInit()) return;
    let at = assembly.scanned;
    while (true) {
      const end = pairEnd(assembly.buf, at, assembly.received);
      if (end === null) break;
      this.liveQueued.set(segment, (this.liveQueued.get(segment) || 0) + 1);
      this.queueAppend({ type: "piece", segIdx: segment, data: assembly.buf.slice(at, end) });
      at = end;
    }
    assembly.scanned = at;
  }

  finishPiece(segment, broken) {
    const left = (this.liveQueued.get(segment) || 1) - 1;
    if (left > 0) {
      this.liveQueued.set(segment, left);
    } else {
      this.liveQueued.delete(segment);
    }
    if (broken) this.interruptLive(segment);
  }

  interruptLive(segment) {
    this.liveBroken.add(segment);
    this.appended.delete(segment);
    if (this.assembly?.kind === OP_MSE_SEGMENT && (this.assembly.index & 0x00ffffff) === segment) this.assembly.interrupted = true;
  }

  mend(segment) {
    if (this.liveQueued.has(segment) || !this.appended.has(segment)) return;
    if (this.heldShare(segment) < WHOLE_SHARE) this.appended.delete(segment);
  }

  heldShare(segment) {
    const info = this.segments?.[segment];
    if (!this.sourceBuffer || !info) return 0;
    const from = info.startMs / 1000;
    const to = from + Math.max(1, info.durationMs) / 1000;
    const buffered = this.sourceBuffer.buffered;
    let held = 0;
    for (let i = 0; i < buffered.length; i++) {
      held += Math.max(0, Math.min(to, buffered.end(i)) - Math.max(from, buffered.start(i)));
    }
    return held / (to - from);
  }

  dropPieces(segment) {
    this.appendQueue = this.appendQueue.filter((op) => op.type !== "piece" || op.segIdx !== segment);
    this.liveQueued.delete(segment);
    this.interruptLive(segment);
  }

  readTrack(segment) {
    const epoch = this.epoch;
    this.store.get(this.activeTrack, segment).then((data) => {
      if (this.closed || epoch !== this.epoch) return;
      this.reading.delete(segment);
      if (!data) {
        const misses = (this.storeMisses.get(segment) || 0) + 1;
        this.storeMisses.set(segment, misses);
        if (misses > MAX_STORE_MISSES) {
          this.fail("Não foi possível carregar este trecho do filme no navegador.", true);
          return;
        }
        try { this.plan?.forget(segment); } catch {}
        this.pump();
        return;
      }
      this.storeMisses.delete(segment);
      if (this.queuedAppend.has(segment) || this.isFed(segment)) return;
      this.appended.add(segment);
      this.queuedAppend.add(segment);
      this.queueAppend({ type: "segment", segIdx: segment, data });
    }).catch(() => {
      if (this.closed || epoch !== this.epoch) return;
      this.reading.delete(segment);
      this.pump();
    });
  }

  bufferedAhead(cur) {
    return Math.max(0, this.bufferedEnd(cur) - cur);
  }

  bufferedEnd(cur) {
    const buffered = this.sourceBuffer?.buffered;
    if (!buffered || buffered.length === 0) return cur;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= cur + 0.25 && buffered.end(i) >= cur - 0.25) {
        return buffered.end(i);
      }
    }
    return cur;
  }

  waitingForBytes() {
    if (this.closed || !this.plan) return false;
    if (this.awaiting.size > 0 || this.inFlightSince.size > 0) return true;
    try {
      return this.plan.in_flight() > 0;
    } catch {
      return false;
    }
  }

  playheadSeconds() {
    const cur = Number(this.video.currentTime) || 0;
    if (cur > 0 || this.seedPosition === null) return cur;
    return Math.max(0, Number(this.seedPosition) || 0);
  }

  secondsAhead() {
    if (this.closed || !this.plan) return 0;
    const position = this.playheadSeconds();
    let end = position;
    const base = this.plan.segment_at(position);
    const limit = Math.min(this.plan.len(), base + AHEAD_SEGMENTS);
    for (let segment = base; segment < limit; segment++) {
      if (!this.plan.is_stored(segment)) break;
      const info = this.segments?.[segment];
      if (!info) break;
      end = Math.max(end, (info.startMs + Math.max(0, info.durationMs)) / 1000);
    }
    return Math.max(0, Math.max(end, this.bufferedEnd(position)) - position);
  }

  queueAppend(op) {
    this.appendQueue.push(op);
    this.drainAppend();
  }

  drainAppend() {
    const ms = this.mediaSource;
    if (this.closed || !this.sourceBuffer || this.sourceBuffer.updating) return;
    if (!ms || ms.readyState === "closed") return;
    if (!this.streamingAllowed) return;

    const cur = this.video.currentTime || 0;
    const buffered = this.sourceBuffer.buffered;
    if (cur > EVICT_BEHIND_SECS + 10 && buffered.length > 0 && buffered.start(0) < cur - EVICT_BEHIND_SECS) {
      if (this.removeRange(0, cur - EVICT_BEHIND_SECS + 5)) return;
    }

    const op = this.appendQueue[0];
    if (!op) {
      this.maybeEnd();
      return;
    }

    if (op.clearAhead && buffered.length > 0) {
      const end = buffered.end(buffered.length - 1);
      op.clearAhead = false;
      if (end > cur + 0.5 && this.removeRange(cur + 0.5, end + 1)) return;
    }

    try {
      this.endedSignaled = false;
      this.appendingSeg = op.segIdx === undefined ? null : op.segIdx;
      this.appendingOp = op;
      this.sourceBuffer.appendBuffer(op.data);
      this.appendQueue.shift();
    } catch (error) {
      const piece = op.type === "piece";
      this.appendingSeg = null;
      this.appendingOp = null;
      if (op.type === "segment") this.queuedAppend.delete(op.segIdx);
      if (piece) this.finishPiece(op.segIdx, true);
      if (this.recoverAppend(error, op, cur)) return;
      if (piece) {
        this.dropPieces(op.segIdx);
        return;
      }
      this.fail("Não foi possível carregar o próximo trecho do vídeo no navegador.", true);
    }
  }

  recoverAppend(error, op, cur) {
    const name = error && error.name;
    if (name === "QuotaExceededError") return this.recoverQuota(op, cur);
    if (name === "InvalidStateError") {
      const ms = this.mediaSource;
      if (!ms || ms.readyState !== "open") return this.reopenMediaSource();
    }
    return false;
  }

  recoverQuota(op, cur) {
    this.aheadBytes = Math.max(LEAST_AHEAD_BYTES, Math.floor(this.aheadBytes / 2));
    op.quota = (op.quota || 0) + 1;
    if (op.quota > MAX_QUOTA_RETRIES) return false;
    const buffered = this.sourceBuffer?.buffered;
    if (op.type === "segment") this.queuedAppend.add(op.segIdx);
    if (!buffered || buffered.length === 0) return false;
    const start = buffered.start(0);
    const last = buffered.end(buffered.length - 1);
    if (cur - 12 > start) {
      if (this.removeRange(start, Math.min(cur - 12, start + 45))) return true;
    }
    if (last > cur + 30) {
      if (this.removeRange(cur + 30, last + 1)) {
        this.forgetAppended(cur + 30, last + 1);
        return true;
      }
    }
    if (cur - 8 > start) {
      if (this.removeRange(start, cur - 8)) return true;
    }
    if (last > cur + 12) {
      if (this.removeRange(cur + 12, last + 1)) {
        this.forgetAppended(cur + 12, last + 1);
        return true;
      }
    }
    return false;
  }

  forgetAppended(fromSec, toSec) {
    if (!this.segments) return;
    for (const segIdx of [...this.appended]) {
      const seg = this.segments[segIdx];
      if (!seg) {
        this.appended.delete(segIdx);
        continue;
      }
      const startSec = seg.startMs / 1000;
      if (startSec >= fromSec && startSec <= toSec) this.appended.delete(segIdx);
    }
  }

  removeRange(from, to) {
    const source = this.sourceBuffer;
    if (!source || source.updating || !(to > from)) return false;
    try {
      source.remove(from, to);
      return true;
    } catch (error) {
      if (error && error.name === "InvalidStateError") {
        const ms = this.mediaSource;
        if (!ms || ms.readyState !== "open") return this.reopenMediaSource();
      }
      return false;
    }
  }

  maybeEnd() {
    const ms = this.mediaSource;
    if (!this.plan || this.endedSignaled || !ms || ms.readyState !== "open") return;
    if (this.appendQueue.length > 0 || this.reading.size > 0) return;
    const len = this.plan.len();
    if (len <= 0) return;
    if (!this.isFed(len - 1)) return;
    const cur = this.video.currentTime || 0;
    if (this.plan.segment_at(cur) < len - (this.video.seeking ? 1 : 2)) return;
    try {
      const duration = this.targetDuration();
      if (duration > 0) ms.duration = Math.max(Number(ms.duration) || 0, duration);
    } catch {}
    try {
      ms.endOfStream();
      this.endedSignaled = true;
    } catch {}
  }

  isFed(segIdx) {
    return this.appended.has(segIdx) && this.isSegmentBuffered(segIdx);
  }

  isSegmentBuffered(segIdx) {
    if (!this.sourceBuffer || !this.segments || segIdx < 0 || segIdx >= this.segments.length) return false;
    const seg = this.segments[segIdx];
    const startSec = seg.startMs / 1000;
    const endSec = startSec + Math.max(0, seg.durationMs) / 1000;
    const pad = Math.min(0.15, Math.max(0.01, (endSec - startSec) / 4));
    const from = startSec + pad;
    const to = Math.max(from, endSec - pad);
    const buffered = this.sourceBuffer.buffered;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= to && buffered.end(i) >= from) return true;
    }
    return false;
  }

  nudgeGap() {
    if (this.closed || !this.sourceBuffer || !this.plan) return;
    const video = this.video;
    if (video.readyState >= 3 || (video.paused && (this.player?.preparing ?? null) === null)) return;
    const cur = video.currentTime || 0;
    const received = this.appended.has(this.plan.segment_at(cur));
    if (video.seeking && !received) return;
    const buffered = this.sourceBuffer.buffered;
    const reach = received ? HOLE_JUMP_SECS : GAP_JUMP_SECS;
    for (let i = 0; i < buffered.length; i++) {
      const start = buffered.start(i);
      if (start <= cur) {
        if (buffered.end(i) - cur > HOLE_EDGE_SECS) return;
      } else if (start <= cur + reach && start !== this.lastGapJump) {
        this.lastGapJump = start;
        try { video.currentTime = start + 0.01; } catch {}
        return;
      }
    }
  }

  onSeek() {
    if (this.closed || !this.plan) return;
    this.seedPosition = null;
    this.switchingAudioTrack = false;
    this.switchFromSegment = -1;
    this.switchFromTime = 0;
    if (this.plan.seek(this.video.currentTime || 0)) {
      this.assembly = null;
      this.inFlightSince.clear();
      this.cancelNetwork();
    }
    this.endedSignaled = false;
    this.lastGapJump = -1;
    this.pruneAppendQueue();
    this.pump();
  }

  pruneAppendQueue() {
    if (!this.plan) return;
    const base = this.plan.segment_at(this.video.currentTime || 0);
    const kept = [];
    for (const op of this.appendQueue) {
      if (op.type !== "segment" && op.type !== "piece") {
        kept.push(op);
        continue;
      }
      if (Math.abs(op.segIdx - base) > SEEK_KEEP_SEGMENTS) {
        this.queuedAppend.delete(op.segIdx);
        this.appended.delete(op.segIdx);
        if (op.type === "piece") this.interruptLive(op.segIdx);
        continue;
      }
      kept.push(op);
    }
    this.appendQueue = kept;
    this.liveQueued.clear();
    for (const op of kept) {
      if (op.type === "piece") this.liveQueued.set(op.segIdx, (this.liveQueued.get(op.segIdx) || 0) + 1);
    }
  }

  cancelNetwork() {
    this.send(encodeCancel());
    this.assembly = null;
    this.plan?.cancel();
    this.inFlightSince.clear();
    const now = clock();
    for (const [key, bytes] of [...this.awaiting]) {
      if (this.send(bytes)) {
        this.awaitingSentAt.set(key, now);
      } else {
        this.awaiting.delete(key);
        this.awaitingSentAt.delete(key);
      }
    }
  }

  selectAudioTrack(trackIndex) {
    if (this.closed || !this.plan) return false;
    if (!this.tracks.some((track) => track.index === trackIndex)) return false;
    if (trackIndex === this.activeTrack) return true;
    const previousTrack = this.activeTrack;
    this.activeTrack = trackIndex;
    this.epoch++;
    this.cancelNetwork();
    this.plan.switch_track();
    const position = Number(this.video.currentTime) || 0;
    const currentSegment = this.plan.segment_at(position);
    const nextSegment = currentSegment + 1;
    const keepCurrent = nextSegment < this.plan.len()
      && Boolean(this.segments?.[nextSegment])
      && this.isSegmentBuffered(currentSegment);
    const switchPosition = keepCurrent
      ? this.segments[nextSegment].startMs / 1000
      : position;
    this.switchFromSegment = keepCurrent ? nextSegment : -1;
    this.switchFromTime = keepCurrent ? Math.max(position, switchPosition) : 0;
    this.plan.set_playhead(Math.max(position, switchPosition));
    this.switchingAudioTrack = true;
    this.switchThroughSegment = Math.min(this.plan.len() - 1, currentSegment + this.feedAhead);
    this.reading.clear();
    this.appended.clear();
    this.queuedAppend.clear();
    this.appendQueue = [];
    this.appendingSeg = null;
    this.appendingOp = null;
    this.liveQueued.clear();
    this.liveBroken.clear();
    this.needInitAppend = true;
    this.clearAfterSwitch = false;
    this.endedSignaled = false;
    this.failures.clear();
    this.storeMisses.clear();
    this.writeFailures.clear();
    this.store.dropTrack(previousTrack);
    if (this.sourceBuffer) {
      if (typeof this.sourceBuffer.changeType === "function") {
        try {
          if (!this.sourceBuffer.updating) this.sourceBuffer.changeType(this.mse.mime);
        } catch {}
      } else if (!this.sourceBuffer.updating) {
        try { this.sourceBuffer.abort(); } catch {}
      }
    }
    this.rehydrateTrack(trackIndex).catch(() => {});
    this.pump();
    this.onTracksChange?.(this.tracks, this.activeTrack);
    return true;
  }

  async rehydrateTrack(track) {
    this.hydrateTrack(track);
    if (this.initCache.has(track)) {
      this.pump();
      return;
    }
    const cached = await this.store.getMeta(`init-${track}`);
    if (this.closed || this.activeTrack !== track) return;
    if (cached) {
      this.initCache.set(track, cached);
      this.pump();
      return;
    }
    this.requestControl(OP_MSE_INIT, track, encodeMseInit(track));
    this.pump();
  }

  watchdog() {
    if (this.closed) return;
    const now = clock();
    let timedOut = false;
    for (const [key, sentAt] of [...this.awaitingSentAt]) {
      if (now - sentAt < CONTROL_TIMEOUT_MS) continue;
      const bytes = this.awaiting.get(key);
      if (!bytes) {
        this.awaitingSentAt.delete(key);
        continue;
      }
      const tries = (this.controlRetries.get(key) || 0) + 1;
      this.controlRetries.set(key, tries);
      if (tries > MAX_CONTROL_RETRIES) {
        this.awaiting.delete(key);
        this.awaitingSentAt.delete(key);
        timedOut = true;
        continue;
      }
      this.awaitingSentAt.set(key, now);
      if (!this.send(bytes)) {
        this.awaiting.delete(key);
        this.awaitingSentAt.delete(key);
      }
      timedOut = true;
    }
    for (const [segment, sentAt] of [...this.inFlightSince]) {
      if (sentAt === null || now - sentAt < SEGMENT_TIMEOUT_MS) continue;
      this.inFlightSince.delete(segment);
      if (!this.plan || !this.plan.is_in_flight(segment)) continue;
      const failures = (this.failures.get(segment) || 0) + 1;
      this.failures.set(segment, failures);
      try { this.plan.failed(segment); } catch {}
      this.activateSegmentTimeout();
      timedOut = true;
    }
    if (!timedOut) return;
    this.timeoutBurst++;
    if (this.timeoutBurst > MAX_TIMEOUT_BURST && !this.stallReported) {
      this.stallReported = true;
      if (this.onStall) this.onStall();
      else this.fail("Os trechos do filme pararam de chegar.", true);
    }
  }

  pump() {
    if (this.closed) return;
    this.watchdog();
    if (this.closed || !this.plan) return;
    if (this.seedPosition === null || (this.video.currentTime || 0) > 0) {
      const cur = this.video.currentTime || 0;
      const curSeg = this.plan.segment_at(cur);
      if (this.switchingAudioTrack && this.switchFromSegment > curSeg && this.isSegmentBuffered(curSeg)) {
        this.plan.set_playhead(Math.max(cur, this.switchFromTime));
      } else {
        if (this.switchFromSegment >= 0 && curSeg >= this.switchFromSegment) {
          this.switchFromSegment = -1;
          this.switchFromTime = 0;
        }
        this.plan.set_playhead(cur);
      }
    }
    this.schedule();
    this.feed();
    this.crossHole();
    this.nudgeGap();
    this.evictBehindPlayhead();
    this.maybeEnd();
    this.markStarted();
  }

  evictBehindPlayhead() {
    const buffered = this.sourceBuffer?.buffered;
    const cur = this.video.currentTime || 0;
    if (this.closed || !buffered || buffered.length === 0 || cur <= EVICT_BEHIND_SECS + 10) return;
    const start = buffered.start(0);
    if (start < cur - EVICT_BEHIND_SECS) this.removeRange(start, cur - EVICT_BEHIND_SECS + 5);
  }

  noteRate(bps) {
    if (!this.plan || this.plan.in_flight() === 0) return;
    this.rate = this.rate ? this.rate + (bps - this.rate) * RATE_SMOOTHING : bps;
  }

  summary() {
    if (!this.plan) return null;
    const total = this.answer.media.bytes || 0;
    const progress = JSON.parse(this.plan.progress(total, 0, false));
    const wait = this.plan.wait_seconds(this.video.currentTime || 0, Math.round(this.rate));
    return {
      percent: total > 0 ? Math.floor((progress.cached_bytes / total) * 100) : 0,
      complete: progress.complete,
      waitSeconds: wait === undefined ? null : wait,
    };
  }

  progress(transferBps, reconnecting) {
    const total = this.answer.media.bytes || 0;
    if (this.plan) return this.plan.progress(total, transferBps, reconnecting);
    return JSON.stringify({
      cached_bytes: 0,
      total_bytes: total,
      transfer_bps: transferBps,
      link_bps: null,
      buffered_ahead_bytes: 0,
      reconnecting,
      complete: false,
      cached_ranges: [],
    });
  }

  detachMediaSource() {
    const ms = this.mediaSource;
    if (ms) {
      for (const [name, handler] of this._msHandlers) {
        try { ms.removeEventListener(name, handler); } catch {}
      }
    }
    this._msHandlers = [];
    this.mediaSource = null;
    if (this.sourceBuffer) {
      try { this.sourceBuffer.abort(); } catch {}
      this.sourceBuffer = null;
    }
    this.appendQueue = [];
    this.appendingSeg = null;
    this.appendingOp = null;
    this.liveQueued.clear();
    if (this.objectUrl) {
      try {
        if (this.video.getAttribute("src") === this.objectUrl) {
          this.video.pause();
          this.video.removeAttribute("src");
          this.video.load();
        }
      } catch {}
      try { URL.revokeObjectURL(this.objectUrl); } catch {}
      this.objectUrl = null;
    }
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    if (this.restoreMetaHandler) {
      this.video.removeEventListener("loadedmetadata", this.restoreMetaHandler);
      this.restoreMetaHandler = null;
    }
    this.video.removeEventListener("seeking", this._onSeeking);
    this.video.removeEventListener("timeupdate", this._onTimeUpdate);
    this.detachMediaSource();
    this.awaiting.clear();
    this.awaitingSentAt.clear();
    this.controlRetries.clear();
    this.inFlightSince.clear();
    this.failures.clear();
    this.storeMisses.clear();
    this.writeFailures.clear();
    this.reading.clear();
    this.appended.clear();
    this.queuedAppend.clear();
    this.liveQueued.clear();
    this.liveBroken.clear();
    this.assembly = null;
    if (this.plan) {
      try { this.plan.free(); } catch {}
      this.plan = null;
    }
    this.started = false;
    this.opened = false;
    this.switchingAudioTrack = false;
    this.switchFromSegment = -1;
    this.switchFromTime = 0;
    this.switchThroughSegment = -1;
    if (this.ownsStore) this.store.close().catch(() => {});
    this.onTracksChange?.([], null);
  }
}
