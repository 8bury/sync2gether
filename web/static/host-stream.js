import { WebStreamServer } from "./pkg/sync2gether_web.js";
import { MseController } from "./mse.js";
import { ICE_SERVERS, RTC_LABEL, waitIceGathered } from "./ui.js";

const GATHER_MS = 4000;
const LOW_WATER = 256 * 1024;
const MAX_SEND_BYTES = 16 * 1024 * 1024;
const THROUGHPUT_MS = 500;
const SEGMENT_CACHE_BYTES = 64 * 1024 * 1024;

class SegmentCache {
  constructor(limit) {
    this.limit = limit;
    this.size = 0;
    this.kept = new Map();
  }

  async get(key, make) {
    const known = this.kept.get(key);
    if (known) {
      this.kept.delete(key);
      this.kept.set(key, known);
      return known.bytes;
    }
    const entry = { bytes: make(), size: 0 };
    this.kept.set(key, entry);
    try {
      const bytes = await entry.bytes;
      if (this.kept.get(key) === entry) {
        entry.size = bytes.byteLength;
        this.size += entry.size;
        this.trim(key);
      }
      return bytes;
    } catch (error) {
      if (this.kept.get(key) === entry) this.kept.delete(key);
      throw error;
    }
  }

  trim(newest) {
    for (const [key, entry] of this.kept) {
      if (this.size <= this.limit) return;
      if (key === newest || !entry.size) continue;
      this.kept.delete(key);
      this.size -= entry.size;
    }
  }

  clear() {
    this.kept.clear();
    this.size = 0;
  }
}

export class RemuxBridge {
  constructor() {
    this.worker = null;
    this.nextId = 1;
    this.pending = new Map();
    this.segments = new SegmentCache(SEGMENT_CACHE_BYTES);
    this.mse = null;
    this.skippedAudio = [];
    this.error = null;
  }

  ensureWorker() {
    if (this.worker) return this.worker;
    const worker = new Worker(new URL("./remux-worker.js", import.meta.url), { type: "module" });
    worker.onmessage = (event) => {
      const msg = event.data;
      const entry = this.pending.get(msg.id);
      if (!entry) return;
      this.pending.delete(msg.id);
      if (msg.ok) {
        entry.resolve(msg);
      } else {
        entry.reject(msg.error);
      }
    };
    worker.onerror = (err) => {
      const message = String(err && err.message || "Falha no worker de remux.");
      for (const entry of this.pending.values()) entry.reject(message);
      this.pending.clear();
    };
    this.worker = worker;
    return worker;
  }

  request(payload) {
    const worker = this.ensureWorker();
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      worker.postMessage({ ...payload, id });
    });
  }

  async open(file) {
    this.mse = null;
    this.segments.clear();
    this.skippedAudio = [];
    this.error = null;
    try {
      const res = await this.request({ type: "open", file });
      this.mse = res.mse;
      this.skippedAudio = res.skippedAudio || [];
      return { ok: true, mse: this.mse, skippedAudio: this.skippedAudio };
    } catch (error) {
      this.error = error;
      return { ok: false, error };
    }
  }

  async index() {
    const res = await this.request({ type: "index" });
    return res.bytes;
  }

  async init(track) {
    const res = await this.request({ type: "init", track });
    return res.bytes;
  }

  segment(track, segment) {
    return this.segments.get(`${track}:${segment}`, async () => {
      const res = await this.request({ type: "segment", track, segment });
      return res.bytes;
    });
  }

  close() {
    for (const entry of this.pending.values()) entry.reject("Remux encerrado.");
    this.pending.clear();
    this.segments.clear();
    if (this.worker) {
      try { this.worker.postMessage({ type: "close" }); } catch {}
      this.worker.terminate();
      this.worker = null;
    }
    this.mse = null;
    this.skippedAudio = [];
    this.error = null;
  }
}

