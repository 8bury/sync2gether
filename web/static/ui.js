import { awaitsMe, joined, waitedFor } from "./people.js";

export const ICON_PLAY = `<polygon points="7,4 20,12 7,20" fill="currentColor"/>`;
export const ICON_PAUSE = `<rect x="6" y="4.5" width="4.5" height="15" rx="1" fill="currentColor"/><rect x="13.5" y="4.5" width="4.5" height="15" rx="1" fill="currentColor"/>`;
export const ICON_CANCEL = `<path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>`;
export const ICON_VOL_ON = `<polygon points="4,9.5 8,9.5 13,5 13,19 8,14.5 4,14.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M16 8.5a5 5 0 0 1 0 7M18.8 6a8.5 8.5 0 0 1 0 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>`;
export const ICON_VOL_MUTED = `<polygon points="4,9.5 8,9.5 13,5 13,19 8,14.5 4,14.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M16 9l5 6M21 9l-5 6" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>`;
export const ICON_INFO = `<svg viewBox="0 0 16 16" width="15" height="15"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M8 7v4M8 4.8v.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>`;
export const ICON_ALERT = `<svg viewBox="0 0 16 16" width="15" height="15"><path d="M8 2.2L14.2 13H1.8L8 2.2z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/><path d="M8 6.2v3.2M8 11.4v.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>`;

export function formatTime(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const s = Math.floor(seconds % 60).toString().padStart(2, "0");
  const m = Math.floor(seconds / 60) % 60;
  const h = Math.floor(seconds / 3600);
  return h > 0 ? `${h}:${m.toString().padStart(2, "0")}:${s}` : `${m}:${s}`;
}

export function mediaTitle(fileName) {
  if (!fileName) return "";
  const dot = fileName.lastIndexOf(".");
  const stem = dot > 0 ? fileName.slice(0, dot) : fileName;
  return stem.trim() || fileName;
}

export function lengthLabel(seconds) {
  const minutes = Math.round(Math.max(0, seconds) / 60);
  return minutes >= 60 ? `${Math.floor(minutes / 60)}h${String(minutes % 60).padStart(2, "0")}` : `${Math.max(1, minutes)} min`;
}

const loading = (title, stream) => ({ dim: "paused", title, detail: stream ? stream.describe() : "", spinner: true });

function pausedTitle(view) {
  if (view.paused_name) return `${view.paused_name} pausou`;
  return view.paused_by === (view.role === "host" ? "Host" : "Guest") ? "Você pausou" : "Pausado";
}

export const inRoom = (view) => Boolean(view && (view.connected || view.blinking));

export function centreState(view, { stream, over }) {
  const guest = view.role !== "host";
  if (view.error) return null;
  if (guest && !inRoom(view)) return { dim: "lost", title: "Conexão perdida", detail: "Voltando para a sala…", spinner: true };
  if (stream?.phase === "failed" && (view.paused || !view.loaded)) {
    return { dim: "lost", title: view.loaded ? "O filme parou de chegar" : "O filme não chegou até aqui", detail: stream.error || "", retry: true };
  }
  const names = joined(waitedFor(view));
  if (view.episodes?.switching) {
    return view.loaded && names ? loading(`Esperando ${names} abrir o episódio…`) : loading("Carregando o próximo episódio…", stream);
  }
  if (!view.loaded) return loading("Carregando o filme…", stream);
  if (over) return { dim: "lost", ending: true };
  if (view.waiting_buffer || view.preparing || view.scheduled) {
    if (view.buffering || awaitsMe(view)) return loading("Carregando o filme…", stream);
    if (names) return { dim: "paused", title: `Esperando ${names}…`, detail: "" };
    return view.waiting_buffer ? loading("Carregando o filme…") : null;
  }
  if (view.buffering) return loading("Carregando o filme…", stream);
  const counting = view.episodes?.countdown_ms !== null && view.episodes?.countdown_ms !== undefined;
  if (!view.paused || view.blocked || counting) return null;
  return { dim: "paused", title: pausedTitle(view), calm: true, detail: `em ${formatTime(view.position)}` };
}

export function bannerState(view, notice, toast, hint) {
  if (view.error) return { text: view.error, kind: "alert" };
  if (view.blocked && !view.buffering) return { text: "A reprodução foi interrompida. Aguardando o player…", kind: "alert" };
  const offline = view.relay_offline ? "Sem contato com o servidor. Tentando de novo…" : null;
  const text = notice || view.notice || toast || hint || offline;
  return text ? { text, kind: notice ? "alert" : "info" } : null;
}

export function metricsText(view) {
  const parts = [];
  if (Number.isFinite(view.drift_ms)) parts.push(`Diferença: ${Math.abs(view.drift_ms).toFixed(0)} ms`);
  if (view.connected && view.clock_ready && Number.isFinite(view.rtt_ms) && view.rtt_ms > 0) parts.push(`Ida e volta: ${Math.round(view.rtt_ms)} ms`);
  return parts.join(" · ");
}

export function speedText(bps) {
  if (!Number.isFinite(bps) || bps <= 0) return "";
  return bps >= 1e6 ? `${(bps / 1e6).toFixed(1).replace(".", ",")} Mbit/s` : `${Math.round(bps / 1e3)} kbit/s`;
}

export const RTC_LABEL = "sync2gether-stream";
export const ICE_SERVERS = [{ urls: ["stun:stun.cloudflare.com:3478", "stun:stun.l.google.com:19302"] }];
const PUBLIC_ADDRESS_WAIT_MS = 100;
const GATHER_LIMIT_MS = 2000;

export function hex(bytes) {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function unhex(text) {
  const pairs = text.match(/[0-9a-f]{2}/gi) || [];
  return new Uint8Array(pairs.map((p) => parseInt(p, 16)));
}

export function waitIceGathered(pc, timeoutMs, onAbort) {
  if (pc.iceGatheringState === "complete" || pc.signalingState === "closed") return Promise.resolve();
  const limit = Math.min(Number(timeoutMs) || GATHER_LIMIT_MS, GATHER_LIMIT_MS);
  return new Promise((resolve) => {
    let done = false;
    let afterFirst = null;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      clearTimeout(afterFirst);
      try {
        pc.removeEventListener("icegatheringstatechange", onState);
        pc.removeEventListener("icecandidate", onCandidate);
      } catch {}
      resolve();
    };
    const onState = () => {
      if (pc.iceGatheringState === "complete" || pc.signalingState === "closed") finish();
    };
    const onCandidate = (event) => {
      const candidate = event && event.candidate;
      if (!candidate || candidate.type !== "srflx" || afterFirst !== null) return;
      afterFirst = setTimeout(finish, PUBLIC_ADDRESS_WAIT_MS);
    };
    const timer = setTimeout(finish, limit);
    pc.addEventListener("icegatheringstatechange", onState);
    pc.addEventListener("icecandidate", onCandidate);
    onState();
    if (typeof onAbort === "function") onAbort(finish);
  });
}
