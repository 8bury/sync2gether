import { WebStreamClient } from "./pkg/sync2gether_web.js";
import { MseController, isMseSupported } from "./mse.js";
import { SegmentStore, memoryBudget } from "./segment-store.js";
import { ICE_SERVERS, RTC_LABEL as LABEL, speedText, waitIceGathered } from "./ui.js";

const GATHER_MS = 4000;
const ANSWER_MS = 20000;
const CONNECT_MS = 15000;
const DISCONNECT_MS = 5000;
const STORE_OPEN_MS = 5000;
const STALL_MS = 15000;
const MAX_SEND_BYTES = 4 * 1024 * 1024;
const BACKOFF_MS = [300, 1000, 2000, 4000, 8000];
const MOST_UNANSWERED = 2;
const UNREACHABLE = "Não foi possível conectar direto ao anfitrião. A rede ou o firewall pode estar bloqueando; tente na rede local, no IPv6 ou numa VPN.";
const UNANSWERED = "Quem abriu a sala não respondeu a tempo.";
const NOT_SENT = "Quem abriu a sala não está enviando o filme agora.";
const SILENT_MS = 3000;
const LOOK_AGAIN_MS = 2000;
const SPEEDS = 8;
const PROGRESS_MS = 500;
const WAIT_NOTICE_SECS = 30;
const ACK_MS = 50;
const ACK_BYTES = 256 * 1024;
const MAX_AHEAD = 65534;
const AHEAD_STEPS = 10;
const OP_ACK = 7;
const MIME = {
  mp4: "video/mp4",
  m4v: "video/mp4",
  mov: "video/mp4",
  webm: "video/webm",
  mkv: "video/x-matroska",
  ogv: "video/ogg",
};

let current = null;
let worker = null;
let listening = false;

function mimeFor(name) {
  const extension = (name.split(".").pop() || "").toLowerCase();
  return MIME[extension] || "video/mp4";
}

function simpleHash(text) {
  let hash = 0x811c9dc5;
  const value = String(text || "");
  for (let i = 0; i < value.length; i++) {
    hash ^= value.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, "0");
}

function cacheNamespace(answer) {
  const hash = answer.media.hash.slice(0, 24);
  if (answer.mse) return `v1-mse-${hash}-${simpleHash(answer.mse.mime)}`;
  return `v1-raw-${hash}-${answer.chunk_size}-${(answer.hash_table_digest || "").slice(0, 12)}`;
}

function requestSize(opcode) {
  switch (opcode) {
    case 0:
    case 1:
    case 3:
    case 4:
      return 1;
    case 5:
      return 2;
    case 2:
      return 5;
    case 6:
      return 6;
    default:
      return 0;
  }
}

function splitRequests(bytes) {
  const out = [];
  let i = 0;
  while (i < bytes.length) {
    const size = requestSize(bytes[i]);
    if (size === 0 || i + size > bytes.length) break;
    out.push(bytes.slice(i, i + size));
    i += size;
  }
  return out;
}

function encodeAck(received, ahead) {
  const out = new Uint8Array(11);
  const view = new DataView(out.buffer);
  const high = Math.floor(received / 4294967296);
  out[0] = OP_ACK;
  view.setUint32(1, high, false);
  view.setUint32(5, received - high * 4294967296, false);
  view.setUint16(9, Math.max(0, Math.min(MAX_AHEAD, ahead)), false);
  return out;
}

function postRange(entry, bytes, total, mime) {
  try {
    entry.port.postMessage({ bytes, total, mime }, [bytes.buffer]);
  } catch {}
}

function postMissing(port) {
  try {
    port.postMessage({ missing: true, ended: true });
  } catch {}
}

function quiet(promise) {
  if (promise && typeof promise.catch === "function") promise.catch(() => {});
  return promise;
}

function streamId() {
  return (crypto.getRandomValues(new Uint32Array(1))[0] >>> 1) + 1;
}

function storeWithTimeout(namespace) {
  return new Promise((resolve) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      resolve(SegmentStore.memoryOnly(memoryBudget()));
    }, STORE_OPEN_MS);
    SegmentStore.open(namespace).then(
      (store) => {
        if (settled) {
          quiet(store.close());
          return;
        }
        settled = true;
        clearTimeout(timer);
        resolve(store);
      },
      () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(SegmentStore.memoryOnly(memoryBudget()));
      },
    );
  });
}

function onServiceWorkerMessage(event) {
  const port = event.ports[0];
  const data = event.data;
  if (!data) return;
  if (data.type === "range") {
    if (!port) return;
    if (current && current.id === data.id) {
      current.range(data, port);
    } else {
      postMissing(port);
    }
    return;
  }
  if (data.type === "range_abort" && current) current.abortRange(data);
}

