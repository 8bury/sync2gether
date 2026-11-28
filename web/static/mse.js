import { MseDownloadPlan } from "./pkg/sync2gether_web.js";
import { SegmentStore } from "./segment-store.js";

const HEADER = 14;
const STATUS_OK = 0;
const OP_CANCEL = 3;
const OP_MSE_INDEX = 4;
const OP_MSE_INIT = 5;
const OP_MSE_SEGMENT = 6;
const NO_AUDIO_TRACK = 255;
const FEED_AHEAD = 6;
const MAX_MSE_SEGMENT_BYTES = 32 * 1024 * 1024;
const EVICT_BEHIND_SECS = 20;
const LOCAL_BUDGET = 64 * 1024 * 1024;
const RATE_SMOOTHING = 0.2;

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

export class MseController {
  constructor({ answer, video, player, guest, send, fail, onTracksChange, ask, store }) {
    this.answer = answer;
    this.mse = answer.mse;
    this.video = video;
    this.player = player;
    this.guest = guest;
    this.send = send;
    this.fail = fail;
    this.onTracksChange = onTracksChange;
    this.ask = ask;
    this.store = store || SegmentStore.memoryOnly(LOCAL_BUDGET);
    this.ownsStore = !store;

    this.tracks = Array.isArray(this.mse.audio_tracks) ? this.mse.audio_tracks : [];
    this.activeTrack = this.mse.default_audio !== null && this.mse.default_audio !== undefined
      ? this.mse.default_audio
      : NO_AUDIO_TRACK;

    this.segments = null;
    this.plan = null;
    this.budget = 0;
    this.initCache = new Map();
    this.awaiting = new Map();
    this.assembly = null;
    this.reading = new Set();
    this.appended = new Set();
    this.queuedAppend = new Set();
    this.epoch = 0;
    this.receivedBytes = 0;
    this.rate = 0;
    this.started = false;
    this.closed = false;
    this.needInitAppend = true;
    this.clearAfterSwitch = false;
    this.endedSignaled = false;

    this.mediaSource = null;
    this.objectUrl = null;
    this.sourceBuffer = null;
    this.appendQueue = [];
    this.appendingSeg = null;

    this._onSeeking = () => this.onSeek();
    this._onTimeUpdate = () => this.pump();
    this.video.addEventListener("seeking", this._onSeeking);
    this.video.addEventListener("timeupdate", this._onTimeUpdate);
  }

  onOpen() {
    if (this.closed) return;
    if (!this.segments) this.requestControl(OP_MSE_INDEX, 0, encodeMseIndex());
    if (!this.initCache.has(this.activeTrack)) {
      this.requestControl(OP_MSE_INIT, this.activeTrack, encodeMseInit(this.activeTrack));
    }
    this.schedule();
  }

  requestControl(kind, index, bytes) {
    const key = controlKey(kind, index);
    if (this.awaiting.has(key)) return;
    this.awaiting.set(key, bytes);
    this.send(bytes);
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
      this.fail("O anfitrião enviou dados de streaming inválidos.", true);
      return;
    }
    this.receivedBytes += frag.data.byteLength;
    if (!this.expects(frag.kind, frag.index)) return;
    if (!frag.ok) {
      this.fail("O anfitrião não conseguiu preparar este trecho do filme.", true);
      return;
    }
    if (frag.total > MAX_MSE_SEGMENT_BYTES) {
      this.fail("Segmento de streaming maior que o limite permitido.", true);
      return;
    }
    if (frag.offset === 0 || !this.assembly || this.assembly.kind !== frag.kind || this.assembly.index !== frag.index) {
      if (frag.offset !== 0) return;
      this.assembly = {
        kind: frag.kind,
        index: frag.index,
        buf: new Uint8Array(frag.total),
        received: 0,
      };
    }
    if (frag.offset !== this.assembly.received || frag.offset + frag.data.byteLength > this.assembly.buf.byteLength) {
      this.assembly = null;
      return;
    }
    this.assembly.buf.set(frag.data, frag.offset);
    this.assembly.received += frag.data.byteLength;
    if (this.assembly.received < this.assembly.buf.byteLength) return;