export class HostLocalMse {
  constructor({ remux, media, fileName, video, player, generation, onTracksChange, onError, ask, now }) {
    this.remux = remux;
    this.now = now;
    this.server = new WebStreamServer(media.bytes, 256 * 1024, new Uint8Array(0), true, false);
    this.closed = false;
    this.busy = false;
    const answer = {
      id: 1,
      media,
      file_name: fileName,
      duration: remux.mse.duration,
      chunk_size: 256 * 1024,
      hash_table_digest: "",
      mse: remux.mse,
      subtitle_tracks: [],
    };
    this.mse = new MseController({
      answer,
      video,
      player,
      guest: { stream_started: () => generation },
      send: (bytes) => {
        if (this.closed) return false;
        try {
          this.server.on_request(bytes, this.now());
          this.pump();
          return true;
        } catch {
          return false;
        }
      },
      fail: (msg) => {
        if (!this.closed) onError?.(msg);
      },
      onTracksChange,
      ask,
    });
    this.mse.onOpen();
  }

  audioTracks() {
    return this.mse ? this.mse.tracks : [];
  }

  activeAudioTrack() {
    return this.mse ? this.mse.activeTrack : null;
  }

  selectAudioTrack(index) {
    return this.mse ? this.mse.selectAudioTrack(index) : false;
  }

  pump() {
    if (this.closed || !this.server) return;
    const now = this.now();
    while (this.server.has_outgoing()) {
      const frag = this.server.take_fragment(now, null);
      if (!frag) break;
      this.mse.onMessage(frag.buffer.slice(frag.byteOffset, frag.byteOffset + frag.byteLength));
    }
    if (this.busy) return;
    const action = JSON.parse(this.server.next_action());
    if (!action) return;
    this.busy = true;
    this.runAction(action).finally(() => {
      this.busy = false;
      this.pump();
    });
  }

  async runAction(action) {
    if (this.closed || !this.server) return;
    try {
      if (action.kind === "remux_index") {
        const bytes = await this.remux.index();
        if (!this.closed) this.server.provide_mse_index(bytes);
      } else if (action.kind === "remux_init") {
        const bytes = await this.remux.init(action.track);
        if (!this.closed) this.server.provide_mse_init(action.track, bytes);
      } else if (action.kind === "remux_segment") {
        const bytes = await this.remux.segment(action.track, action.segment);
        if (!this.closed) this.server.provide_mse_segment(action.track, action.segment, bytes);
      }
    } catch {
      if (this.closed) return;
      if (action.kind === "remux_index") this.server.fail_mse_index();
      else if (action.kind === "remux_init") this.server.fail_mse_init(action.track);
      else if (action.kind === "remux_segment") this.server.fail_mse_segment(action.track, action.segment);
    }
  }

  close() {
    this.closed = true;
    this.mse?.close();
    this.mse = null;
    if (this.server) {
      try { this.server.free(); } catch {}
      this.server = null;
    }
  }
}

class HostStreamSession {
  constructor(owner, id) {
    this.owner = owner;
    this.id = id;
    this.pc = null;
    this.dc = null;
    this.busy = false;
    this.closed = false;
    this.phase = "connecting";
    this.lastBpsAt = owner.now();
    this.lastArrivedBytes = 0;
    this.bps = 0;
    this.server = new WebStreamServer(
      owner.media.bytes,
      owner.chunkSize,
      owner.hashTable,
      Boolean(owner.remux && owner.remux.mse),
      true,
    );
  }

  attach(dc) {
    dc.binaryType = "arraybuffer";
    dc.bufferedAmountLowThreshold = LOW_WATER;
    this.dc = dc;
    dc.onopen = () => {
      if (this.closed) return;
      this.phase = "streaming";
      this.owner.onStateChange?.();
      this.pump();
    };
    dc.onbufferedamountlow = () => this.pump();
    dc.onmessage = (msg) => {
      if (this.closed || !(msg.data instanceof ArrayBuffer)) return;
      try {
        this.server.on_request(new Uint8Array(msg.data), this.owner.now());
      } catch {
        this.owner.fail(this, "O convidado enviou um pedido de streaming inválido.");
        return;
      }
      this.pump();
    };
    dc.onclose = () => {
      if (!this.closed) this.owner.finish(this);
    };
  }