async function serviceWorker() {
  if (!("serviceWorker" in navigator)) {
    throw new Error("Este navegador não consegue receber o filme nesta página. Use o app ou o seu arquivo.");
  }
  if (!listening) {
    listening = true;
    navigator.serviceWorker.addEventListener("message", onServiceWorkerMessage);
  }
  if (!worker) {
    worker = navigator.serviceWorker.register("sw.js", { scope: "./" }).catch((error) => {
      worker = null;
      throw error;
    });
  }
  await worker;
  await navigator.serviceWorker.ready;
  if (navigator.serviceWorker.controller) return;
  let timer = null;
  let onController = null;
  try {
    await new Promise((resolve, reject) => {
      timer = setTimeout(() => reject(new Error("Não foi possível preparar esta aba. Recarregue a página e tente de novo.")), 5000);
      onController = () => resolve();
      navigator.serviceWorker.addEventListener("controllerchange", onController);
    });
  } finally {
    if (timer !== null) clearTimeout(timer);
    if (onController) navigator.serviceWorker.removeEventListener("controllerchange", onController);
  }
}

const gathered = (pc, onAbort) => waitIceGathered(pc, GATHER_MS, onAbort);

class Stream {
  constructor({
    guest,
    player,
    pump,
    now,
    onTracksChange,
    onSubtitleTracks,
    preferredAudioTrack,
    onStreamConfirmed,
  }) {
    this.guest = guest;
    this.player = player;
    this.ask = pump;
    this.now = now;
    this.onTracksChange = onTracksChange;
    this.onSubtitleTracks = onSubtitleTracks;
    this.preferredAudioTrack = preferredAudioTrack;
    this.onStreamConfirmed = onStreamConfirmed;
    this.id = streamId();
    this.offer = null;
    this.phase = "preparing";
    this.error = null;
    this.client = null;
    this.mse = null;
    this.store = null;
    this.storeNamespace = null;
    this.answer = null;
    this.started = false;
    this.pending = [];
    this.pc = null;
    this.dc = null;
    this.answerTimer = null;
    this.connectTimer = null;
    this.disconnectTimer = null;
    this.reconnectTimer = null;
    this.reconnectAttempts = 0;
    this.waitingAnswer = false;
    this.awaitingOpen = false;
    this.opened = false;
    this.unanswered = 0;
    this.closed = false;
    this.purgeStore = false;
    this.transportGen = 0;
    this.abortGather = null;
    this.diskReading = new Set();
    this.diskMissing = new Set();
    this.hashesStored = false;
    this.lastArrival = 0;
    this.lastProgress = 0;
    this.lastBytes = 0;
    this.bps = 0;
    this.initialPosition = 0;
    this.retryingAttempt = false;
    this.lastRelayConnected = false;
    this.lookAt = null;
    this.speeds = [];
    this.heardBytes = 0;
    this.toldBytes = 0;
    this.toldAhead = 0;
    this.toldAt = 0;
    this.ackTimer = null;
  }

  async start() {
    current = this;
    try {
      const view = JSON.parse(this.guest.view());
      this.initialPosition = view.episodes?.switching ? 0 : Math.max(0, Number(view.position) || 0);
    } catch {}
    try {
      const sent = await this.negotiate(streamId());
      if (!sent) throw new Error(NOT_SENT);
    } catch (error) {
      this.fail(String(error && error.message || error), true);
    }
  }

  async negotiate(id) {
    this.offer = id;
    this.closeTransport();
    const gen = this.transportGen;
    this.waitingAnswer = false;
    const sdp = await this.connectTransport(gen);
    if (sdp === null || this.closed || this.phase === "failed" || gen !== this.transportGen) return false;
    if (!this.guest.stream_offer(this.offer, sdp, this.now())) return false;
    this.waitingAnswer = true;
    if (!this.started) this.phase = "negotiating";
    this.clearAnswerTimer();
    this.answerTimer = setTimeout(() => {
      this.answerTimer = null;
      if (this.waitingAnswer && gen === this.transportGen) this.scheduleReconnect("answer timeout");
    }, ANSWER_MS);
    this.ask();
    return true;
  }