    const { kind, index, buf: payload } = this.assembly;
    this.assembly = null;
    if (kind === OP_MSE_SEGMENT) {
      this.segmentArrived(index & 0x00ffffff, payload);
    } else {
      this.awaiting.delete(controlKey(kind, index));
      if (kind === OP_MSE_INDEX) {
        this.indexArrived(payload);
      } else if (kind === OP_MSE_INIT) {
        this.initCache.set(index, payload);
      }
    }
    if (this.closed) return;
    this.maybeStart();
    this.pump();
  }

  indexArrived(payload) {
    const parsed = decodeIndex(payload);
    if (!parsed || parsed.length === 0) {
      this.fail("O índice de busca do filme é inválido.", true);
      return;
    }
    try {
      this.budget = this.store.budget();
      this.plan = new MseDownloadPlan(payload, this.budget);
    } catch {
      this.fail("O índice de busca do filme é inválido.", true);
      return;
    }
    this.segments = parsed;
    if (this.ownsStore) this.plan.set_prefetch(false);
    if (this.video.currentTime > 0) this.plan.set_playhead(this.video.currentTime);
  }

  segmentArrived(segment, payload) {
    const track = this.activeTrack;
    for (const evicted of this.plan.received(segment, payload.byteLength)) {
      this.store.delete(track, evicted);
    }
    if (!this.plan.is_stored(segment)) return;
    this.store.put(track, segment, payload).then(() => this.checkBudget());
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
    }
  }

  maybeStart() {
    if (this.started || !this.plan || !this.initCache.has(this.activeTrack)) return;
    if (!this.plan.is_stored(this.plan.playhead())) return;
    this.started = true;
    const ms = new MediaSource();
    this.mediaSource = ms;
    this.objectUrl = URL.createObjectURL(ms);
    ms.addEventListener("sourceopen", () => {
      if (this.closed || this.mediaSource !== ms || this.sourceBuffer) return;
      try {
        if (Number.isFinite(this.mse.duration) && this.mse.duration > 0) {
          ms.duration = this.mse.duration;
        }
        const sb = ms.addSourceBuffer(this.mse.mime);
        sb.mode = "segments";
        this.sourceBuffer = sb;
        sb.addEventListener("updateend", () => {
          if (this.appendingSeg !== null) {
            this.queuedAppend.delete(this.appendingSeg);
            this.appendingSeg = null;
          }
          this.drainAppend();
          this.pump();
        });
        sb.addEventListener("error", () => {
          if (!this.closed) {
            this.fail("O navegador não conseguiu decodificar o fluxo deste arquivo.", true);
          }
        });
        this.pump();
      } catch {
        this.fail("Este navegador não suporta o formato de vídeo deste arquivo. Use o app.", true);
      }
    });

    const generation = this.guest.stream_started(
      this.answer.media.hash,
      this.answer.media.bytes,
      this.answer.file_name,
    );
    this.player.load(this.objectUrl, generation);
    this.onTracksChange?.(this.tracks, this.activeTrack);
    this.ask();
  }

  feed() {
    if (this.closed || !this.sourceBuffer || !this.plan) return;
    if (this.needInitAppend) {
      const init = this.initCache.get(this.activeTrack);
      if (!init) return;
      this.needInitAppend = false;
      this.queueAppend({ type: "init", data: init, clearAhead: this.clearAfterSwitch });
      this.clearAfterSwitch = false;
    }
    const base = this.plan.segment_at(this.video.currentTime || 0);
    const limit = Math.min(this.plan.len(), base + FEED_AHEAD);
    for (let segment = base; segment < limit; segment++) {
      if (!this.plan.is_stored(segment) || this.reading.has(segment) || this.queuedAppend.has(segment)) continue;
      if (this.isFed(segment)) continue;
      this.reading.add(segment);
      const epoch = this.epoch;
      this.store.get(this.activeTrack, segment).then((data) => {
        if (this.closed || epoch !== this.epoch) return;
        this.reading.delete(segment);
        if (!data) {
          this.plan.forget(segment);
          this.pump();
          return;
        }
        if (this.queuedAppend.has(segment) || this.isFed(segment)) return;
        this.appended.add(segment);
        this.queuedAppend.add(segment);
        this.queueAppend({ type: "segment", segIdx: segment, data });
      });
    }
  }

  queueAppend(op) {
    this.appendQueue.push(op);
    this.drainAppend();
  }

  drainAppend() {
    const ms = this.mediaSource;
    if (this.closed || !this.sourceBuffer || this.sourceBuffer.updating) return;
    if (!ms || ms.readyState === "closed") return;

    const cur = this.video.currentTime || 0;
    const buffered = this.sourceBuffer.buffered;
    if (cur > EVICT_BEHIND_SECS + 10 && buffered.length > 0 && buffered.start(0) < cur - EVICT_BEHIND_SECS) {
      try {
        this.sourceBuffer.remove(0, cur - EVICT_BEHIND_SECS + 5);
        return;
      } catch {}
    }

    const op = this.appendQueue.shift();
    if (!op) {
      this.maybeEnd();
      return;
    }

    if (op.clearAhead && buffered.length > 0) {
      const end = buffered.end(buffered.length - 1);
      if (end > cur + 0.5) {
        this.appendQueue.unshift({ ...op, clearAhead: false });
        try {
          this.sourceBuffer.remove(cur + 0.5, end + 1);
          return;
        } catch {}
      }
    }

    try {
      this.endedSignaled = false;
      this.appendingSeg = op.type === "segment" ? op.segIdx : null;
      this.sourceBuffer.appendBuffer(op.data);
    } catch (err) {
      this.appendingSeg = null;
      if (op.type === "segment") this.queuedAppend.delete(op.segIdx);
      if (err && err.name === "QuotaExceededError" && buffered.length > 0) {
        this.appendQueue.unshift(op);
        if (op.type === "segment") this.queuedAppend.add(op.segIdx);
        const start = buffered.start(0);
        const trimTo = Math.min(cur - 2, start + 30);
        if (trimTo > start) {
          try {
            this.sourceBuffer.remove(start, trimTo);
            return;
          } catch {}
        }
      }
      this.fail("Não foi possível carregar o próximo trecho do vídeo no navegador.", true);
    }
  }

  maybeEnd() {
    const ms = this.mediaSource;
    if (!this.plan || this.endedSignaled || this.video.seeking || !ms || ms.readyState !== "open") return;
    if (this.reading.size > 0 || !this.isFed(this.plan.len() - 1)) return;
    try {
      ms.endOfStream();
      this.endedSignaled = true;
    } catch {}
  }

  isFed(segIdx) {
    return this.appended.has(segIdx) && this.isSegmentBuffered(segIdx);
  }

  isSegmentBuffered(segIdx) {
    if (!this.sourceBuffer || !this.segments || segIdx >= this.segments.length) return false;
    const seg = this.segments[segIdx];
    const startSec = seg.startMs / 1000;
    const probe = startSec + Math.min(0.25, (seg.durationMs / 1000) * 0.5);
    const buffered = this.sourceBuffer.buffered;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= probe + 0.05 && buffered.end(i) >= probe) {
        return true;
      }
    }
    return false;
  }

  onSeek() {
    if (this.closed || !this.plan) return;
    if (this.plan.seek(this.video.currentTime || 0)) this.cancelNetwork();
    this.pump();
  }

  cancelNetwork() {
    this.send(encodeCancel());
    this.assembly = null;
    this.plan?.cancel();
    const awaiting = [...this.awaiting.values()];
    for (const bytes of awaiting) this.send(bytes);
  }

  selectAudioTrack(trackIndex) {
    if (this.closed || !this.plan) return false;
    if (!this.tracks.some((t) => t.index === trackIndex)) return false;
    if (trackIndex === this.activeTrack) return true;
    const previous = this.activeTrack;
    this.activeTrack = trackIndex;
    this.epoch++;
    this.cancelNetwork();
    this.plan.switch_track();
    this.store.dropTrack(previous);
    this.reading.clear();
    this.appended.clear();
    this.queuedAppend.clear();
    this.appendQueue = [];
    this.appendingSeg = null;
    this.needInitAppend = true;
    this.clearAfterSwitch = true;
    this.endedSignaled = false;
    if (this.sourceBuffer && !this.sourceBuffer.updating) {
      try { this.sourceBuffer.abort(); } catch {}
    }
    if (!this.initCache.has(trackIndex)) {
      this.requestControl(OP_MSE_INIT, trackIndex, encodeMseInit(trackIndex));
    }
    this.pump();
    this.onTracksChange?.(this.tracks, this.activeTrack);
    return true;
  }

  pump() {
    if (this.closed || !this.plan) return;
    this.plan.set_playhead(this.video.currentTime || 0);
    this.schedule();
    this.feed();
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

  close() {
    this.closed = true;
    this.video.removeEventListener("seeking", this._onSeeking);
    this.video.removeEventListener("timeupdate", this._onTimeUpdate);
    this.awaiting.clear();
    this.appendQueue = [];
    this.reading.clear();
    this.assembly = null;
    if (this.plan) {
      try { this.plan.free(); } catch {}
      this.plan = null;
    }
    if (this.ownsStore) this.store.close();
    if (this.objectUrl) {
      URL.revokeObjectURL(this.objectUrl);
      this.objectUrl = null;
    }
    this.mediaSource = null;
    this.sourceBuffer = null;
    this.onTracksChange?.([], null);
  }
}