  async answer(sdp) {
    const { owner } = this;
    const pc = new RTCPeerConnection({ iceServers: ICE_SERVERS });
    this.pc = pc;
    pc.ondatachannel = (event) => {
      if (!this.closed && event.channel.label === RTC_LABEL) this.attach(event.channel);
    };
    pc.onconnectionstatechange = () => {
      if (this.closed) return;
      if (pc.connectionState === "failed") {
        owner.fail(this, "Não foi possível conectar diretamente ao convidado.");
      } else if (pc.connectionState === "closed") {
        owner.finish(this);
      }
    };
    try {
      await pc.setRemoteDescription({ type: "offer", sdp });
      await pc.setLocalDescription(await pc.createAnswer());
      await waitIceGathered(pc, GATHER_MS);
      if (this.closed || !pc.localDescription) return;
      if (!owner.onAnswer?.(owner.describeFilm(this.id, pc.localDescription.sdp))) owner.finish(this);
      else owner.onStateChange?.();
    } catch {
      if (!this.closed) owner.fail(this, "Não foi possível preparar a conexão de streaming.");
    }
  }

  pump() {
    if (this.closed || !this.dc || this.dc.readyState !== "open") return;
    const now = this.owner.now();
    const least = this.owner.least();
    while (this.dc.bufferedAmount < MAX_SEND_BYTES) {
      const frag = this.server.take_fragment(now, least);
      if (!frag) break;
      try {
        this.dc.send(frag);
      } catch {
        this.owner.fail(this, "A conexão direta de streaming caiu.");
        return;
      }
    }
    this.measure();
    if (this.server.is_stalled(now)) {
      this.owner.finish(this);
      return;
    }
    if (this.busy) return;
    const action = JSON.parse(this.server.next_action());
    if (!action) return;
    this.busy = true;
    this.run(action).finally(() => {
      this.busy = false;
      this.pump();
    });
  }

  measure() {
    const time = this.owner.now();
    if (time - this.lastBpsAt < THROUGHPUT_MS) return;
    const arrived = this.server.sent_bytes();
    const elapsed = Math.max(1, time - this.lastBpsAt);
    this.bps = Math.round((arrived - this.lastArrivedBytes) * 8000 / elapsed);
    this.lastArrivedBytes = arrived;
    this.lastBpsAt = time;
  }

  async run(action) {
    const { owner } = this;
    const { file, remux } = owner;
    try {
      if (action.kind === "read_chunk") {
        const end = Math.min(file.size, action.offset + action.length);
        const bytes = new Uint8Array(await file.slice(action.offset, end).arrayBuffer());
        if (!this.closed) this.server.provide_chunk(action.index, bytes);
      } else if (action.kind === "remux_index") {
        const bytes = await remux.index();
        if (!this.closed) this.server.provide_mse_index(bytes);
      } else if (action.kind === "remux_init") {
        const bytes = await remux.init(action.track);
        if (!this.closed) this.server.provide_mse_init(action.track, bytes);
      } else if (action.kind === "remux_segment") {
        const bytes = await remux.segment(action.track, action.segment);
        if (!this.closed) this.server.provide_mse_segment(action.track, action.segment, bytes);
      }
    } catch {
      if (this.closed) return;
      if (action.kind === "read_chunk") this.server.fail_chunk(action.index);
      else if (action.kind === "remux_index") this.server.fail_mse_index();
      else if (action.kind === "remux_init") this.server.fail_mse_init(action.track);
      else if (action.kind === "remux_segment") this.server.fail_mse_segment(action.track, action.segment);
    }
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    if (this.dc) {
      this.dc.onopen = null;
      this.dc.onmessage = null;
      this.dc.onbufferedamountlow = null;
      this.dc.onclose = null;
      try { this.dc.close(); } catch {}
    }
    if (this.pc) {
      this.pc.ondatachannel = null;
      this.pc.onconnectionstatechange = null;
      try { this.pc.close(); } catch {}
    }
    try { this.server.free(); } catch {}
  }
}