  async connectTransport(gen) {
    const pc = new RTCPeerConnection({ iceServers: ICE_SERVERS });
    const dc = pc.createDataChannel(LABEL, { ordered: true });
    dc.binaryType = "arraybuffer";
    this.pc = pc;
    this.dc = dc;
    dc.onopen = () => {
      if (this.dc === dc && gen === this.transportGen) this.onOpen();
    };
    dc.onmessage = (event) => {
      if (this.dc === dc && gen === this.transportGen) this.onMessage(event);
    };
    dc.onclose = () => {
      if (this.dc === dc && gen === this.transportGen) this.scheduleReconnect("data channel closed");
    };
    dc.onerror = () => {
      if (this.dc === dc && gen === this.transportGen) this.scheduleReconnect("data channel error");
    };
    pc.oniceconnectionstatechange = () => this.onIceState(pc);
    pc.onconnectionstatechange = () => this.onConnectionState(pc);
    await pc.setLocalDescription(await pc.createOffer());
    if (this.closed || this.pc !== pc || gen !== this.transportGen) return null;
    await gathered(pc, (abort) => { this.abortGather = abort; });
    this.abortGather = null;
    if (this.closed || this.pc !== pc || gen !== this.transportGen) return null;
    return pc.localDescription ? pc.localDescription.sdp : null;
  }

  closeTransport() {
    this.transportGen += 1;
    const abort = this.abortGather;
    this.abortGather = null;
    if (abort) {
      try { abort(); } catch {}
    }
    this.clearAnswerTimer();
    this.clearConnectTimer();
    this.clearDisconnectTimer();
    this.clearAckTimer();
    this.waitingAnswer = false;
    this.awaitingOpen = false;
    const dc = this.dc;
    const pc = this.pc;
    this.dc = null;
    this.pc = null;
    if (dc) {
      dc.onopen = null;
      dc.onmessage = null;
      dc.onclose = null;
      dc.onerror = null;
      try { dc.close(); } catch {}
    }
    if (pc) {
      pc.oniceconnectionstatechange = null;
      pc.onconnectionstatechange = null;
      try { pc.close(); } catch {}
    }
  }

  onOpen() {
    this.clearConnectTimer();
    this.clearDisconnectTimer();
    this.clearAnswerTimer();
    this.waitingAnswer = false;
    this.awaitingOpen = false;
    this.opened = true;
    this.reconnectAttempts = 0;
    this.lastArrival = this.now();
    this.heardBytes = 0;
    this.toldBytes = 0;
    this.toldAhead = 0;
    this.toldAt = this.now();
    this.clearAckTimer();
    this.phase = "streaming";
    if (this.mse) {
      this.mse.onOpen();
    } else {
      this.begin();
      this.serve();
      this.flush();
    }
    this.ask();
  }

  onIceState(pc) {
    if (this.closed || this.pc !== pc) return;
    const state = pc.iceConnectionState;
    if (state === "connected" || state === "completed") {
      this.clearDisconnectTimer();
      return;
    }
    if (state === "disconnected") {
      this.armDisconnect();
      return;
    }
    if (state === "failed" || state === "closed") this.scheduleReconnect(`ice ${state}`);
  }

  onConnectionState(pc) {
    if (this.closed || this.pc !== pc) return;
    const state = pc.connectionState;
    if (state === "connected") {
      this.clearDisconnectTimer();
      return;
    }
    if (state === "disconnected") {
      this.armDisconnect();
      return;
    }
    if (state === "failed" || state === "closed") this.scheduleReconnect(`transport ${state}`);
  }

  armDisconnect() {
    if (this.disconnectTimer !== null) return;
    const pc = this.pc;
    const gen = this.transportGen;
    this.disconnectTimer = setTimeout(() => {
      this.disconnectTimer = null;
      if (this.closed || this.phase === "failed" || this.pc !== pc || gen !== this.transportGen) return;
      const iceHealthy = pc.iceConnectionState === "connected" || pc.iceConnectionState === "completed";
      const connHealthy = !pc.connectionState || pc.connectionState === "connected";
      if (iceHealthy && connHealthy) return;
      this.scheduleReconnect("transport disconnected");
    }, DISCONNECT_MS);
  }

  hopeless(reason) {
    if (this.opened || !this.relayConnected()) return null;
    if (this.awaitingOpen) return UNREACHABLE;
    if (reason === "answer timeout") this.unanswered += 1;
    if (this.unanswered >= MOST_UNANSWERED) return UNANSWERED;
    return this.reconnectAttempts >= BACKOFF_MS.length ? NOT_SENT : null;
  }

