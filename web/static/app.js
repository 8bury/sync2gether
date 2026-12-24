import init, { WebGuest, parse_subtitle, shift_subtitle } from "./pkg/sync2gether_web.js";
import { Player, now } from "./player.js";
import { RELAY_URL } from "./config.js";
import { Subtitles, formatDelay } from "./subtitles.js";
import {
  HostController,
  buildHostStreamInfo,
  clearSavedHost,
  copyWithFeedback,
  hostStatusText,
  loadSavedHost,
  renderHostPrepare,
  roomLink,
} from "./host.js";
import { HostLocalMse, HostStreamController, RemuxBridge } from "./host-stream.js";
import { isMseSupported } from "./mse.js";
import { purgeNamespace, sweepStaleCaches } from "./segment-store.js";
import { EpisodesController, matchTrackPreference, supportsFolderPicker } from "./episodes.js";
import {
  ICON_ALERT,
  ICON_CANCEL,
  ICON_INFO,
  ICON_PAUSE,
  ICON_PLAY,
  ICON_VOL_MUTED,
  ICON_VOL_ON,
  SYNC_DRIFT_MS,
  centerLoadingState,
  centerNoticeState,
  formatTime,
  hex,
  personNewsText,
  isInSync,
  mediaTitle,
  peerPresence,
  setEmblem,
  unhex,
  videoBannerState,
} from "./ui.js";

const $ = (id) => document.getElementById(id);
const STORE = "sync2gether.room";
const HASH_STORE = "sync2gether.hashes";
const MAX_HASH_CACHE = 64;
const RISKY_FORMATS = /\.(mkv|avi|wmv|flv|ts|m2ts|vob|rmvb)$/i;
const CONTROLS_HIDE_MS = 3000;
const TOAST_MS = 4000;
const NOTICE_MS = 8000;
const SEEK_STEPS = 10000;
const KEY_SEEK_REPEAT_MS = 250;
const PENDING_SEEK_MS = 800;
const DBLCLICK_MS = 250;

const app = {
  role: "guest",
  guest: null,
  code: null,
  socket: null,
  connectAt: null,
  view: null,
  everConnected: false,
  hashJob: 0,
  hashWorker: null,
  ticker: null,
  objectUrl: null,
  notice: null,
  noticeUntil: 0,
  toast: null,
  toastUntil: 0,
  dragging: false,
  lastRender: 0,
  stream: null,
  wantStream: false,
  autoResumeStream: false,
  autoResumePending: false,
  hostRemux: null,
  hostLocalMse: null,
  hostRemuxNotice: null,
  hostEnded: false,
  lastActivity: 0,
  controlsVisible: true,
  popoverOpen: false,
  subtitleMenuOpen: false,
  audioTracks: [],
  activeAudioTrack: null,
  forcePrepare: false,
  prepareSettled: false,
  changingFile: false,
  unmutedVolume: 1,
  lastKeySeekAt: 0,
  pendingSeek: null,
  clickTimer: null,
  lastVideoPointerType: "mouse",
  touchControlsWereVisible: false,
  mediaSessionTitle: null,
  mediaSessionNext: false,
  mediaSessionPrev: false,
  lastPositionStateAt: 0,
  preferredAudio: null,
  preferredEmbeddedSub: null,
  pendingPurgeNamespaces: new Set(),
  folderSupported: supportsFolderPicker(),
  prevPeer: null,
  prevConnected: false,
  prevPaused: null,
  prevPausedBy: null,
  prevSync: false,
};

const player = new Player($("video"), {
  prepared: (token) => dispatch((s) => s.player_prepared(token, now())),
  started: (token, at) => {
    $("unlock").hidden = true;
    dispatch((s) => s.player_started(token, at, now()));
  },
  missed: (token) => dispatch((s) => s.player_missed(token, now())),
  error: (message) => dispatch((s) => s.player_error(message, now())),
  playing: () => { $("unlock").hidden = true; },
  externalPause: () => onExternalPause(),
  externalPlay: () => onExternalPlay(),
  isStreaming: () => guestStreamLive(),
  reloadStream: () => {
    if (app.stream?.mse && typeof app.stream.mse.reopenMediaSource === "function") {
      return app.stream.mse.reopenMediaSource();
    }
    return false;
  },
  shouldResume: () => Boolean(app.view?.playing),
  wakeAt: (delayMs) => {
    try { app.ticker?.postMessage(delayMs); } catch {}
  },
  unlock: () => { $("unlock").hidden = false; },
  muted: () => { $("unmute").hidden = false; },
  notice: (message) => { setNotice(message, NOTICE_MS); render(true); },
});

const hostStream = new HostStreamController({
  now,
  getDuration: () => player.status().duration || 0,
  onAnswer: (answer) => {
    let ok = false;
    hostCtrl.call((h) => {
      ok = h.stream_answer(JSON.stringify(answer), now());
    });
    return ok;
  },
  onFail: (id) => {
    hostCtrl.call((h) => h.stop_stream(id, now()));
  },
  onOver: (id) => {
    hostCtrl.call((h) => h.stream_over(id, now()));
  },
  onStateChange: () => render(true),
});

const hostCtrl = new HostController({
  player,
  relayUrl,
  onView: (view) => renderHostView(view, false),
  onStreamOffer: (id, sdp) => hostStream.handleOffer(id, sdp),
  onStreamStop: (id) => hostStream.handleRemoteStop(id),
  onPersonNews: showPersonNews,
  onTick: () => {
    hostStream.pump();
    app.hostLocalMse?.pump();
  },
});

export const subtitles = new Subtitles($("video"), {
  parse: (bytes) => parse_subtitle(bytes),
  shift: (vtt, delayMs) => shift_subtitle(vtt, delayMs),
  onRequestEmbedded: (index) => call((g) => g.request_subtitle(index, now())),
  onChange: () => renderSubtitles(),
});

const episodes = new EpisodesController({
  getGuest: () => app.guest,
  getView: () => app.view,
  now,
  pump,
  lookupCachedHash,
  rememberFileHash,
  onActivateFile: (file, media) => activateEpisodeFile(file, media),
  onHashingUi: (visible, text, percent) => {
    $("hashing").hidden = !visible;
    if (visible) {
      $("hashing-text").textContent = text || "Conferindo seu arquivo…";
      $("hashing-bar").style.width = `${Math.max(0, Math.min(100, percent)).toFixed(1)}%`;
    }
  },
});

function subtitleTrackLabel(track) {
  if (track.title && track.language) return `${track.title} · ${track.language}`;
  if (track.title) return track.title;
  if (track.language) return track.language;
  return `Faixa ${track.index + 1}`;
}

function audioTrackLabel(track) {
  if (track.title && track.language) return `${track.title} · ${track.language}`;
  if (track.title) return track.title;
  if (track.language) return track.language;
  return `Faixa ${track.index + 1}`;
}

function audioTrackTag(track) {
  const codec = (track.codec || "").toUpperCase();
  const ch = track.channels >= 6 ? " 5.1" : track.channels === 2 ? " 2.0" : track.channels === 1 ? " 1.0" : "";
  return `${codec}${ch}`.trim();
}

export function setAudioTracks(tracks, activeIndex) {
  app.audioTracks = Array.isArray(tracks) ? tracks : [];
  app.activeAudioTrack = activeIndex ?? null;
  renderSubtitles();
}

export function setHostRemuxNotice(notice) {
  app.hostRemuxNotice = notice || null;
  if (app.view) renderRoom(app.view);
}

export function setPopoverOpen(open) {
  app.popoverOpen = Boolean(open);
  $("room-popover").hidden = !app.popoverOpen;
  $("presence-btn").setAttribute("aria-expanded", String(app.popoverOpen));
}

function renderSubtitles() {
  const btn = $("subtitles-btn");
  const showing = subtitles.isShowing();
  btn.classList.toggle("is-active", showing);

  const hasAudio = app.audioTracks.length > 0;
  $("track-popover-title").textContent = hasAudio ? "Faixas" : "Legendas";
  btn.setAttribute("aria-label", hasAudio ? "Áudio e legendas" : "Legendas");
  btn.title = hasAudio ? "Áudio e legendas" : "Legendas";
  $("audio-section").hidden = !hasAudio;
  $("subtitle-section-label").hidden = !hasAudio;

  const audioList = $("audio-list");
  audioList.innerHTML = "";
  for (const track of app.audioTracks) {
    const selected = track.index === app.activeAudioTrack;
    const item = document.createElement("button");
    item.className = "subtitle-option" + (selected ? " is-selected" : "");
    item.type = "button";
    item.setAttribute("role", "radio");
    item.setAttribute("aria-checked", String(selected));
    item.dataset.audioIndex = String(track.index);
    const label = document.createElement("span");
    label.className = "subtitle-option-label";
    label.textContent = audioTrackLabel(track);
    label.title = label.textContent;
    item.appendChild(label);
    const tagText = audioTrackTag(track);
    if (tagText) {
      const tag = document.createElement("span");
      tag.className = "subtitle-option-tag";
      tag.textContent = tagText;
      item.appendChild(tag);
    }
    item.addEventListener("click", () => {
      noteActivity();
      app.preferredAudio = { language: track.language || null, title: track.title || null };
      if (app.stream) {
        if (app.stream.selectAudioTrack(track.index)) {
          app.activeAudioTrack = track.index;
          renderSubtitles();
        }
      } else if (app.hostLocalMse) {
        if (app.hostLocalMse.selectAudioTrack(track.index)) {
          app.activeAudioTrack = track.index;
          renderSubtitles();
        }
      } else {
        app.activeAudioTrack = track.index;
        renderSubtitles();
      }
    });
    audioList.appendChild(item);
  }

  const offBtn = $("sub-opt-off");
  const hostBtn = $("sub-opt-host");
  const localBtn = $("sub-opt-local");

  const setOpt = (el, selected) => {
    el.classList.toggle("is-selected", selected);
    el.setAttribute("aria-checked", String(selected));
  };

  setOpt(offBtn, subtitles.active === "off");

  const embeddedList = $("embedded-subtitle-list");
  embeddedList.innerHTML = "";
  embeddedList.hidden = subtitles.embeddedTracks.length === 0;
  for (const track of subtitles.embeddedTracks) {
    const selected = subtitles.active === "embedded" && subtitles.activeEmbedded === track.index;
    const loading = subtitles.loadingEmbedded === track.index;
    const item = document.createElement("button");
    item.className = "subtitle-option" + (selected ? " is-selected" : "");
    item.type = "button";
    item.setAttribute("role", "radio");
    item.setAttribute("aria-checked", String(selected));
    item.dataset.embeddedIndex = String(track.index);
    const tag = document.createElement("span");
    tag.className = "subtitle-option-tag";
    tag.textContent = loading ? "Carregando…" : "Embutida";
    item.appendChild(tag);
    const label = document.createElement("span");
    label.className = "subtitle-option-label";
    label.textContent = subtitleTrackLabel(track);
    label.title = label.textContent;
    item.appendChild(label);
    item.addEventListener("click", () => {
      noteActivity();
      app.preferredEmbeddedSub = { language: track.language || null, title: track.title || null };
      subtitles.selectEmbedded(track.index);
    });
    embeddedList.appendChild(item);
  }

  hostBtn.hidden = !subtitles.host;
  if (subtitles.host) {
    $("sub-host-name").textContent = subtitles.host.name;
    $("sub-host-name").title = subtitles.host.name;
  }
  setOpt(hostBtn, subtitles.active === "host");

  localBtn.hidden = !subtitles.local;
  if (subtitles.local) {
    $("sub-local-name").textContent = subtitles.local.name;
    $("sub-local-name").title = subtitles.local.name;
  }
  setOpt(localBtn, subtitles.active === "local");

  const delayWrap = $("subtitle-delay");
  delayWrap.hidden = !showing;
  $("sub-delay-value").textContent = formatDelay(subtitles.delayMs);
  $("sub-delay-reset").disabled = subtitles.delayMs === 0;

  const errEl = $("subtitle-error");
  errEl.hidden = !subtitles.error;
  errEl.textContent = subtitles.error || "";
}