export class HostStreamController {
  constructor({ now, getDuration, onAnswer, onFail, onOver, onStateChange }) {
    this.now = now;
    this.getDuration = getDuration;
    this.onAnswer = onAnswer;
    this.onFail = onFail;
    this.onOver = onOver;
    this.onStateChange = onStateChange;

    this.file = null;
    this.media = null;
    this.chunkSize = 256 * 1024;
    this.digest = "";
    this.hashTable = null;
    this.remux = null;

    this.sessions = new Map();
    this.error = null;
  }

  setFile({ file, media, chunkSize, digest, hashTable, remux }) {
    this.stopAll();
    this.file = file || null;
    this.media = media || null;
    this.chunkSize = chunkSize || 256 * 1024;
    this.digest = digest || "";
    this.hashTable = hashTable || null;
    this.remux = remux || null;
    this.error = null;
  }

  active() {
    return this.sessions.size > 0;
  }

  describeFilm(id, sdp) {
    const duration = this.remux?.mse?.duration || this.getDuration() || 0;
    return {
      id,
      sdp,
      media: this.media,
      file_name: this.file.name,
      duration: Number.isFinite(duration) && duration >= 0 ? duration : 0,
      chunk_size: this.chunkSize,
      hash_table_digest: this.digest,
      mse: this.remux?.mse || null,
      subtitle_tracks: [],
    };
  }

  async handleOffer(id, sdp) {
    this.handleRemoteStop(id);
    if (!this.file || !this.media || !this.hashTable) {
      this.onFail?.(id);
      return;
    }
    this.error = null;
    const session = new HostStreamSession(this, id);
    this.sessions.set(id, session);
    this.onStateChange?.();
    await session.answer(sdp);
  }

  handleRemoteStop(id) {
    const session = this.sessions.get(id);
    if (!session) return;
    this.sessions.delete(id);
    session.close();
    this.onStateChange?.();
  }

  pump() {
    for (const session of Array.from(this.sessions.values())) session.pump();
  }

  least() {
    let least = null;
    for (const session of this.sessions.values()) {
      const seconds = session.server.need();
      if (seconds === null) continue;
      least = least === null ? seconds : Math.min(least, seconds);
    }
    return least;
  }

  finish(session) {
    if (this.sessions.get(session.id) === session) this.sessions.delete(session.id);
    session.close();
    this.onOver?.(session.id);
    this.onStateChange?.();
  }

  fail(session, message) {
    if (this.sessions.get(session.id) === session) this.sessions.delete(session.id);
    session.close();
    this.error = message;
    this.onFail?.(session.id);
    this.onStateChange?.();
  }

  stopAll() {
    for (const session of this.sessions.values()) session.close();
    this.sessions.clear();
  }

  metrics() {
    const sessions = Array.from(this.sessions.values());
    const streaming = sessions.filter((session) => session.phase === "streaming");
    const slowest = Math.min(...sessions.map((session) => session.server.unique_chunks()));
    const phase = streaming.length ? "streaming" : sessions.length ? "connecting" : this.error ? "failed" : "idle";
    return {
      phase,
      viewers: sessions.length,
      bps: streaming.reduce((sum, session) => sum + session.bps, 0),
      uniqueChunks: sessions.length ? slowest : 0,
      totalChunks: sessions.length ? sessions[0].server.total_chunks() : 0,
      remux: Boolean(this.remux && this.remux.mse),
      error: this.error,
    };
  }
}