  scheduleReconnect(reason) {
    if (this.closed || this.phase === "failed") return;
    if (this.reconnectTimer !== null) return;
    const why = this.hopeless(reason);
    if (why) {
      this.fail(why, true);
      return;
    }
    this.clearAnswerTimer();
    this.clearConnectTimer();
    this.clearDisconnectTimer();
    if (!this.relayConnected()) {
      this.phase = "reconnecting";
      this.ask();
      return;
    }
    const attempt = this.reconnectAttempts;
    this.reconnectAttempts += 1;
    if (this.mse) {
      this.mse.onTransportLost();
    } else if (this.client && typeof this.client.reset_transport === "function") {
      this.client.reset_transport();
    }
    this.closeTransport();
    this.phase = "reconnecting";
    const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)];
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.attempt();
    }, delay);
    this.ask();
  }

  async attempt() {
    if (this.closed || this.phase === "failed" || this.retryingAttempt) return;
    if (!this.relayConnected()) {
      this.phase = "reconnecting";
      this.ask();
      return;
    }
    const id = streamId();
    this.retryingAttempt = true;
    try {
      const sent = await this.negotiate(id);
      if (!sent && !this.closed && this.phase !== "failed" && this.offer === id) {
        this.scheduleReconnect("offer refused");
      }
    } catch (error) {
      if (!this.closed && this.phase !== "failed" && this.offer === id) {
        this.scheduleReconnect(String(error && error.message || error));
      }
    } finally {
      this.retryingAttempt = false;
    }
  }

  controlBack() {
    if (this.closed || this.phase === "failed") {
      this.lookAt = null;
      return;
    }
    this.reconnectAttempts = 0;
    this.error = null;
    if (this.phase === "reconnecting") {
      this.lookAt = null;
      if (this.reconnectTimer !== null) {
        clearTimeout(this.reconnectTimer);
        this.reconnectTimer = null;
      }
      this.attempt();
      return;
    }
    const silent = this.silentFor();
    if (this.phase === "streaming" && this.waitingForBytes() && silent >= SILENT_MS) {
      this.lookAt = this.now() + LOOK_AGAIN_MS;
      return;
    }
    this.lookAt = null;
  }

  lookAtSilence(now) {
    if (this.lookAt === null) return;
    if (now < this.lookAt) return;
    this.lookAt = null;
    if (this.closed || this.phase !== "streaming" || !this.waitingForBytes()) return;
    if (this.silentFor() < SILENT_MS) return;
    this.scheduleReconnect("silent stream");
  }

  silentFor() {
    if (this.lastArrival === 0) return 0;
    return this.now() - this.lastArrival;
  }

  waitingForBytes() {
    if (this.mse) return this.mse.waitingForBytes();
    if (!this.client || typeof this.client.in_flight_indices !== "function") return false;
    try {
      return (this.client.in_flight_indices() || []).length > 0;
    } catch {
      return false;
    }
  }

  relayConnected() {
    try { return Boolean(JSON.parse(this.guest.view()).connected); } catch { return false; }
  }

  command(command) {
    if (command.kind === "stream_answer" && command.answer.id === this.offer) {
      this.accept(command.answer);
    } else if (command.kind === "stream_stopped" && (command.ended || command.id === this.offer)) {
      this.stopped(Boolean(command.ended));
    }
  }

  hostStreaming() {
    try {
      const view = JSON.parse(this.guest.view());
      return Boolean(view.host_web_stream && view.host_media);
    } catch {
      return true;
    }
  }

  stopped(ended) {
    if (this.closed || this.phase === "failed") return;
    if (!ended && !this.opened && this.awaitingOpen) {
      this.fail(UNREACHABLE, false);
      return;
    }
    if (ended) {
      this.fail("Quem abriu a sala parou de enviar o filme.", false);
      return;
    }
    const recovering = this.phase === "reconnecting"
      || this.phase === "negotiating"
      || this.phase === "connecting"
      || this.awaitingOpen;
    if ((this.started || this.phase === "negotiating") && recovering && this.hostStreaming()) {
      this.scheduleReconnect("host refused the offer");
      return;
    }
    this.fail("Quem abriu a sala parou de enviar o filme.", false);
  }

  async accept(answer) {
    if (!this.waitingAnswer || this.closed || this.phase === "failed") return;
    const gen = this.transportGen;
    const pc = this.pc;
    if (!pc) return;
    this.clearAnswerTimer();
    this.waitingAnswer = false;
    const previous = this.answer;
    const reuse = Boolean(previous
      && previous.media
      && previous.media.hash === answer.media.hash
      && Boolean(previous.mse) === Boolean(answer.mse)
      && (this.mse || this.client));
    this.answer = answer;
    this.onSubtitleTracks?.(Array.isArray(answer.subtitle_tracks) ? answer.subtitle_tracks : []);
    try {
      await this.prepare(answer, reuse);
    } catch (error) {
      if (!this.closed && gen === this.transportGen) {
        this.fail(String(error && error.message || error), true);
      }
      return;
    }
    if (this.closed || this.phase === "failed" || this.pc !== pc || gen !== this.transportGen) return;
    this.phase = this.started ? "reconnecting" : "connecting";
    this.awaitingOpen = true;
    this.ask();
    try {
      await pc.setRemoteDescription({ type: "answer", sdp: answer.sdp });
    } catch {
      if (!this.closed && gen === this.transportGen) {
        this.fail("A resposta de quem abriu a sala não pôde ser usada.", true);
      }
      return;
    }
    if (this.closed || !this.awaitingOpen || this.pc !== pc || gen !== this.transportGen) return;
    this.clearConnectTimer();
    this.connectTimer = setTimeout(() => {
      this.connectTimer = null;
      if (this.awaitingOpen && this.pc === pc && gen === this.transportGen) {
        this.scheduleReconnect("connect timeout");
      }
    }, CONNECT_MS);
  }

  async prepare(answer, reuse) {
    if (reuse) return;
    if (this.started) this.player.unload(this.guest.generation());
    this.releaseSession();
    this.id = streamId();
    for (const { port } of this.pending) postMissing(port);
    this.pending = [];
    if (answer.mse) {
      if (!isMseSupported(answer.mse.mime)) {
        throw new Error("Este navegador não toca o vídeo deste arquivo. Use o app.");
      }
      const store = await this.openStore(answer);
      if (this.closed || this.phase === "failed") {
        quiet(store.close());
        return;
      }
      this.mse = new MseController({
        answer,
        store,
        video: this.player.video,
        player: this.player,
        guest: this.guest,
        send: (bytes) => this.send(bytes),
        fail: (message, notify) => this.fail(message, notify),
        onTracksChange: (tracks, active) => this.onTracksChange?.(tracks, active),
        preferredAudioTrack: this.preferredAudioTrack,
        onStall: () => this.scheduleReconnect("mse stalled"),
        initialPosition: this.initialPosition,
        ask: () => {
          const wasStarted = this.started;
          this.started = Boolean(this.mse?.started);
          if (!wasStarted && this.started) {
            this.onStreamConfirmed?.(this.storeNamespace);
          }
          this.ask();
        },
      });
      return;
    }
    await serviceWorker();
    if (this.closed || this.phase === "failed") return;
    const store = await this.openStore(answer);
    if (this.closed || this.phase === "failed") {
      quiet(store.close());
      return;
    }
    const client = new WebStreamClient(
      answer.media.bytes,
      answer.chunk_size,
      answer.hash_table_digest,
      memoryBudget(),
    );
    this.client = client;
    await this.hydrate(store, client);
    if (!this.closed && this.client === client && client.ready()) {
      this.begin();
      this.serve();
    }
  }

  async openStore(answer) {
    const namespace = cacheNamespace(answer);
    if (this.store && this.storeNamespace === namespace) return this.store;
    if (this.store) {
      quiet(this.store.close());
      this.store = null;
      this.storeNamespace = null;
    }
    const store = await storeWithTimeout(namespace);
    this.storeNamespace = namespace;
    this.store = store;
    return store;
  }

  async hydrate(store, client) {
    if (typeof client.set_hash_table === "function") {
      try {
        const table = await store.getMeta("hashes");
        if (table && table.byteLength && client.set_hash_table(table)) this.hashesStored = true;
      } catch {}
    }
    if (this.closed || typeof client.mark_disk_cached !== "function") return;
    try {
      const chunks = await store.listChunks();
      const indices = [];
      for (const chunk of chunks || []) {
        const index = typeof chunk === "number" ? chunk : Number(chunk && (chunk.index ?? chunk.id));
        if (Number.isInteger(index) && index >= 0) indices.push(index);
      }
      if (indices.length) client.mark_disk_cached(new Uint32Array(indices));
    } catch {}
  }

  persist() {
    const client = this.client;
    if (!client || !this.store) return;
    if (!this.hashesStored && typeof client.hash_table_bytes === "function") {
      try {
        const table = client.hash_table_bytes();
        if (table && table.byteLength) {
          this.hashesStored = true;
          quiet(this.store.putMeta("hashes", table));
        }
      } catch {}
    }
    if (typeof client.take_verified_indices !== "function") return;
    let indices = null;
    try {
      indices = client.take_verified_indices();
    } catch {
      return;
    }
    if (!indices || !indices.length) return;
    for (const index of indices) {
      let bytes = null;
      try {
        bytes = client.get_chunk(index);
      } catch {
        continue;
      }
      if (!bytes || !bytes.byteLength) continue;
      this.store.putChunk(index, bytes).then((stored) => {
        if (!stored || this.closed || this.client !== client) return;
        try { client.mark_disk_cached([index]); } catch {}
      }, () => {});
    }
  }

  noteSpeed(bps) {
    const client = this.client;
    if (!client || typeof client.set_speeds !== "function" || !(bps > 0)) return;
    this.speeds.push(bps);
    if (this.speeds.length > SPEEDS) this.speeds.shift();
    try { client.set_speeds(this.speeds); } catch {}
  }

  onMessage(event) {
    if (this.closed) return;
    this.countArrival(event.data);
    if (!(event.data instanceof ArrayBuffer)) return;
    this.lastArrival = this.now();
    if (this.mse) {
      this.mse.onMessage(event.data);
      this.started = this.mse.started;
      return;
    }
    if (!this.client) return;
    try {
      this.client.on_message(new Uint8Array(event.data));
    } catch (error) {
      this.fail(String(error && error.message || error), true);
      return;
    }
    const error = this.client.error();
    if (error) {
      this.fail(error, true);
      return;
    }
    this.persist();
    this.begin();
    this.serve();
    this.flush();
  }

  send(bytes) {
    const dc = this.dc;
    if (!dc || dc.readyState !== "open") return false;
    if (dc.bufferedAmount >= MAX_SEND_BYTES) return false;
    try {
      dc.send(bytes);
      return true;
    } catch {
      return false;
    }
  }

  countArrival(data) {
    const size = data && typeof data.byteLength === "number" ? data.byteLength : 0;
    if (size <= 0) return;
    this.heardBytes += size;
    this.checkAck();
  }

  checkAck() {
    if (this.closed || this.heardBytes <= this.toldBytes) return;
    const elapsed = this.now() - this.toldAt;
    if (elapsed < ACK_MS && this.heardBytes - this.toldBytes < ACK_BYTES) {
      this.armAck();
      return;
    }
    this.reportAck();
  }

  armAck() {
    if (this.ackTimer !== null || this.closed) return;
    this.ackTimer = setTimeout(() => {
      this.ackTimer = null;
      this.reportAck();
    }, ACK_MS);
  }

  reportAck() {
    const dc = this.dc;
    if (this.closed || !dc || dc.readyState !== "open") return false;
    const received = this.heardBytes;
    const ahead = Math.floor(this.secondsAhead() * AHEAD_STEPS);
    if (received === this.toldBytes && ahead === this.toldAhead) return false;
    this.toldBytes = received;
    this.toldAhead = ahead;
    this.toldAt = this.now();
    this.clearAckTimer();
    try {
      dc.send(encodeAck(received, ahead));
      return true;
    } catch {
      return false;
    }
  }

  secondsAhead() {
    if (this.mse) return this.mse.secondsAhead();
    return this.directAhead();
  }

  directAhead() {
    const cur = Number(this.player.video?.currentTime) || 0;
    const until = this.player.bufferedUntil ? Number(this.player.bufferedUntil()) || 0 : 0;
    const seconds = Math.max(0, until - cur);
    const total = Number(this.answer?.media?.bytes) || 0;
    const duration = Number(this.answer?.duration) || 0;
    if (total <= 0 || duration <= 0 || !this.client) return seconds;
    let bytes = 0;
    try {
      bytes = Number(this.client.ahead_bytes()) || 0;
    } catch {
      bytes = 0;
    }
    return seconds + Math.max(0, bytes * duration / total);
  }

  clearAckTimer() {
    if (this.ackTimer !== null) {
      clearTimeout(this.ackTimer);
      this.ackTimer = null;
    }
  }

  audioTracks() {
    return this.mse ? this.mse.tracks : [];
  }
  activeAudioTrack() {
    return this.mse ? this.mse.activeTrack : null;
  }

  selectAudioTrack(trackIndex) {
    return this.mse ? this.mse.selectAudioTrack(trackIndex) : false;
  }

  flush() {
    const dc = this.dc;
    if (!this.client || !dc || dc.readyState !== "open") return false;
    if (dc.bufferedAmount >= MAX_SEND_BYTES) return false;
    let requests = null;
    try {
      requests = splitRequests(this.client.take_requests());
    } catch {
      return false;
    }
    for (const request of requests) {
      try {
        dc.send(request);
      } catch {
        this.scheduleReconnect("data channel send failed");
        return false;
      }
    }
    return true;
  }

  begin() {
    if (this.started || !this.client || !this.client.ready()) return;
    this.started = true;
    const answer = this.answer;
    const generation = this.guest.stream_started(answer.media.hash, answer.media.bytes, answer.file_name);
    this.player.load(`stream/${this.id}/${encodeURIComponent(answer.file_name)}`, generation);
    this.onStreamConfirmed?.(this.storeNamespace);
    this.ask();
  }

  range(request, port) {
    if (this.closed) {
      postMissing(port);
      return;
    }
    this.pending.push({
      start: request.start,
      end: request.end,
      reqId: request.reqId === undefined || request.reqId === null ? null : request.reqId,
      port,
    });
    this.serve();
    this.flush();
  }

  abortRange(message) {
    if (!this.pending.length) return;
    if (message.reqId !== undefined && message.reqId !== null) {
      this.pending = this.pending.filter((entry) => entry.reqId !== message.reqId);
      return;
    }
    if (message.start !== undefined && message.end !== undefined) {
      this.pending = this.pending.filter((entry) => !(entry.start === message.start && entry.end === message.end));
    }
  }

  serve() {
    const client = this.client;
    if (!client || this.closed || !this.answer || !this.pending.length) return;
    const total = client.file_size();
    const mime = mimeFor(this.answer.file_name);
    const keep = [];
    for (const entry of this.pending) {
      if (total > 0 && entry.start >= total) {
        postRange(entry, new Uint8Array(0), total, mime);
        continue;
      }
      let bytes = null;
      try {
        bytes = client.read(entry.start, entry.end);
      } catch {
        keep.push(entry);
        continue;
      }
      if (bytes) {
        postRange(entry, bytes, total, mime);
        continue;
      }
      const index = this.missingChunk(entry.start, entry.end);
      if (index !== null) this.readFromDisk(index);
      keep.push(entry);
    }
    this.pending = keep;
  }

  missingChunk(start, end) {
    if (typeof this.client.missing_disk_chunk !== "function") return null;
    try {
      const index = this.client.missing_disk_chunk(start, end);
      if (!Number.isInteger(index) || index < 0) return null;
      return this.diskMissing.has(index) ? null : index;
    } catch {
      return null;
    }
  }

  readFromDisk(index) {
    const store = this.store;
    const client = this.client;
    if (!store || !client || typeof client.hydrate_chunk !== "function") return;
    if (this.diskReading.has(index)) return;
    this.diskReading.add(index);
    let reading = null;
    try {
      reading = Promise.resolve(store.getChunk(index));
    } catch {
      this.diskReading.delete(index);
      return;
    }
    quiet(reading.then((bytes) => {
      if (this.closed || this.client !== client) return;
      let ok = false;
      if (bytes && bytes.byteLength) {
        try {
          ok = Boolean(client.hydrate_chunk(index, bytes));
        } catch {
          ok = false;
        }
      }
      if (!ok) {
        this.diskMissing.add(index);
        if (typeof store.deleteChunk === "function") quiet(store.deleteChunk(index));
        if (typeof client.unmark_disk_cached === "function") {
          try { client.unmark_disk_cached(index); } catch {}
        }
      }
    }).finally(() => {
      this.diskReading.delete(index);
      if (this.closed) return;
      this.serve();
      this.flush();
    }));
  }

  pump() {
    if (this.closed || this.phase === "failed") return;
    this.checkAck();
    const relayConnected = this.relayConnected();
    if (relayConnected !== this.lastRelayConnected) {
      this.lastRelayConnected = relayConnected;
      if (relayConnected) this.controlBack();
      else this.lookAt = null;
    }
    this.lookAtSilence(this.now());
    if (!this.client && !this.mse) return;
    if (this.mse) {
      this.mse.pump();
    } else {
      this.flush();
    }
    const time = this.now();
    this.watch(time);
    if (time - this.lastProgress < PROGRESS_MS) return;
    const elapsed = Math.max(1, time - this.lastProgress);
    const received = this.mse ? this.mse.receivedBytes : this.client.received_bytes();
    this.bps = this.lastProgress ? Math.round((received - this.lastBytes) * 8000 / elapsed) : 0;
    if (this.mse && this.lastProgress && this.phase === "streaming") this.mse.noteRate(this.bps);
    if (!this.mse && this.lastProgress && this.phase === "streaming") this.noteSpeed(this.bps);
    this.lastProgress = time;
    this.lastBytes = received;
    const reconnecting = this.phase !== "streaming";
    const progress = this.mse
      ? this.mse.progress(this.bps, reconnecting)
      : this.client.progress(this.bps, reconnecting);
    this.guest.stream_progress(progress);
  }

  watch(time) {
    const client = this.client;
    if (!client || this.phase !== "streaming") return;
    if (typeof client.in_flight_indices !== "function") return;
    if (this.lastArrival === 0) {
      this.lastArrival = time;
      return;
    }
    if (time - this.lastArrival < STALL_MS) return;
    this.lastArrival = time;
    let indices = null;
    try {
      indices = client.in_flight_indices();
    } catch {
      return;
    }
    if (!indices || !indices.length) return;
    this.scheduleReconnect("stalled stream");
  }

  describe() {
    switch (this.phase) {
      case "preparing":
      case "negotiating":
        return "Pedindo o filme…";
      case "connecting":
        return "Conectando a quem abriu a sala…";
      case "reconnecting":
        return this.started ? "Reconectando. O filme segue com o que já chegou." : "Reconectando…";
      case "streaming": {
        const speed = speedText(this.bps);
        if (!this.started) return "Preparando o filme…";
        if (!this.mse) return speed ? `Recebendo a ${speed}` : "Recebendo o filme";
        const summary = this.mse.summary();
        if (summary?.complete) return "O filme inteiro já chegou";
        return `${summary?.percent || 0}% recebido${speed ? `, a ${speed}` : ""}`;
      }
      default:
        return this.error || "";
    }
  }

  advice() {
    const summary = this.started && this.phase === "streaming" ? this.mse?.summary() : null;
    const wait = summary && !summary.complete ? summary.waitSeconds : null;
    if (wait === null || wait === undefined || wait < WAIT_NOTICE_SECS) return "";
    const help = wait === Infinity ? "Ele pode parar para carregar." : `Esperar uns ${Math.max(1, Math.ceil(wait / 60))} min evita pausas.`;
    return `A sua conexão é mais lenta que este filme. ${help}`;
  }

  finalProgress() {
    if (!this.mse && !this.client) return;
    try {
      const progress = this.mse
        ? this.mse.progress(this.bps, false)
        : this.client.progress(this.bps, false);
      this.guest.stream_progress(progress);
    } catch {}
  }

  releaseSession() {
    const mse = this.mse;
    const client = this.client;
    const store = this.store;
    this.mse = null;
    this.client = null;
    this.store = null;
    this.storeNamespace = null;
    this.started = false;
    this.hashesStored = false;
    this.diskReading.clear();
    this.diskMissing.clear();
    this.lastArrival = 0;
    this.lastProgress = 0;
    this.lastBytes = 0;
    this.speeds = [];
    if (mse) {
      try { mse.close(); } catch {}
    }
    if (client && typeof client.free === "function") {
      try { client.free(); } catch {}
    }
    if (store) {
      if (this.purgeStore && typeof store.purge === "function") {
        quiet(store.purge());
      } else {
        quiet(store.close());
      }
    }
  }

  clearAnswerTimer() {
    if (this.answerTimer !== null) {
      clearTimeout(this.answerTimer);
      this.answerTimer = null;
    }
  }

  clearConnectTimer() {
    if (this.connectTimer !== null) {
      clearTimeout(this.connectTimer);
      this.connectTimer = null;
    }
  }

  clearDisconnectTimer() {
    if (this.disconnectTimer !== null) {
      clearTimeout(this.disconnectTimer);
      this.disconnectTimer = null;
    }
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this.clearAnswerTimer();
    this.clearConnectTimer();
    this.clearDisconnectTimer();
    this.clearAckTimer();
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.releaseSession();
    this.onSubtitleTracks?.([]);
    for (const { port } of this.pending) postMissing(port);
    this.pending = [];
    this.closeTransport();
    if (current === this) current = null;
  }

  fail(message, notify) {
    if (this.phase === "failed") return;
    this.phase = "failed";
    this.error = message;
    this.finalProgress();
    if (notify) this.guest.stop_stream(this.now());
    if (this.started) this.player.unload(this.guest.generation());
    this.close();
    this.ask();
  }

  stop(purge = false) {
    this.purgeStore = Boolean(purge);
    if (this.phase !== "failed") {
      this.phase = "failed";
      this.error = "";
      this.guest.stop_stream(this.now());
      if (this.started) this.player.unload(this.guest.generation());
    }
    this.close();
  }

  stopForSwitch() {
    const namespace = this.storeNamespace;
    this.purgeStore = false;
    if (this.phase !== "failed") {
      this.phase = "failed";
      this.error = null;
      if (this.started) this.player.unload(this.guest.generation());
    }
    this.close();
    return namespace;
  }
}

export function createStream(context) {
  const stream = new Stream(context);
  stream.start();
  return stream;
}