export function setSubtitleMenuOpen(open) {
  app.subtitleMenuOpen = Boolean(open);
  $("subtitle-popover").hidden = !app.subtitleMenuOpen;
  $("subtitles-btn").setAttribute("aria-expanded", String(app.subtitleMenuOpen));
  if (app.subtitleMenuOpen && app.popoverOpen) {
    app.popoverOpen = false;
    $("room-popover").hidden = true;
    $("presence-btn").setAttribute("aria-expanded", "false");
  }
  renderSubtitles();
}

function call(action) {
  if (!app.guest) return;
  action(app.guest);
  pump();
}

function dispatch(action) {
  if (app.role === "host") {
    hostCtrl.call(action);
  } else {
    call(action);
  }
}

function relayUrl() {
  if (RELAY_URL) return RELAY_URL;
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  return `${scheme}//${location.host}/relay`;
}

function browserName() {
  const ua = navigator.userAgent;
  const name = /Edg\//.test(ua) ? "Edge"
    : /Firefox\//.test(ua) ? "Firefox"
    : /Chrome\//.test(ua) ? "Chrome"
    : /Safari\//.test(ua) ? "Safari"
    : "navegador";
  const mobile = /Mobi|Android|iPhone|iPad/.test(ua) ? ", celular" : "";
  return `Navegador (${name}${mobile})`;
}

function safeDecode(value) {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

function remember() {
  const key = app.guest?.resume_key();
  if (!key) return;
  try {
    sessionStorage.setItem(
      STORE,
      JSON.stringify({ code: app.code, key: hex(key), streaming: Boolean(app.wantStream) }),
    );
  } catch {}
}
function forget() {
  try { sessionStorage.removeItem(STORE); } catch {}
  try { sessionStorage.removeItem(HASH_STORE); } catch {}
}
function remembered() {
  try {
    return JSON.parse(sessionStorage.getItem(STORE) || "null");
  } catch {
    return null;
  }
}

function baseName(name) {
  return String(name || "").split(/[\\/]/).pop() || "";
}

function loadHashCache() {
  try {
    const parsed = JSON.parse(sessionStorage.getItem(HASH_STORE) || "[]");
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function saveHashCache(entries) {
  try {
    sessionStorage.setItem(HASH_STORE, JSON.stringify(entries.slice(0, MAX_HASH_CACHE)));
  } catch {}
}

function lookupCachedHash(file) {
  if (!file) return null;
  const name = baseName(file.name);
  const size = Number(file.size);
  const modified = Number(file.lastModified);
  if (!name || !Number.isFinite(size) || size < 0 || !Number.isFinite(modified)) return null;
  const entries = loadHashCache();
  const idx = entries.findIndex(
    (entry) =>
      entry
      && entry.name === name
      && entry.size === size
      && entry.modified === modified
      && typeof entry.hash === "string"
      && /^[0-9a-f]{64}$/i.test(entry.hash),
  );
  if (idx === -1) return null;
  const [hit] = entries.splice(idx, 1);
  entries.unshift(hit);
  saveHashCache(entries);
  return { hash: hit.hash, bytes: size };
}

function rememberFileHash(file, media) {
  if (!file || !media || typeof media.hash !== "string" || !/^[0-9a-f]{64}$/i.test(media.hash)) return;
  const name = baseName(file.name);
  const size = Number(file.size);
  const modified = Number(file.lastModified);
  if (!name || !Number.isFinite(size) || size !== media.bytes || !Number.isFinite(modified)) return;
  const entries = loadHashCache().filter(
    (entry) => !(entry && entry.name === name && entry.size === size && entry.modified === modified),
  );
  entries.unshift({ name, size, modified, hash: media.hash });
  saveHashCache(entries);
}

function revokeObjectUrl() {
  if (app.objectUrl) {
    URL.revokeObjectURL(app.objectUrl);
    app.objectUrl = null;
  }
}

function cancelHash() {
  app.hashJob++;
  if (app.hashWorker) {
    try { app.hashWorker.terminate(); } catch {}
    app.hashWorker = null;
  }
  $("hashing").hidden = true;
}

function clearOverlays() {
  $("unlock").hidden = true;
  $("unmute").hidden = true;
}

function cancelVideoClick() {
  if (app.clickTimer !== null) {
    clearTimeout(app.clickTimer);
    app.clickTimer = null;
  }
}

function clearMediaSession() {
  app.mediaSessionTitle = null;
  app.lastPositionStateAt = 0;
  updateMediaSessionEpisodeHandlers(false, false);
  if (!("mediaSession" in navigator)) return;
  try {
    navigator.mediaSession.metadata = null;
    navigator.mediaSession.playbackState = "none";
    if (typeof navigator.mediaSession.setPositionState === "function") {
      navigator.mediaSession.setPositionState();
    }
  } catch {}
}

function updateMediaSessionEpisodeHandlers(hasNext, hasPrev) {
  if (!("mediaSession" in navigator) || typeof navigator.mediaSession.setActionHandler !== "function") return;
  if (app.mediaSessionNext !== hasNext) {
    app.mediaSessionNext = hasNext;
    try {
      navigator.mediaSession.setActionHandler("nexttrack", hasNext ? () => {
        const next = app.view?.episodes?.next;
        if (next) {
          noteActivity();
          goEpisode(next);
        }
      } : null);
    } catch {}
  }
  if (app.mediaSessionPrev !== hasPrev) {
    app.mediaSessionPrev = hasPrev;
    try {
      navigator.mediaSession.setActionHandler("previoustrack", hasPrev ? () => {
        const prev = app.view?.episodes?.previous;
        if (prev) {
          noteActivity();
          goEpisode(prev);
        }
      } : null);
    } catch {}
  }
}

function updateMediaSession(view, localPaused, duration) {
  if (!("mediaSession" in navigator)) return;
  const hasNext = Boolean(view?.connected && view?.episodes?.next);
  const hasPrev = Boolean(view?.connected && view?.episodes?.previous);
  updateMediaSessionEpisodeHandlers(hasNext, hasPrev);
  if (!view || !view.loaded) {
    app.mediaSessionTitle = null;
    app.lastPositionStateAt = 0;
    try {
      navigator.mediaSession.metadata = null;
      navigator.mediaSession.playbackState = "none";
      if (typeof navigator.mediaSession.setPositionState === "function") {
        navigator.mediaSession.setPositionState();
      }
    } catch {}
    return;
  }
  const currentEp = view.episodes?.rows?.find((r) => r.current);
  const title = mediaTitle(view.host_file_name || currentEp?.name);
  if (app.mediaSessionTitle !== title && typeof MediaMetadata === "function") {
    app.mediaSessionTitle = title;
    try {
      navigator.mediaSession.metadata = new MediaMetadata({ title, artist: "sync2gether" });
    } catch {}
  }
  try {
    navigator.mediaSession.playbackState = !localPaused && view.playing ? "playing" : "paused";
  } catch {}
  const current = now();
  if (
    duration > 0
    && Number.isFinite(duration)
    && typeof navigator.mediaSession.setPositionState === "function"
    && current - app.lastPositionStateAt >= 1000
  ) {
    app.lastPositionStateAt = current;
    const video = $("video");
    const pos = Math.max(0, Math.min(duration, Number.isFinite(view.position) ? view.position : 0));
    const rate = Number.isFinite(video.playbackRate) && video.playbackRate > 0 ? video.playbackRate : 1;
    try {
      navigator.mediaSession.setPositionState({ duration, playbackRate: rate, position: pos });
    } catch {}
  }
}

function setupMediaSession() {
  if (!("mediaSession" in navigator) || typeof navigator.mediaSession.setActionHandler !== "function") return;
  const bind = (action, handler) => {
    try {
      navigator.mediaSession.setActionHandler(action, handler);
    } catch {}
  };
  bind("play", () => {
    if (!app.view || !app.view.connected || !app.view.matched) return;
    noteActivity();
    if (app.view.playing) {
      if ($("video").paused) player.resume();
      return;
    }
    player.unlock();
    if (!app.view.preparing && !app.view.scheduled && !app.view.waiting_buffer) {
      dispatch((s) => s.play(now()));
    }
  });
  bind("pause", () => {
    if (!app.view || !app.view.connected || !app.view.matched) return;
    noteActivity();
    const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
    if (app.view.playing || cancelling) {
      dispatch((s) => s.pause(now()));
    } else if (!$("video").paused) {
      player.run({ kind: "pause", paused: true });
    }
  });
  bind("seekbackward", (details) => {
    const offset = details && Number.isFinite(details.seekOffset) && details.seekOffset > 0 ? details.seekOffset : 10;
    seekBy(-offset);
  });
  bind("seekforward", (details) => {
    const offset = details && Number.isFinite(details.seekOffset) && details.seekOffset > 0 ? details.seekOffset : 10;
    seekBy(offset);
  });
  bind("seekto", (details) => {
    if (!details || !Number.isFinite(details.seekTime)) return;
    if (!app.view || !app.view.connected || !app.view.matched) return;
    const duration = app.view.host_duration || player.status().duration || 0;
    if (duration <= 0) return;
    noteActivity();
    const target = Math.max(0, Math.min(duration, details.seekTime));
    app.pendingSeek = { target, at: now() };
    dispatch((s) => s.seek(target, now()));
  });
}

function onExternalPause() {
  if (!app.view || !app.view.connected || !app.view.matched) return;
  const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
  if (app.view.playing || cancelling) {
    dispatch((s) => s.pause(now()));
  }
}

function onExternalPlay() {
  if (!app.view || !app.view.connected || !app.view.matched) return;
  const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
  if (!app.view.playing && !cancelling) {
    dispatch((s) => s.play(now()));
  }
}

function setToast(message) {
  app.toast = message;
  app.toastUntil = now() + TOAST_MS;
}

function showPersonNews(news) {
  const text = personNewsText(news);
  if (text) setToast(text);
}

function setNotice(message, durationMs) {
  app.notice = message || null;
  app.noticeUntil = message && durationMs ? now() + durationMs : 0;
}

function expireNotice() {
  if (!app.notice || app.noticeUntil === 0) return;
  if (now() < app.noticeUntil) return;
  app.notice = null;
  app.noticeUntil = 0;
}

function resetMovieState() {
  clearOverlays();
  clearMediaSession();
  setAudioTracks([], null);
  subtitles.clearEmbedded();
  app.dragging = false;
  app.pendingSeek = null;
  $("seek-wrap").classList.remove("is-dragging");
  $("seek-tip").hidden = true;
  $("seek-buffered").style.width = "0%";
  $("seek-fill").style.width = "0%";
  $("seek-thumb").style.left = "0%";
  $("seek-peer").hidden = true;
}

function flushPendingPurges(keepNamespace) {
  for (const ns of [...app.pendingPurgeNamespaces]) {
    if (keepNamespace && ns === keepNamespace) continue;
    app.pendingPurgeNamespaces.delete(ns);
    purgeNamespace(ns).catch(() => {});
  }
}

function teardownStreamForEpisode() {
  const prevNs = app.stream ? app.stream.stopForSwitch() : null;
  if (prevNs) app.pendingPurgeNamespaces.add(prevNs);
  app.stream = null;
  subtitles.clearLocal();
  resetMovieState();
}

function activateEpisodeFile(file, media) {
  if (!app.guest || !file || !media) return;
  app.wantStream = false;
  app.autoResumeStream = false;
  app.autoResumePending = false;
  remember();
  if (app.stream || app.objectUrl) subtitles.clearLocal();
  if (app.stream) {
    const prevNs = app.stream.stopForSwitch();
    if (prevNs) app.pendingPurgeNamespaces.add(prevNs);
    app.stream = null;
  }
  resetMovieState();
  flushPendingPurges(null);
  revokeObjectUrl();
  app.objectUrl = URL.createObjectURL(file);
  setNotice(null);
  const generation = app.guest.set_media(media.hash, media.bytes, file.name);
  player.load(app.objectUrl, generation);
  pump();
}

function goEpisode(id) {
  if (!app.guest || app.role !== "guest") return;
  player.unlock();
  call((g) => g.go_episode(id, now()));
}

function cancelCountdown() {
  if (!app.guest || app.role !== "guest") return;
  call((g) => g.cancel_countdown(now()));
}

function pump() {
  const guest = app.guest;
  if (!guest) return;
  const output = guest.take_output();
  if (output.length && app.socket && app.socket.readyState === WebSocket.OPEN) {
    try {
      app.socket.send(output);
    } catch {
      closeSocket();
      guest.socket_closed(now());
    }
  }
  for (const command of JSON.parse(guest.take_commands())) {
    if (command.kind === "connect") {
      app.connectAt = command.at;
    } else if (command.kind === "close") {
      closeSocket();
    } else if (command.kind === "stream_stopped") {
      if (command.episode) {
        teardownStreamForEpisode();
      } else {
        if (command.ended) {
          app.wantStream = false;
          app.autoResumeStream = false;
          remember();
        }
        app.stream?.command(command);
      }
    } else if (command.kind === "stream_restart") {
      if (app.wantStream && !app.stream) {
        launchGuestStream();
      }
    } else if (command.kind === "episode_load") {
      episodes.activateLocal(command.local);
    } else if (command.kind.startsWith("stream_")) {
      app.stream?.command(command);
    } else if (command.kind === "subtitle_received") {
      if (command.track !== undefined && command.track !== null) {
        subtitles.setEmbeddedVtt(command.track, command.name, command.vtt);
      } else {
        const isNewSubtitle = !subtitles.host
          || subtitles.host.name !== command.name
          || subtitles.host.vtt !== command.vtt;
        subtitles.setHost(command.name, command.vtt);
        if (isNewSubtitle) {
          const peer = app.view?.peer || "o anfitrião";
          setToast(`Legenda compartilhada por ${peer}.`);
        }
      }
    } else if (command.kind === "person_news") {
      showPersonNews(command);
    } else if (command.kind === "subtitle_cleared") {
      subtitles.clearHost();
    } else if (command.kind === "subtitle_failed") {
      subtitles.failEmbedded(command.track);
    } else {
      player.run(command);
    }
  }
  app.stream?.pump();
  render(false);
  episodes.pumpHashing();
}

function connect() {
  closeSocket();
  const socket = new WebSocket(relayUrl());
  socket.binaryType = "arraybuffer";
  app.socket = socket;
  socket.onopen = () => {
    if (app.socket !== socket) return;
    call((g) => g.socket_open(now()));
  };
  socket.onmessage = (event) => {
    if (app.socket !== socket || !(event.data instanceof ArrayBuffer)) return;
    call((g) => g.socket_data(new Uint8Array(event.data), now()));
  };
  const closed = () => {
    if (app.socket !== socket) return;
    app.socket = null;
    call((g) => g.socket_closed(now()));
  };
  socket.onclose = closed;
  socket.onerror = closed;
}

function closeSocket() {
  const socket = app.socket;
  app.socket = null;
  if (socket) {
    socket.onclose = null;
    socket.onerror = null;
    socket.onmessage = null;
    try { socket.close(); } catch {}
  }
}

function tick() {
  player.pollSchedule();
  if (app.role === "host" && hostCtrl.active()) {
    hostCtrl.tick();
    return;
  }
  const guest = app.guest;
  if (!guest) return;
  if (app.connectAt !== null && now() >= app.connectAt) {
    app.connectAt = null;
    closeSocket();
    connect();
  }
  guest.player_status(JSON.stringify(player.status()), now());
  guest.tick(now());
  pump();
}

function resumeConnection() {
  const guest = app.guest;
  if (guest && (!app.socket || app.socket.readyState !== WebSocket.OPEN)) {
    closeSocket();
    guest.socket_closed(now());
    app.connectAt = now();
  }
  if (!document.hidden && app.view?.playing && $("video").paused && player.loaded && !player.incompatible) {
    player.resume();
  }
  app.stream?.onNetworkResume();
  app.lastRender = 0;
  tick();
}

function createRoom(saved) {
  forget();
  closeSocket();
  cancelHash();
  episodes.reset();
  revokeObjectUrl();
  clearOverlays();
  clearMediaSession();
  cancelVideoClick();
  app.preferredAudio = null;
  app.preferredEmbeddedSub = null;
  flushPendingPurges(null);
  app.guest = null;
  app.connectAt = null;
  app.role = "host";
  app.code = null;
  app.wantStream = false;
  app.autoResumeStream = false;
  app.autoResumePending = false;
  app.everConnected = true;
  app.forcePrepare = false;
  app.changingFile = false;
  app.popoverOpen = false;
  setNotice(null);
  app.toast = null;
  app.prevPeer = null;
  app.prevConnected = false;
  app.prevPaused = null;
  app.prevPausedBy = null;
  app.prevSync = false;
  app.hostEnded = false;
  hostCtrl.start(browserName(), saved || null);
}

function join(code) {
  clearSavedHost();
  cancelHash();
  episodes.reset();
  revokeObjectUrl();
  clearOverlays();
  clearMediaSession();
  cancelVideoClick();
  app.preferredAudio = null;
  app.preferredEmbeddedSub = null;
  flushPendingPurges(null);
  app.stream?.stop();
  app.stream = null;
  hostCtrl.closeAll();
  hostCtrl.host = null;
  closeHostMedia();
  setAudioTracks([], null);
  subtitles.clearAll();
  app.role = "guest";
  let guest;
  try {
    guest = new WebGuest(code, browserName());
  } catch (error) {
    showEntry(String(error && error.message || error));
    return;
  }
  app.guest = guest;
  app.code = code;
  app.connectAt = null;
  app.everConnected = false;
  setNotice(null);
  app.toast = null;
  app.wantStream = false;
  app.autoResumeStream = false;
  app.autoResumePending = false;
  app.forcePrepare = false;
  app.changingFile = false;
  app.popoverOpen = false;
  app.prevPeer = null;
  app.prevConnected = false;
  app.prevPaused = null;
  app.prevPausedBy = null;
  app.prevSync = false;
  const saved = remembered();
  if (saved && saved.code === code) {
    if (saved.key) guest.resume_with(unhex(saved.key));
    if (saved.streaming) {
      app.wantStream = true;
      app.autoResumeStream = true;
    }
  }
  guest.start(now());
  pump();
}

function closeHostMedia() {
  hostStream.setFile({});
  app.hostLocalMse?.close();
  app.hostLocalMse = null;
  app.hostRemux?.close();
  app.hostRemux = null;
  app.hostRemuxNotice = null;
}

function formatMkvError(error) {
  if (error && typeof error === "object") {
    if (error.kind === "unsupported_audio") {
      const list = Array.isArray(error.codecs) && error.codecs.length ? error.codecs.join(", ") : "incompatível";
      return `Este MKV usa áudio ${list} que o navegador não decodifica. Use o app de desktop como anfitrião ou escolha um arquivo compatível (MP4 com H.264/AAC ou MKV com AAC/Opus/MP3).`;
    }
    if (error.kind === "unsupported_video") {
      return `Este MKV usa um codec de vídeo incompatível com o navegador (${error.codec || "desconhecido"}). Use o app de desktop como anfitrião ou escolha um MP4 (H.264 e AAC).`;
    }
  }
  return "Não foi possível preparar este MKV no navegador. Use o app de desktop como anfitrião ou escolha um MP4 (H.264 e AAC).";
}

function leave() {
  exitFullscreenIfActive();
  clearOverlays();
  clearMediaSession();
  cancelVideoClick();
  cancelHash();
  episodes.reset();
  app.preferredAudio = null;
  app.preferredEmbeddedSub = null;
  flushPendingPurges(null);
  app.wantStream = false;
  app.autoResumeStream = false;
  app.autoResumePending = false;
  if (app.role === "host") {
    closeHostMedia();
    hostCtrl.leave();
    app.role = "guest";
    setAudioTracks([], null);
    subtitles.clearAll();
    player.unload(0);
    revokeObjectUrl();
    goHome();
    return;
  }
  app.stream?.stop(true);
  app.stream = null;
  call((g) => g.leave(now()));
  forget();
  setAudioTracks([], null);
  subtitles.clearAll();
  player.unload(0);
  revokeObjectUrl();
  goHome();
}

function goHome() {
  cancelHash();
  episodes.reset();
  closeSocket();
  clearOverlays();
  clearMediaSession();
  cancelVideoClick();
  revokeObjectUrl();
  app.preferredAudio = null;
  app.preferredEmbeddedSub = null;
  flushPendingPurges(null);
  app.guest = null;
  app.connectAt = null;
  app.role = "guest";
  app.view = null;
  app.everConnected = false;
  app.wantStream = false;
  app.autoResumeStream = false;
  app.autoResumePending = false;
  app.forcePrepare = false;
  app.changingFile = false;
  app.dragging = false;
  app.pendingSeek = null;
  setNotice(null);
  app.toast = null;
  $("entry-code").value = "";
  showEntry("");
}

function chooseFile(file) {
  if (!file || (!app.guest && !hostCtrl.active())) return;
  cancelHash();
  clearOverlays();
  app.wantStream = false;
  app.autoResumeStream = false;
  app.autoResumePending = false;
  if (app.role === "guest") remember();
  app.stream?.stop();
  app.stream = null;
  if (app.role === "host") closeHostMedia();
  setAudioTracks([], null);
  subtitles.clearEmbedded();
  if (app.role === "guest") {
    if (!app.view?.episodes?.rows.length) episodes.reset();
    const cached = lookupCachedHash(file);
    if (cached) {
      revokeObjectUrl();
      app.objectUrl = URL.createObjectURL(file);
      setNotice(null);
      $("hashing").hidden = true;
      episodes.addSingleFile(file, cached);
      const generation = app.guest.set_media(cached.hash, cached.bytes, file.name);
      player.load(app.objectUrl, generation);
      pump();
      return;
    }
  }
  const id = ++app.hashJob;
  if (app.role === "host") {
    hostCtrl.call((h) => h.set_loading(file.name, 0, file.size, now()));
  } else {
    app.guest.set_loading(file.name, 0, file.size);
  }
  $("hashing").hidden = false;
  $("hashing-text").textContent = "Conferindo seu arquivo…";
  $("hashing-bar").style.width = "0%";
  const worker = new Worker(new URL("./hash-worker.js", import.meta.url), { type: "module" });
  app.hashWorker = worker;
  worker.onmessage = async (event) => {
    const data = event.data;
    if (data.id !== id || id !== app.hashJob) {
      worker.terminate();
      if (app.hashWorker === worker) app.hashWorker = null;
      return;
    }
    if (data.progress !== undefined) {
      $("hashing-bar").style.width = `${(100 * data.progress / Math.max(1, data.total)).toFixed(1)}%`;
      if (app.role === "host") {
        hostCtrl.call((h) => h.set_loading(file.name, data.progress, data.total, now()));
      } else {
        call((g) => g.set_loading(file.name, data.progress, data.total));
      }
      return;
    }
    worker.terminate();
    if (app.hashWorker === worker) app.hashWorker = null;
    if (data.error) {
      $("hashing").hidden = true;
      setNotice("Não foi possível ler o arquivo.", NOTICE_MS);
      if (app.role === "host") {
        hostCtrl.call((h) => h.set_media(undefined, 0, undefined, now()));
      } else {
        call((g) => g.set_media(undefined, 0, undefined));
      }
      return;
    }
    rememberFileHash(file, data.media);
    revokeObjectUrl();
    app.objectUrl = URL.createObjectURL(file);
    setNotice(null);
    if (app.role === "host") {
      const isMkv = /\.(mkv|mka|mks)$/i.test(file.name);
      if (isMkv) {
        $("hashing-text").textContent = "Analisando faixas do arquivo…";
        const remux = new RemuxBridge();
        const probe = await remux.open(file);
        if (id !== app.hashJob) {
          remux.close();
          return;
        }
        $("hashing").hidden = true;
        if (!probe.ok) {
          remux.close();
          app.hostRemuxNotice = { kind: "unsupported", text: formatMkvError(probe.error) };
          hostCtrl.call((h) => {
            h.set_media(data.media.hash, data.media.bytes, file.name, now());
            h.set_stream_capability(false, false, now());
          });
          player.unload(hostCtrl.host ? hostCtrl.host.generation() : 0);
          hostCtrl.pump();
          return;
        }
        if (!isMseSupported(probe.mse.mime)) {
          remux.close();
          app.hostRemuxNotice = {
            kind: "unsupported",
            text: "Este navegador não decodifica o vídeo deste MKV. Use o app de desktop como anfitrião ou escolha um MP4 (H.264 e AAC).",
          };
          hostCtrl.call((h) => {
            h.set_media(data.media.hash, data.media.bytes, file.name, now());
            h.set_stream_capability(false, false, now());
          });
          player.unload(hostCtrl.host ? hostCtrl.host.generation() : 0);
          hostCtrl.pump();
          return;
        }
        app.hostRemux = remux;
        const skipped = probe.skippedAudio || [];
        app.hostRemuxNotice = {
          kind: "ready",
          text: skipped.length
            ? `MKV compatível (faixas ${skipped.join(", ")} ignoradas no navegador). Para todas as faixas de áudio, use o app de desktop.`
            : "MKV compatível: o navegador adapta este arquivo para reprodução e streaming sem recodificar o vídeo.",
        };
        hostStream.setFile({
          file,
          media: data.media,
          chunkSize: data.chunkSize,
          digest: data.digest,
          hashTable: data.hashTable,
          remux,
        });
        let generation = 0;
        hostCtrl.call((h) => {
          generation = h.set_media(data.media.hash, data.media.bytes, file.name, now());
          h.set_stream_capability(true, true, now());
        });
        app.hostLocalMse = new HostLocalMse({
          remux,
          media: data.media,
          fileName: file.name,
          video: $("video"),
          player,
          generation,
          onTracksChange: (tracks, active) => setAudioTracks(tracks, active),
          onError: (msg) => player.fail(msg),
          ask: () => hostCtrl.pump(),
        });
        hostCtrl.pump();
        return;
      }
      $("hashing").hidden = true;
      hostStream.setFile({
        file,
        media: data.media,
        chunkSize: data.chunkSize,
        digest: data.digest,
        hashTable: data.hashTable,
        remux: null,
      });
      let generation = 0;
      hostCtrl.call((h) => {
        generation = h.set_media(data.media.hash, data.media.bytes, file.name, now());
        h.set_stream_capability(true, false, now());
      });
      player.load(app.objectUrl, generation);
      hostCtrl.pump();
    } else {
      $("hashing").hidden = true;
      episodes.addSingleFile(file, data.media);
      const generation = app.guest.set_media(data.media.hash, data.media.bytes, file.name);
      player.load(app.objectUrl, generation);
      pump();
    }
  };
  worker.onerror = () => {
    worker.terminate();
    if (app.hashWorker === worker) app.hashWorker = null;
    if (id !== app.hashJob) return;
    $("hashing").hidden = true;
    setNotice("Não foi possível conferir este arquivo.", NOTICE_MS);
    if (app.role === "host") {
      hostCtrl.call((h) => h.set_media(undefined, 0, undefined, now()));
    } else {
      call((g) => g.set_media(undefined, 0, undefined));
    }
  };
  worker.postMessage({ id, file, includeTable: app.role === "host" });
}

export function startStreaming(createStream) {
  if (!app.guest) return;
  cancelHash();
  episodes.cancelHash();
  revokeObjectUrl();
  resetMovieState();
  app.wantStream = true;
  app.autoResumeStream = false;
  remember();
  app.stream?.stop();
  app.stream = createStream({
    guest: app.guest,
    player,
    pump,
    now,
    onTracksChange: (tracks, active) => setAudioTracks(tracks, active),
    preferredAudioTrack: (tracks) => matchTrackPreference(tracks, app.preferredAudio),
    onStreamConfirmed: (namespace) => flushPendingPurges(namespace),
    onSubtitleTracks: (tracks) => {
      subtitles.setEmbeddedTracks(tracks);
      if (app.preferredEmbeddedSub && tracks.length > 0 && subtitles.active === "off") {
        const match = matchTrackPreference(tracks, app.preferredEmbeddedSub);
        if (match !== null) {
          subtitles.selectEmbedded(match);
        }
      }
    },
  });
}

async function launchGuestStream() {
  if (!app.guest || app.autoResumePending) return;
  app.autoResumePending = true;
  const guest = app.guest;
  let module = null;
  try {
    module = await import("./stream.js");
  } catch {
    app.autoResumePending = false;
    app.wantStream = false;
    remember();
    setNotice("Não foi possível abrir o streaming nesta página. Recarregue e tente de novo.", NOTICE_MS);
    render(true);
    return;
  }
  app.autoResumePending = false;
  if (app.guest !== guest || app.role !== "guest") return;
  startStreaming(module.createStream);
}

function guestStreamLive() {
  return Boolean(app.stream) && app.stream.phase !== "failed";
}

function stopStreaming() {
  if (app.role === "host") {
    hostCtrl.call((h) => h.end_stream(now()));
    hostStream.stopAll();
    render(true);
    return;
  }
  app.wantStream = false;
  app.autoResumeStream = false;
  remember();
  if (!app.stream) return;
  app.stream.stop();
  app.stream = null;
  setAudioTracks([], null);
  subtitles.clearEmbedded();
  pump();
  render(true);
}

function canStart(view) {
  if (!view.connected || !view.matched || !view.ready) return false;
  if (view.role === "host") return true;
  return view.host_ready
    && view.clock_ready
    && !view.blocked
    && !view.host_blocked
    && !view.buffering
    && !view.host_buffering;
}

function canReturnToFilm(view) {
  return app.forcePrepare && view.watching && !(guestStreamLive() && !app.stream.started);
}

function returnToFilm() {
  app.forcePrepare = false;
  app.changingFile = false;
  render(true);
}

function trackForcedPrepare(view) {
  if (!app.forcePrepare) return;
  if (!view.watching) {
    app.forcePrepare = false;
    app.changingFile = false;
  } else if (!view.playing && !view.starting) {
    app.prepareSettled = true;
  } else if (app.prepareSettled) {
    app.forcePrepare = false;
    app.changingFile = false;
  }
}

function renderStart(view) {
  const returning = canReturnToFilm(view);
  const moving = view.preparing || view.scheduled;
  const visible = returning || (view.connected && (view.matched || moving));
  $("host-start-wrap").hidden = !visible;
  if (!visible) return;
  const button = $("start-watching");
  if (returning) {
    button.disabled = false;
    button.textContent = "Voltar ao filme";
  } else if (moving && view.starting) {
    button.disabled = false;
    button.textContent = "Cancelar início";
  } else if (moving) {
    button.disabled = true;
    button.textContent = "Preparando…";
  } else if (canStart(view)) {
    button.disabled = false;
    button.textContent = "Começar a assistir";
  } else {
    button.disabled = true;
    button.textContent = view.clock_ready ? "Preparando…" : "Acertando os relógios…";
  }
}

function closeConfirmLeave() {
  const dialog = $("confirm-leave");
  if (dialog.open) dialog.close();
}

function askToLeave() {
  const view = app.view;
  if (!view || !view.connected) {
    leave();
    return;
  }
  const isHost = app.role === "host";
  const peer = view.peer || "a outra pessoa";
  $("confirm-leave-title").textContent = isHost ? "Encerrar a sala?" : "Sair da sala?";
  $("confirm-leave-detail").textContent = isHost
    ? `A sala fecha e a conexão com ${peer} termina.`
    : `Você deixa a sala de ${peer} e volta ao início.`;
  $("confirm-leave-btn").textContent = isHost ? "Encerrar" : "Sair";
  $("confirm-leave").showModal();
}

function setPlayerMode(active) {
  document.body.classList.toggle("in-player", active);
  if (!active) {
    exitFullscreenIfActive();
    cancelVideoClick();
    clearOverlays();
    document.body.classList.remove("controls-hidden");
    app.popoverOpen = false;
    $("room-popover").hidden = true;
    $("presence-btn").setAttribute("aria-expanded", "false");
    setSubtitleMenuOpen(false);
  }
}

export function show(id) {
  for (const section of ["entry", "connecting", "ended", "room"]) {
    $(section).hidden = section !== id;
  }
  const inRoom = id === "room";
  $("brand").hidden = inRoom;
  $("leave").hidden = !inRoom;
  if (!inRoom) {
    closeConfirmLeave();
    $("room-code").hidden = true;
    $("stage-title").hidden = true;
    $("presence-btn").hidden = true;
    setPlayerMode(false);
  }
}

export function showEntry(error) {
  show("entry");
  $("entry-error").hidden = !error;
  $("entry-error").textContent = error || "";
}

export function showEnded(title, text) {
  show("ended");
  $("ended-title").textContent = title;
  $("ended-text").textContent = text;
}

function noteActivity() {
  app.lastActivity = now();
  if (!app.controlsVisible) {
    app.controlsVisible = true;
    document.body.classList.remove("controls-hidden");
  }
}

function updateControlsVisibility(view) {
  if (!document.body.classList.contains("in-player")) return;
  const keep = app.popoverOpen
    || app.subtitleMenuOpen
    || app.dragging
    || !view.playing
    || !view.connected
    || view.buffering
    || view.host_buffering
    || view.guest_buffering
    || view.waiting_buffer
    || view.preparing
    || view.scheduled
    || Boolean(view.episodes?.switching)
    || Boolean(view.error);
  const visible = keep || (now() - app.lastActivity < CONTROLS_HIDE_MS);
  app.controlsVisible = visible;
  document.body.classList.toggle("controls-hidden", !visible);
}

function localVideoPaused(view) {
  if (app.guest || hostCtrl.active()) return $("video").paused;
  return !view.playing;
}

function trackRoomEvents(view) {
  const isHost = view.role === "host";
  const peer = view.peer || (isHost ? "O convidado" : "O anfitrião");
  if (!isHost && view.connected && !app.prevConnected) {
    if (app.prevPeer !== null) {
      setToast(`Reconectado à sala de ${peer}.`);
    } else if (view.peer) {
      setToast(`Você entrou na sala de ${view.peer}.`);
    }
  } else if (!isHost && !view.connected && app.prevConnected && !view.peer_left) {
    setToast(`Conexão com ${peer} perdida. Reconectando…`);
  }
  const inSync = isInSync(view, localVideoPaused(view));
  if (inSync && !app.prevSync) {
    setToast("Em sincronia.");
  }
  if (view.peer) app.prevPeer = view.peer;
  app.prevConnected = view.connected;
  app.prevPaused = view.paused;
  app.prevPausedBy = view.paused_by;
  app.prevSync = inSync;
}

function renderHostView(view, force) {
  const time = now();
  if (!force && !view.ended && time - app.lastRender < 120) return;
  app.lastRender = time;
  app.view = view;
  if (view.ended) {
    if (!app.hostEnded) {
      app.hostEnded = true;
      clearSavedHost();
      hostCtrl.closeAll();
      closeHostMedia();
      hostCtrl.host = null;
    }
    if (!$("ended").hidden) return;
    exitFullscreenIfActive();
    clearOverlays();
    clearMediaSession();
    cancelHash();
    revokeObjectUrl();
    setAudioTracks([], null);
    showEnded("Sala encerrada", view.error || view.notice || "");
    subtitles.clearAll();
    player.unload(0);
    return;
  }
  trackRoomEvents(view);
  renderRoom(view);
}

function render(force) {
  if (app.role === "host") {
    if (app.view) renderHostView(app.view, force);
    return;
  }
  const guest = app.guest;
  if (!guest) return;
  const time = now();
  if (!force && time - app.lastRender < 120) return;
  app.lastRender = time;
  const view = JSON.parse(guest.view());
  app.view = view;
  if (view.connected && !app.everConnected) {
    app.everConnected = true;
  }
  if (view.connected) remember();
  if (view.ended) {
    forget();
    closeSocket();
    cancelHash();
    episodes.reset();
    clearOverlays();
    clearMediaSession();
    exitFullscreenIfActive();
    app.preferredAudio = null;
    app.preferredEmbeddedSub = null;
    flushPendingPurges(null);
    app.wantStream = false;
    app.autoResumeStream = false;
    app.autoResumePending = false;
    app.stream?.stop();
    app.stream = null;
    setAudioTracks([], null);
    revokeObjectUrl();
    if (!$("ended").hidden) return;
    if (view.error) {
      showEnded("Não foi possível entrar", view.error);
    } else {
      showEnded("Sala encerrada", view.notice || "");
    }
    subtitles.clearAll();
    player.unload(0);
    return;
  }
  if (!app.everConnected) {
    show("connecting");
    $("connecting-text").textContent = "Conectando à sala…";
    return;
  }
  if (app.autoResumeStream && !app.stream && !app.autoResumePending && view.connected) {
    if (view.host_web_stream && view.host_media && !view.guest_media) {
      app.autoResumeStream = false;
      launchGuestStream();
    } else if (view.host_media && !view.host_web_stream) {
      app.autoResumeStream = false;
      app.wantStream = false;
      remember();
    }
  }
  trackRoomEvents(view);
  renderRoom(view);
}

function renderRoom(view) {
  expireNotice();
  show("room");
  if (app.toast && now() > app.toastUntil) {
    app.toast = null;
  }

  const isHost = view.role === "host";
  const leaveLabel = $("leave").querySelector(".back-label");
  if (leaveLabel) leaveLabel.textContent = isHost ? "Encerrar sala" : "Sair da sala";

  trackForcedPrepare(view);
  const switching = Boolean(!isHost && view.episodes?.switching);
  const inPlayer = view.watching
    && (Boolean(isHost ? view.host_media : view.guest_media) || switching)
    && !app.forcePrepare;
  setPlayerMode(inPlayer);

  $("pick").multiple = !isHost;
  $("pick-folder-label").hidden = isHost || !app.folderSupported;

  $("prepare").hidden = inPlayer;
  $("stage").hidden = !inPlayer;
  $("room-code").hidden = inPlayer || !view.code;
  $("room-code").textContent = view.code || "";
  $("stage-title").hidden = !inPlayer;
  const currentEp = !isHost && view.episodes ? view.episodes.rows.find((r) => r.current) : null;
  $("stage-title").textContent = mediaTitle(view.host_file_name || currentEp?.name);
  $("presence-btn").hidden = !inPlayer;
  const hostStreamInfo = isHost ? buildHostStreamInfo(view, hostStream) : null;
  $("popover-copy-row").hidden = !isHost || !view.code;
  $("popover-tab-note").hidden = !isHost;
  $("popover-tab-note").textContent = hostStreamInfo && hostStreamInfo.active
    ? "Mantenha esta aba aberta e visível enquanto o streaming estiver ativo."
    : "Mantenha esta aba aberta enquanto a sala estiver ativa.";
  const popStream = $("popover-stream");
  if (isHost && hostStreamInfo) {
    popStream.hidden = false;
    $("popover-stream-bar").style.width = `${hostStreamInfo.percent}%`;
    $("popover-stream-metrics").textContent = hostStreamInfo.metricsText || hostStreamInfo.title;
  } else {
    popStream.hidden = true;
  }
  const streamLive = isHost ? Boolean(hostStreamInfo?.active) : guestStreamLive();
  $("stop-stream").hidden = !streamLive;
  renderStart(view);
  episodes.render(view, { isHost, streamLive });

  if (isHost) {
    renderHostPrepare(view, app.notice, hostStreamInfo, app.hostRemuxNotice);
  } else {
    $("host-invite").hidden = true;
    $("host-stream-strip").hidden = true;
    $("self-format-warning").hidden = true;
    $("stream-invite").hidden = true;
    const invited = view.stream_invite && !streamLive && !view.matched;
    $("pick-label").classList.toggle("primary", !invited && !view.matched);
    $("pick-label").classList.toggle("secondary", invited || view.matched);
    const hostFile = view.host_file_name;
    $("host-card-name").textContent = view.peer || "Anfitrião";
    $("host-file").textContent = hostFile || (view.host_loading ? "O anfitrião está abrindo o filme…" : "Esperando o anfitrião escolher o filme…");
    const risky = hostFile && RISKY_FORMATS.test(hostFile);
    const formatWarning = $("format-warning");
    formatWarning.hidden = !risky;
    formatWarning.className = risky && view.host_web_remux ? "muted small-text" : "warning small-text";
    formatWarning.textContent = risky
      ? (view.host_web_remux
        ? "Este formato pode não tocar pela sua cópia local, mas funciona por streaming (o anfitrião adapta vídeo e áudio para o navegador)."
        : "Este formato costuma não tocar no navegador (MKV e áudio AC-3/DTS, por exemplo). Se não funcionar, use o app.")
      : "";
    const streamButton = $("stream");
    streamButton.hidden = !streamLive && !(view.host_web_stream && view.host_media);
    streamButton.textContent = streamLive ? "Parar streaming" : "Assistir por streaming";
    streamButton.classList.toggle("primary", invited);
    streamButton.classList.toggle("secondary", !invited);

    const guestFile = view.guest_file_name || (streamLive ? hostFile : null);
    $("guest-file").textContent = guestFile || "Nenhum arquivo ainda";
    $("pick-text").textContent = guestFile ? "Trocar arquivo" : "Usar minha cópia";

    const guestBadge = $("guest-copy-badge");
    const hostBadge = $("host-copy-badge");
    guestBadge.className = "copy-badge muted";
    hostBadge.className = "copy-badge muted";
    if (streamLive) {
      guestBadge.textContent = view.matched ? "Via streaming P2P" : "Conectando P2P…";
      if (view.matched) guestBadge.classList.add("is-ok");
    } else if (view.guest_media && view.matched) {
      guestBadge.textContent = "Conferido";
      guestBadge.classList.add("is-ok");
    } else if (view.mismatch) {
      guestBadge.textContent = "Conteúdo diferente";
      guestBadge.classList.add("is-warning");
    } else if (!$("hashing").hidden) {
      guestBadge.textContent = "Conferindo…";
    } else {
      guestBadge.textContent = "Falta escolher";
    }

    if (view.host_media) {
      hostBadge.textContent = view.host_ready ? "Conferido" : "Preparando…";
      if (view.host_ready) hostBadge.classList.add("is-ok");
    } else if (view.host_loading) {
      hostBadge.textContent = "Conferindo…";
    } else {
      hostBadge.textContent = "Aguardando";
    }

    const prepareEmblem = $("prepare-emblem");
    if (view.matched) {
      $("prepare-heading").textContent = streamLive
        ? "Streaming pronto para começar"
        : "Vocês têm o mesmo filme";
      setEmblem(prepareEmblem, "together", 18);
    } else if (view.mismatch) {
      $("prepare-heading").textContent = "As cópias são diferentes";
      setEmblem(prepareEmblem, "apart", 18);
    } else if (!view.host_media) {
      $("prepare-heading").textContent = "Esperando o filme do anfitrião";
      setEmblem(prepareEmblem, "waiting", 18);
    } else if (streamLive) {
      $("prepare-heading").textContent = "Preparando o streaming";
      setEmblem(prepareEmblem, "waiting", 18);
    } else {
      $("prepare-heading").textContent = "Escolha o filme";
      setEmblem(prepareEmblem, "waiting", 18);
    }

    const copyStatus = $("copy-status");
    let copyText = "";
    if (invited) {
      copyText = `${view.peer || "O anfitrião"} convidou você para assistir por streaming.`;
    } else if (app.stream) {
      copyText = app.stream.describe();
    } else if (view.guest_media && view.matched) {
      copyText = "Sua cópia confere com a do anfitrião.";
    } else if (view.mismatch) {
      copyText = "Sua cópia é diferente da do anfitrião. Escolha o mesmo arquivo.";
    }
    copyStatus.hidden = !copyText;
    copyStatus.textContent = copyText;

    const prepNotice = app.notice || view.error || view.notice;
    $("prepare-notice").hidden = !prepNotice;
    $("prepare-notice").textContent = prepNotice || "";
  }

  const localPaused = localVideoPaused(view);
  let status = "";
  if (isHost) {
    status = hostStatusText(view, localPaused);
  } else if (!view.connected) {
    status = "Reconectando…";
  } else if (!view.host_media) {
    status = "Esperando o anfitrião.";
  } else if (!view.matched) {
    status = "Escolha sua cópia do filme ou assista por streaming.";
  } else if (view.buffering || view.host_buffering || view.waiting_buffer) {
    status = "Carregando…";
  } else if (view.preparing) {
    status = "Preparando…";
  } else if (view.scheduled) {
    status = "Começando…";
  } else if (view.playing) {
    if (localPaused) {
      status = "Vídeo pausado localmente.";
    } else if (view.drift_ms !== null && view.drift_ms !== undefined && Number.isFinite(view.drift_ms)) {
      const diff = Math.abs(view.drift_ms);
      status = diff <= SYNC_DRIFT_MS
        ? `Sincronizado (diferença de ${diff.toFixed(0)} ms).`
        : `Ajustando sincronia (diferença de ${diff.toFixed(0)} ms).`;
    } else {
      status = "Reproduzindo.";
    }
  } else if (!view.clock_ready) {
    status = "Acertando os relógios…";
  } else if (!view.host_ready) {
    status = "Esperando o anfitrião ficar pronto.";
  } else if (!view.ready) {
    status = "Carregando…";
  } else {
    status = "Pronto. Qualquer um pode apertar reproduzir.";
  }
  $("status").textContent = status;
  $("popover-code").textContent = view.code ? `Código: ${view.code}` : "";
  const metrics = [];
  if (view.clock_ready && Number.isFinite(view.rtt_ms)) {
    metrics.push(`Ida e volta: ${Math.round(view.rtt_ms)} ms`);
  }
  if (view.drift_ms !== null && Number.isFinite(view.drift_ms)) {
    metrics.push(`Diferença: ${Math.abs(view.drift_ms).toFixed(0)} ms`);
  }
  $("popover-metrics").textContent = metrics.join(" · ");

  const presence = peerPresence(view, app.stream, localPaused);
  if (app.stream && app.stream.phase === "reconnecting") {
    presence.detail = "reconectando P2P…";
    presence.state = "waiting";
    presence.warning = true;
  }
  $("peer").textContent = presence.name;
  $("peer-detail").textContent = presence.detail;
  $("peer-detail").classList.toggle("is-warning", presence.warning);
  setEmblem($("presence-emblem"), presence.state, 14);

  const loading = centerLoadingState(view, app.stream);
  const loadingEl = $("center-loading");
  loadingEl.hidden = !loading;
  if (loading) {
    $("center-loading-title").textContent = loading.title;
    $("center-loading-icon").hidden = !loading.spinner;
    $("center-loading-detail").hidden = !loading.detail;
    $("center-loading-detail").textContent = loading.detail || "";
  }

  const center = centerNoticeState(view, Boolean(loading));
  const centerEl = $("center-notice");
  centerEl.hidden = !center;
  $("stage-dim").dataset.dim = center ? center.dim : "";
  if (center) {
    setEmblem($("center-emblem"), center.state, center.diameter);
    $("center-notice-title").textContent = center.title;
    $("center-notice-detail").textContent = center.detail;
  }

  const banner = videoBannerState(view, app.notice, app.toast);
  const bannerEl = $("video-notice");
  bannerEl.hidden = !banner;
  const iconEl = $("video-notice-icon");
  if (banner) {
    bannerEl.dataset.tone = banner.kind === "alert" ? "warning" : "info";
    $("notice").textContent = banner.text;
    if (iconEl.dataset.kind !== banner.kind) {
      iconEl.dataset.kind = banner.kind;
      if (banner.kind === "spinner") {
        iconEl.innerHTML = `<span class="spinner small-spin"></span>`;
      } else if (banner.kind === "alert") {
        iconEl.innerHTML = ICON_ALERT;
      } else {
        iconEl.innerHTML = ICON_INFO;
      }
    }
  } else {
    $("notice").textContent = "";
    if (iconEl.dataset.kind) {
      delete iconEl.dataset.kind;
      iconEl.innerHTML = "";
    }
  }

  const streamHud = $("stream-hud");
  if (isHost && hostStreamInfo && hostStreamInfo.active) {
    streamHud.hidden = false;
    streamHud.textContent = hostStreamInfo.hudText;
    streamHud.classList.toggle("is-warning", hostStreamInfo.phase !== "streaming" || hostStreamInfo.hiddenWarning);
  } else if (app.stream && app.stream.phase !== "failed") {
    streamHud.hidden = false;
    streamHud.textContent = app.stream.describe();
    streamHud.classList.toggle("is-warning", app.stream.phase !== "streaming");
  } else {
    streamHud.hidden = true;
  }

  const cancelling = view.preparing || view.scheduled || view.waiting_buffer;
  const localPlaying = !localPaused;
  const toggle = $("toggle");
  const toggleIcon = $("toggle-icon");
  const canControl = view.connected && view.matched;
  if (!canControl && app.dragging) {
    app.dragging = false;
    $("seek-wrap").classList.remove("is-dragging");
  }
  toggle.disabled = !(view.playing || localPlaying || cancelling || canStart(view));
  $("back").disabled = !canControl;
  $("forward").disabled = !canControl;
  $("seekbar").disabled = !canControl;

  let toggleKind = "play";
  if (cancelling) {
    toggleKind = "cancel";
    toggle.setAttribute("aria-label", "Cancelar operação");
    toggle.title = "Cancelar operação";
  } else if (view.playing && !localPlaying) {
    toggleKind = "play";
    toggle.setAttribute("aria-label", "Retomar reprodução");
    toggle.title = "Retomar reprodução · Espaço";
  } else if (view.playing || localPlaying) {
    toggleKind = "pause";
    toggle.setAttribute("aria-label", "Pausar");
    toggle.title = "Pausar · Espaço";
  } else {
    toggleKind = "play";
    toggle.setAttribute("aria-label", "Reproduzir");
    toggle.title = "Reproduzir · Espaço";
  }
  if (toggleIcon.dataset.icon !== toggleKind) {
    toggleIcon.dataset.icon = toggleKind;
    toggleIcon.innerHTML = toggleKind === "cancel"
      ? ICON_CANCEL
      : toggleKind === "pause"
      ? ICON_PAUSE
      : ICON_PLAY;
  }

  const duration = view.host_duration || player.status().duration;
  const currentPos = app.dragging && duration > 0
    ? duration * Number($("seekbar").value) / SEEK_STEPS
    : view.position;
  const fraction = duration > 0 ? Math.max(0, Math.min(1, currentPos / duration)) : 0;
  if (!app.dragging) {
    $("seekbar").value = String(Math.round(SEEK_STEPS * fraction));
  }
  const pct = `${(fraction * 100).toFixed(3)}%`;
  $("seek-fill").style.width = pct;
  $("seek-thumb").style.left = pct;

  const bufFrac = duration > 0 ? Math.max(0, Math.min(1, (view.buffered_until || 0) / duration)) : 0;
  $("seek-buffered").style.width = `${(bufFrac * 100).toFixed(3)}%`;

  const peerPos = isHost ? view.guest_position : view.host_position;
  const peerDot = $("seek-peer");
  if (view.connected && peerPos !== null && peerPos !== undefined && duration > 0) {
    const peerFrac = Math.max(0, Math.min(1, peerPos / duration));
    peerDot.hidden = false;
    peerDot.style.left = `${(peerFrac * 100).toFixed(3)}%`;
  } else {
    peerDot.hidden = true;
  }

  $("time").textContent = formatTime(currentPos);
  $("duration").textContent = formatTime(duration);
  syncVolumeIcon();
  updateMediaSession(view, localPaused, duration);
  updateControlsVisibility(view);
}

function syncVolumeIcon() {
  const video = $("video");
  const muted = video.muted || video.volume === 0;
  if (!muted) $("unmute").hidden = true;
  const muteIcon = $("mute-icon");
  const iconKind = muted ? "muted" : "on";
  if (muteIcon.dataset.icon !== iconKind) {
    muteIcon.dataset.icon = iconKind;
    muteIcon.innerHTML = muted ? ICON_VOL_MUTED : ICON_VOL_ON;
  }
  $("mute").setAttribute("aria-label", muted ? "Ativar som" : "Silenciar");
  $("volume").value = muted ? "0" : String(video.volume);
}

function toggleMute() {
  const video = $("video");
  if (video.muted || video.volume === 0) {
    video.muted = false;
    video.volume = app.unmutedVolume > 0 ? app.unmutedVolume : 1;
    $("unmute").hidden = true;
  } else {
    app.unmutedVolume = video.volume;
    video.muted = true;
  }
  syncVolumeIcon();
}

function togglePlay() {
  if (!app.view || !app.view.connected || !app.view.matched) return;
  noteActivity();
  const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
  const localPaused = localVideoPaused(app.view);
  if (cancelling) {
    dispatch((s) => s.pause(now()));
    return;
  }
  if (app.view.playing) {
    if (localPaused) {
      $("unlock").hidden = true;
      player.resume();
    } else {
      dispatch((s) => s.pause(now()));
    }
    return;
  }
  if (!localPaused) {
    player.run({ kind: "pause", paused: true });
    dispatch((s) => s.pause(now()));
    return;
  }
  player.unlock();
  dispatch((s) => s.play(now()));
}

function seekBy(delta) {
  if (!app.view || !app.view.connected || !app.view.matched) return;
  const duration = app.view.host_duration || player.status().duration;
  if (duration <= 0) return;
  noteActivity();
  const current = now();
  const base = app.pendingSeek && current - app.pendingSeek.at < PENDING_SEEK_MS
    ? app.pendingSeek.target
    : app.view.position;
  const target = Math.max(0, Math.min(duration, base + delta));
  app.pendingSeek = { target, at: current };
  dispatch((s) => s.seek(target, current));
}

function isFullscreenActive() {
  return Boolean(document.fullscreenElement || document.webkitFullscreenElement);
}

function exitFullscreenIfActive() {
  if (!isFullscreenActive()) return;
  const exit = document.exitFullscreen || document.webkitExitFullscreen;
  if (typeof exit === "function") {
    try { Promise.resolve(exit.call(document)).catch(() => {}); } catch {}
  }
}

function syncFullscreenButton() {
  const active = isFullscreenActive();
  const btn = $("fullscreen");
  if (!btn) return;
  btn.setAttribute("aria-label", active ? "Sair da tela cheia" : "Tela cheia");
  btn.title = active ? "Sair da tela cheia · F" : "Tela cheia · F";
}

function toggleFullscreen() {
  const root = document.documentElement;
  const video = $("video");
  if (isFullscreenActive()) {
    exitFullscreenIfActive();
    return;
  }
  const req = root.requestFullscreen || root.webkitRequestFullscreen;
  if (typeof req === "function") {
    Promise.resolve(req.call(root)).catch(() => video.webkitEnterFullscreen?.());
    return;
  }
  video.webkitEnterFullscreen?.();
}

export function bindEvents() {
  $("create-room").addEventListener("click", () => {
    player.unlock();
    createRoom(null);
  });
  $("copy-code").addEventListener("click", () => {
    if (app.view?.code) copyWithFeedback(app.view.code, $("copy-code"));
  });
  $("copy-link").addEventListener("click", () => {
    if (app.view?.code) copyWithFeedback(roomLink(app.view.code), $("copy-link"));
  });
  $("popover-copy-code").addEventListener("click", () => {
    noteActivity();
    if (app.view?.code) copyWithFeedback(app.view.code, $("popover-copy-code"));
  });
  $("popover-copy-link").addEventListener("click", () => {
    noteActivity();
    if (app.view?.code) copyWithFeedback(roomLink(app.view.code), $("popover-copy-link"));
  });
  $("start-watching").addEventListener("click", () => {
    if (!app.view) return;
    player.unlock();
    if (canReturnToFilm(app.view)) {
      returnToFilm();
      return;
    }
    const cancelling = app.view.preparing || app.view.scheduled;
    if (cancelling && !app.view.starting) return;
    if (!cancelling && !canStart(app.view)) return;
    dispatch((s) => (cancelling ? s.pause(now()) : s.play(now())));
  });
  $("entry-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const value = $("entry-code").value.trim();
    const code = value.includes("#") ? value.slice(value.indexOf("#") + 1) : value;
    player.unlock();
    show("connecting");
    join(safeDecode(code));
  });
  $("again").addEventListener("click", goHome);
  $("leave").addEventListener("click", askToLeave);
  $("confirm-stay").addEventListener("click", closeConfirmLeave);
  $("confirm-leave-btn").addEventListener("click", () => {
    closeConfirmLeave();
    leave();
  });
  $("stop-stream").addEventListener("click", stopStreaming);
  $("host-stream-stop").addEventListener("click", stopStreaming);
  $("stream-invite-btn").addEventListener("click", () => {
    const invited = !app.view?.stream_invite;
    hostCtrl.call((h) => h.invite_stream(invited, now()));
    render(true);
  });
  $("pick").addEventListener("click", () => player.unlock());
  $("pick").addEventListener("cancel", () => {
    if (app.changingFile && app.view && canReturnToFilm(app.view)) returnToFilm();
  });
  $("pick").addEventListener("change", (event) => {
    const files = Array.from(event.target.files || []);
    event.target.value = "";
    app.changingFile = false;
    if (!files.length) return;
    if (app.role === "guest" && files.length > 1) {
      cancelHash();
      clearOverlays();
      app.wantStream = false;
      app.autoResumeStream = false;
      app.autoResumePending = false;
      remember();
      app.stream?.stop();
      app.stream = null;
      setAudioTracks([], null);
      subtitles.clearEmbedded();
      episodes.setFiles(files, { append: false, fromFolder: false });
      return;
    }
    chooseFile(files[0]);
  });
  $("pick-folder").addEventListener("click", () => player.unlock());
  $("pick-folder").addEventListener("change", (event) => {
    const files = Array.from(event.target.files || []);
    event.target.value = "";
    if (!files.length || app.role !== "guest") return;
    cancelHash();
    clearOverlays();
    app.wantStream = false;
    app.autoResumeStream = false;
    app.autoResumePending = false;
    remember();
    app.stream?.stop();
    app.stream = null;
    setAudioTracks([], null);
    subtitles.clearEmbedded();
    episodes.setFiles(files, { append: false, fromFolder: true });
  });
  const onEpisodeListClick = (event) => {
    const btn = event.target.closest("button[data-episode-id]");
    if (!btn || btn.disabled) return;
    const id = Number(btn.dataset.episodeId);
    if (!Number.isFinite(id) || id <= 0) return;
    const current = app.view?.episodes?.current;
    if (current === id) return;
    noteActivity();
    setPopoverOpen(false);
    goEpisode(id);
  };
  $("prepare-episodes-list").addEventListener("click", onEpisodeListClick);
  $("popover-episodes-list").addEventListener("click", onEpisodeListClick);
  $("prev-episode").addEventListener("click", () => {
    const prev = app.view?.episodes?.previous;
    if (prev) {
      noteActivity();
      goEpisode(prev);
    }
  });
  $("next-episode").addEventListener("click", () => {
    const next = app.view?.episodes?.next;
    if (next) {
      noteActivity();
      goEpisode(next);
    }
  });
  $("episode-play-now").addEventListener("click", () => {
    const next = app.view?.episodes?.next;
    if (next) {
      noteActivity();
      goEpisode(next);
    }
  });
  $("episode-cancel-countdown").addEventListener("click", () => {
    noteActivity();
    cancelCountdown();
  });
  $("missing-pick").addEventListener("click", () => {
    player.unlock();
    $("pick").click();
  });
  $("missing-stream").addEventListener("click", () => {
    player.unlock();
    launchGuestStream();
  });
  $("stream").addEventListener("click", () => {
    if (guestStreamLive()) {
      stopStreaming();
      return;
    }
    player.unlock();
    launchGuestStream();
  });
  $("toggle").addEventListener("click", togglePlay);
  $("back").addEventListener("click", () => seekBy(-10));
  $("forward").addEventListener("click", () => seekBy(10));
  $("video").addEventListener("volumechange", syncVolumeIcon);
  $("video").addEventListener("pointerdown", (event) => {
    app.lastVideoPointerType = event.pointerType || "mouse";
    if (app.lastVideoPointerType === "touch") {
      app.touchControlsWereVisible = app.controlsVisible && !document.body.classList.contains("controls-hidden");
    }
  });
  $("video").addEventListener("click", (event) => {
    if (app.popoverOpen || app.subtitleMenuOpen) {
      cancelVideoClick();
      app.popoverOpen = false;
      $("room-popover").hidden = true;
      $("presence-btn").setAttribute("aria-expanded", "false");
      setSubtitleMenuOpen(false);
      noteActivity();
      return;
    }
    if (app.lastVideoPointerType === "touch") {
      cancelVideoClick();
      if (app.touchControlsWereVisible) {
        app.lastActivity = 0;
        if (app.view) {
          updateControlsVisibility(app.view);
        } else {
          app.controlsVisible = false;
          document.body.classList.add("controls-hidden");
        }
      } else {
        noteActivity();
      }
      return;
    }
    if (event.detail >= 2) {
      cancelVideoClick();
      return;
    }
    cancelVideoClick();
    app.clickTimer = setTimeout(() => {
      app.clickTimer = null;
      togglePlay();
    }, DBLCLICK_MS);
  });
  $("video").addEventListener("dblclick", () => {
    if (app.lastVideoPointerType === "touch") return;
    cancelVideoClick();
    noteActivity();
    toggleFullscreen();
  });

  const seekWrap = $("seek-wrap");
  const seekbar = $("seekbar");
  const seekTip = $("seek-tip");
  seekbar.addEventListener("input", () => {
    app.dragging = true;
    seekWrap.classList.add("is-dragging");
    noteActivity();
    const duration = app.view?.host_duration || player.status().duration || 0;
    if (duration > 0) {
      const frac = Math.max(0, Math.min(1, Number(seekbar.value) / SEEK_STEPS));
      seekTip.hidden = false;
      seekTip.textContent = formatTime(frac * duration);
      seekTip.style.left = `${(frac * 100).toFixed(2)}%`;
    }
    if (app.view) renderRoom(app.view);
  });
  const releaseSeek = () => {
    if (!app.dragging) return;
    app.dragging = false;
    seekWrap.classList.remove("is-dragging");
    seekTip.hidden = true;
  };
  seekbar.addEventListener("pointerup", releaseSeek);
  seekbar.addEventListener("pointercancel", releaseSeek);
  window.addEventListener("pointerup", releaseSeek);
  window.addEventListener("blur", releaseSeek);
  seekbar.addEventListener("change", () => {
    app.dragging = false;
    seekWrap.classList.remove("is-dragging");
    const duration = app.view?.host_duration || player.status().duration || 0;
    if (duration > 0) {
      const target = duration * Number(seekbar.value) / SEEK_STEPS;
      app.pendingSeek = { target, at: now() };
      dispatch((s) => s.seek(target, now()));
    }
  });
  seekWrap.addEventListener("pointermove", (event) => {
    const duration = app.view?.host_duration || player.status().duration || 0;
    if (duration <= 0 || seekbar.disabled) {
      seekTip.hidden = true;
      return;
    }
    const frac = app.dragging
      ? Math.max(0, Math.min(1, Number(seekbar.value) / SEEK_STEPS))
      : (() => {
        const rect = seekWrap.getBoundingClientRect();
        const raw = Math.max(0, Math.min(1, (event.clientX - rect.left) / Math.max(1, rect.width)));
        return Math.round(raw * SEEK_STEPS) / SEEK_STEPS;
      })();
    seekTip.hidden = false;
    seekTip.textContent = formatTime(frac * duration);
    seekTip.style.left = `${(frac * 100).toFixed(2)}%`;
  });
  seekWrap.addEventListener("pointerleave", () => {
    if (!app.dragging) seekTip.hidden = true;
  });

  $("mute").addEventListener("click", () => {
    noteActivity();
    toggleMute();
  });
  $("volume").addEventListener("input", (event) => {
    noteActivity();
    const value = Number(event.target.value);
    $("video").volume = value;
    $("video").muted = value === 0;
    if (value > 0) {
      app.unmutedVolume = value;
      $("unmute").hidden = true;
    }
    syncVolumeIcon();
  });
  $("fullscreen").addEventListener("click", () => {
    noteActivity();
    toggleFullscreen();
  });
  document.addEventListener("fullscreenchange", syncFullscreenButton);
  document.addEventListener("webkitfullscreenchange", syncFullscreenButton);
  $("unlock").addEventListener("click", () => {
    $("unlock").hidden = true;
    noteActivity();
    if (!app.view || !app.view.connected || !app.view.matched) {
      player.unlock();
      return;
    }
    if (app.view.playing) {
      if ($("video").paused) player.resume();
    } else {
      player.unlock();
      if (!app.view.preparing && !app.view.scheduled && !app.view.waiting_buffer && canStart(app.view)) {
        dispatch((s) => s.play(now()));
      }
    }
  });
  $("unmute").addEventListener("click", () => {
    $("unmute").hidden = true;
    $("video").muted = false;
    syncVolumeIcon();
  });

  $("presence-btn").addEventListener("click", () => {
    noteActivity();
    if (app.subtitleMenuOpen) setSubtitleMenuOpen(false);
    app.popoverOpen = !app.popoverOpen;
    $("room-popover").hidden = !app.popoverOpen;
    $("presence-btn").setAttribute("aria-expanded", String(app.popoverOpen));
  });
  $("subtitles-btn").addEventListener("click", () => {
    noteActivity();
    setSubtitleMenuOpen(!app.subtitleMenuOpen);
  });
  $("subtitle-close").addEventListener("click", () => {
    setSubtitleMenuOpen(false);
  });
  $("sub-opt-off").addEventListener("click", () => {
    noteActivity();
    app.preferredEmbeddedSub = null;
    subtitles.select("off");
  });
  $("sub-opt-host").addEventListener("click", () => {
    noteActivity();
    app.preferredEmbeddedSub = null;
    subtitles.select("host");
  });
  $("sub-opt-local").addEventListener("click", () => {
    noteActivity();
    app.preferredEmbeddedSub = null;
    subtitles.select("local");
  });
  $("sub-delay-m500").addEventListener("click", () => {
    noteActivity();
    subtitles.adjustDelay(-500);
  });
  $("sub-delay-m100").addEventListener("click", () => {
    noteActivity();
    subtitles.adjustDelay(-100);
  });
  $("sub-delay-reset").addEventListener("click", () => {
    noteActivity();
    subtitles.resetDelay();
  });
  $("sub-delay-p100").addEventListener("click", () => {
    noteActivity();
    subtitles.adjustDelay(100);
  });
  $("sub-delay-p500").addEventListener("click", () => {
    noteActivity();
    subtitles.adjustDelay(500);
  });
  $("subtitle-pick").addEventListener("change", (event) => {
    noteActivity();
    const file = event.target.files[0];
    event.target.value = "";
    subtitles.loadLocalFile(file);
  });
  $("popover-close").addEventListener("click", () => {
    app.popoverOpen = false;
    $("room-popover").hidden = true;
    $("presence-btn").setAttribute("aria-expanded", "false");
  });
  $("change-file").addEventListener("click", () => {
    app.popoverOpen = false;
    $("room-popover").hidden = true;
    $("presence-btn").setAttribute("aria-expanded", "false");
    const view = app.view;
    if (!view) return;
    app.forcePrepare = true;
    app.prepareSettled = false;
    app.changingFile = true;
    if (view.connected && view.matched && (view.playing || view.starting || view.waiting_buffer)) {
      dispatch((s) => s.pause(now()));
    }
    render(true);
    $("pick").click();
  });

  $("stage").addEventListener("pointermove", noteActivity);
  $("stage").addEventListener("pointerdown", (event) => {
    if (event.pointerType === "touch" && event.target === $("video")) return;
    noteActivity();
  });
  $("topbar").addEventListener("pointermove", noteActivity);
  $("topbar").addEventListener("pointerdown", noteActivity);

  setupMediaSession();

  window.addEventListener("keydown", (event) => {
    if (!document.body.classList.contains("in-player") || $("confirm-leave").open) return;
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const target = event.target;
    const isTextLike = target instanceof HTMLTextAreaElement
      || target instanceof HTMLSelectElement
      || Boolean(target && target.isContentEditable)
      || (target instanceof HTMLInputElement && target.type !== "range");
    const ownsArrows = isTextLike
      || (target instanceof HTMLInputElement && target.id !== "seekbar");
    if (event.code === "Space") {
      if (isTextLike) return;
      event.preventDefault();
      if (event.repeat) return;
      togglePlay();
    } else if (event.key === "ArrowLeft") {
      if (ownsArrows) return;
      event.preventDefault();
      const current = now();
      if (event.repeat && current - app.lastKeySeekAt < KEY_SEEK_REPEAT_MS) return;
      app.lastKeySeekAt = current;
      seekBy(-10);
    } else if (event.key === "ArrowRight") {
      if (ownsArrows) return;
      event.preventDefault();
      const current = now();
      if (event.repeat && current - app.lastKeySeekAt < KEY_SEEK_REPEAT_MS) return;
      app.lastKeySeekAt = current;
      seekBy(10);
    } else if (event.key === "f" || event.key === "F") {
      if (isTextLike) return;
      event.preventDefault();
      if (event.repeat) return;
      toggleFullscreen();
    } else if (event.key === "m" || event.key === "M") {
      if (isTextLike) return;
      event.preventDefault();
      if (event.repeat) return;
      noteActivity();
      toggleMute();
    } else if (event.shiftKey && (event.key === "N" || event.key === "n")) {
      if (isTextLike) return;
      const next = app.view?.episodes?.next;
      if (next) {
        event.preventDefault();
        if (event.repeat) return;
        noteActivity();
        goEpisode(next);
      }
    } else if (event.shiftKey && (event.key === "P" || event.key === "p")) {
      if (isTextLike) return;
      const prev = app.view?.episodes?.previous;
      if (prev) {
        event.preventDefault();
        if (event.repeat) return;
        noteActivity();
        goEpisode(prev);
      }
    } else if (event.key === "Escape" && (app.popoverOpen || app.subtitleMenuOpen)) {
      app.popoverOpen = false;
      $("room-popover").hidden = true;
      $("presence-btn").setAttribute("aria-expanded", "false");
      setSubtitleMenuOpen(false);
    }
  });

  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      if (app.role === "host" && hostStream.active()) {
        hostStream.noteHidden();
        setNotice("Esta aba ficou em segundo plano durante o streaming. Mantenha-a visível para evitar travamentos.", NOTICE_MS);
        render(true);
      }
      return;
    }
    resumeConnection();
  });

  window.addEventListener("online", resumeConnection);

  window.addEventListener("pagehide", () => {
    if (app.role === "host") {
      closeHostMedia();
      hostCtrl.pagehide();
      return;
    }
    if (!app.guest) return;
    remember();
    closeSocket();
  });

  window.addEventListener("pageshow", (event) => {
    if (!event.persisted) return;
    if (app.role === "host") {
      tick();
      return;
    }
    if (!app.guest) return;
    resumeConnection();
  });
}

export function showRoom(view) {
  app.role = view.role === "host" ? "host" : "guest";
  app.everConnected = true;
  app.view = view;
  noteActivity();
  renderRoom(view);
}

function boot() {
  bindEvents();
  sweepStaleCaches();

  setInterval(tick, 20);
  try {
    const ticker = new Worker(new URL("./ticker.js", import.meta.url));
    app.ticker = ticker;
    ticker.onmessage = (event) => {
      if (event.data === 1) {
        player.pollSchedule();
      } else {
        tick();
      }
    };
  } catch {}

  const fragment = safeDecode(location.hash.replace(/^#/, ""));
  if (fragment) {
    history.replaceState(null, "", location.pathname + location.search);
    show("connecting");
    join(fragment);
    return;
  }
  const savedHost = loadSavedHost();
  if (savedHost && savedHost.secret) {
    createRoom(savedHost);
    return;
  }
  const saved = remembered();
  if (saved && saved.code) {
    show("connecting");
    join(saved.code);
    return;
  }
  showEntry("");
}

export function start() {
  init().then(boot, () => {
    showEntry("Este navegador não conseguiu carregar o sync2gether. Atualize o navegador e tente de novo.");
  });
}
