import init, { WebGuest, parse_subtitle, shift_subtitle } from "./pkg/sync2gether_web.js";
import { Player, now } from "./player.js";
import { RELAY_URL } from "./config.js";
import { Subtitles, formatDelay } from "./subtitles.js";
import { HostController, clearSavedHost, copyText, loadSavedHost, roomLink } from "./host.js";
import { HostLocalMse, HostStreamController, RemuxBridge } from "./host-stream.js";
import { isMseSupported } from "./mse.js";
import { purgeNamespace, sweepStaleCaches } from "./segment-store.js";
import { EpisodesController, matchTrackPreference, supportsFolderPicker } from "./episodes.js";
import { canStart, renderInvite, renderLobby } from "./lobby.js";
import { company, drawCircles, drawPeople, newsText, others, people, toneOf } from "./people.js";
import { Reactions } from "./reactions.js";
import { Chat } from "./chat.js";
import { MAX_SAYING, Talk, letters } from "./talk.js";
import { FACES } from "./faces.js";
import { Sittings, dayLabel, today } from "./sittings.js";
import {
  ICON_ALERT,
  ICON_CANCEL,
  ICON_INFO,
  ICON_PAUSE,
  ICON_PLAY,
  ICON_VOL_MUTED,
  ICON_VOL_ON,
  bannerState,
  centreState,
  formatTime,
  hex,
  inRoom,
  mediaTitle,
  metricsText,
  speedText,
  unhex,
} from "./ui.js";

const $ = (id) => document.getElementById(id);
const STORE = "sync2gether.room";
const NAME_STORE = "sync2gether.name";
const HASH_STORE = "sync2gether.hashes";
const MAX_HASH_CACHE = 64;
const CONTROLS_HIDE_MS = 3000;
const TOAST_MS = 4000;
const QUIET_NOTE_MS = 2600;
const COPIED_MS = 2000;
const NOTICE_MS = 8000;
const SEEK_STEPS = 10000;
const KEY_SEEK_REPEAT_MS = 250;
const PENDING_SEEK_MS = 800;
const LAST_SECOND = 1;
const DBLCLICK_MS = 250;
const DBLCLICK_UNDO_MS = 700;
const CONNECT_TRYING_MS = 8000;
const CONNECT_RETRY_MS = 2000;
const CONNECT_TEXT = "Entrando…";
const CONNECT_TRYING_TEXT = "Ainda tentando falar com a sala…";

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
  streamOpening: false,
  streamFilm: null,
  copiedAt: null,
  invited: false,
  nameAsked: false,
  resuming: null,
  resumeAt: null,
  resumedFrom: null,
  hostRemux: null,
  hostLocalMse: null,
  streamNames: new Map(),
  refused: null,
  hostEnded: false,
  hostHidden: false,
  connectingSince: null,
  rememberedText: null,
  lastActivity: 0,
  controlsVisible: true,
  popoverOpen: false,
  chatTab: false,
  quiet: false,
  quietTimer: null,
  subtitleMenuOpen: false,
  audioTracks: [],
  activeAudioTrack: null,
  unmutedVolume: 1,
  lastKeySeekAt: 0,
  pendingSeek: null,
  clickTimer: null,
  clickUndo: null,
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
};

const sittings = new Sittings(localStore());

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
    const name = app.streamNames.get(id) || null;
    app.streamNames.delete(id);
    setToast(name ? `${name} não recebeu o filme. Peça para usar o próprio arquivo.` : "Um convidado não recebeu o filme. Peça para usar o próprio arquivo.");
    hostCtrl.call((h) => h.stop_stream(id, now()));
    render(true);
  },
  onOver: (id) => {
    app.streamNames.delete(id);
    hostCtrl.call((h) => h.stream_over(id, now()));
  },
  onStateChange: () => render(true),
});

const hostCtrl = new HostController({
  player,
  relayUrl,
  onView: (view) => {
    if (!view.ended) minuteOfHost(view);
    renderHostView(view, false);
  },
  onStreamOffer: (id, sdp, name) => {
    app.streamNames.set(id, name || null);
    hostStream.handleOffer(id, sdp);
  },
  onStreamStop: (id) => {
    app.streamNames.delete(id);
    hostStream.handleRemoteStop(id);
  },
  onPersonNews: showPersonNews,
  onReacted: showReaction,
  onSaid: showSaying,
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
      $("hashing-text").textContent = text || "Conferindo o arquivo";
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

export function setRefused(text) {
  app.refused = text || null;
  if (app.view) renderRoom(app.view);
}

export function setPopoverOpen(open) {
  app.popoverOpen = Boolean(open);
  $("room-popover").hidden = !app.popoverOpen;
  $("presence-btn").setAttribute("aria-expanded", String(app.popoverOpen));
  if (app.view) renderChat(app.view);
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
    setPopoverOpen(false);
  }
  renderSubtitles();
}

function localStore() {
  try {
    return window.localStorage;
  } catch {
    return { getItem: () => null, setItem() {}, removeItem() {} };
  }
}

function savedName() {
  try {
    return (localStorage.getItem(NAME_STORE) || "").trim();
  } catch {
    return "";
  }
}

function saveName(name) {
  try { localStorage.setItem(NAME_STORE, name.trim()); } catch {}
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

function myName() {
  return savedName() || browserName();
}

function live(view) {
  return Boolean(view?.matched && (view.role === "host" || inRoom(view)));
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
    const text = JSON.stringify({ code: app.code, key: hex(key) });
    if (text === app.rememberedText) return;
    app.rememberedText = text;
    sessionStorage.setItem(STORE, text);
  } catch {}
}
function forget() {
  app.rememberedText = null;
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
  if (!view || !view.loaded || !view.watching) {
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
    if (!live(app.view)) return;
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
    if (!live(app.view)) return;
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
    if (!live(app.view)) return;
    const duration = app.view.host_duration || player.status().duration || 0;
    if (duration <= 0) return;
    noteActivity();
    const target = Math.max(0, Math.min(duration, details.seekTime));
    app.pendingSeek = { target, at: now() };
    dispatch((s) => s.seek(target, now()));
  });
}

function onExternalPause() {
  if (!live(app.view)) return;
  const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
  if (app.view.playing || cancelling) {
    dispatch((s) => s.pause(now()));
  }
}

function onExternalPlay() {
  if (!live(app.view)) return;
  const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
  if (!app.view.playing && !cancelling) {
    dispatch((s) => s.play(now()));
  }
}

function setToast(message) {
  app.toast = message;
  app.toastUntil = now() + TOAST_MS;
}

const reactions = new Reactions($("reactions"), $("face-row"), (face) => react(face));
const talk = new Talk($("talk"), (who) => reactions.faceOf(who), () => reactions.refresh());
reactions.speaks = (who) => talk.speaks(who);
reactions.changed = () => talk.wear();

const chat = new Chat($("chat-lines"), $("chat-empty"));

export function showSaying({ who, text }) {
  const list = people(app.view);
  const index = list.findIndex((person) => person.id === who);
  if (index >= 0) chat.keep(list[index], toneOf(index), text);
  talk.hear(who, text);
}

const conversing = () => app.popoverOpen && app.chatTab && !$("room-tabs").hidden;

export function setChatTab(open) {
  app.chatTab = Boolean(open);
  if (app.view) renderChat(app.view);
  if (conversing()) chat.toEnd();
}

export function setQuiet(quiet) {
  app.quiet = Boolean(quiet);
  clearTimeout(app.quietTimer);
  $("quiet-note").hidden = !app.quiet;
  if (app.quiet) app.quietTimer = setTimeout(() => { $("quiet-note").hidden = true; }, QUIET_NOTE_MS);
  if (app.view) renderTalk(app.view);
}

function renderChat(view) {
  const has = Boolean(view.can_talk) || !chat.isEmpty();
  $("room-tabs").hidden = !has;
  $("room-title").hidden = has;
  const shown = conversing();
  const appears = shown && $("chat-pane").hidden;
  $("room-pane").hidden = has && app.chatTab;
  $("chat-pane").hidden = !(has && app.chatTab);
  $("chat-form").hidden = !view.can_talk && document.activeElement !== $("chat-input");
  $("tab-room").setAttribute("aria-selected", String(!app.chatTab));
  $("tab-chat").setAttribute("aria-selected", String(Boolean(app.chatTab)));
  $("sayings-btn").hidden = !view.can_talk;
  $("sayings-btn").classList.toggle("is-active", app.quiet);
  $("sayings-btn").setAttribute("aria-pressed", String(!app.quiet));
  $("sayings-btn").title = app.quiet ? "Ligar falas na tela" : "Desligar falas na tela";
  if (appears) chat.toEnd();
  const silent = app.quiet || shown;
  if (silent !== talk.silent) talk.silence(silent);
}

export function openTalk() {
  if (!app.view?.can_talk) return;
  setSubtitleMenuOpen(false);
  if (app.quiet || conversing()) {
    setTrayOpen(false);
    app.chatTab = true;
    setPopoverOpen(true);
    $("chat-input").focus();
    return;
  }
  if (app.popoverOpen) setPopoverOpen(false);
  setTrayOpen(true);
  $("talk-input").focus();
}

function say(input) {
  const text = input.value.trim();
  if (!text) return true;
  if (!app.view?.can_talk) return false;
  let went = false;
  dispatch((s) => { went = s.say(text, now()); });
  if (went) input.value = "";
  return went;
}

function trimField(input, note) {
  if (letters(input.value) > MAX_SAYING) input.value = Array.from(input.value).slice(0, MAX_SAYING).join("");
  const left = MAX_SAYING - letters(input.value);
  note.hidden = left > 25;
  note.textContent = String(left);
}

function trimSaying() {
  const input = $("talk-input");
  trimField(input, $("talk-left"));
  $("talk-invite-text").textContent = input.value.trim() || "Falar com a sala";
  $("face-tray").classList.toggle("has-draft", Boolean(input.value));
}

function renderTalk(view) {
  renderChat(view);
  talk.update(view);
  $("talk-form").hidden = !view.can_talk && !app.trayOpen;
  $("talk-invite").hidden = !(view.can_talk && view.watching && view.paused) || app.trayOpen || talk.silent || view.preparing || view.scheduled;
  $("react-btn").title = view.can_talk ? "Reagir ou falar" : "Reagir · 1 a 6";
  $("react-btn").setAttribute("aria-label", view.can_talk ? "Reagir ou falar" : "Reagir");
}

export function showReaction({ who, face }) {
  reactions.show(who, face);
}

function react(face) {
  setTrayOpen(false);
  if (app.view?.can_react) dispatch((s) => s.react(face, now()));
}

export function setTrayOpen(open) {
  const was = app.trayOpen;
  app.trayOpen = Boolean(open) && Boolean(app.view?.can_react);
  if (was && !app.trayOpen && $("face-tray").contains(document.activeElement)) document.activeElement.blur();
  document.body.classList.toggle("tray-open", app.trayOpen);
  if (app.trayOpen) $("talk-form").hidden = !app.view.can_talk;
  $("face-tray").hidden = !app.trayOpen;
  $("react-btn").setAttribute("aria-expanded", String(app.trayOpen));
}

function renderReactions(view) {
  const button = $("react-btn");
  button.hidden = !view.can_react;
  if (!view.can_react && app.trayOpen && !$("talk-input").value) setTrayOpen(false);
  const own = $("presence-people").querySelector(`[data-id="${view.me}"]`);
  if (own && !button.hidden) button.style.left = `${$("presence-btn").offsetLeft + own.offsetLeft}px`;
  reactions.update(view);
  renderTalk(view);
}

function showPersonNews(news) {
  const text = newsText(news);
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
  if (app.stream || app.objectUrl) subtitles.clearLocal();
  dropStream();
  resetMovieState();
  flushPendingPurges(null);
  loadOwnFile(file, media);
}

function dropStream() {
  if (!app.stream) return;
  const namespace = app.stream.stopForSwitch();
  if (namespace) app.pendingPurgeNamespaces.add(namespace);
  app.guest?.stop_stream(now());
  app.stream = null;
}

function loadOwnFile(file, media) {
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
        if (command.ended) app.wantStream = false;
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
          setToast("Chegou uma legenda da sala");
        }
      }
    } else if (command.kind === "person_news") {
      showPersonNews(command);
    } else if (command.kind === "reacted") {
      showReaction(command);
    } else if (command.kind === "said") {
      showSaying(command);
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
  let socket;
  try {
    socket = new WebSocket(relayUrl());
  } catch {
    app.connectAt = now() + CONNECT_RETRY_MS;
    return;
  }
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
  app.stream?.controlBack();
  app.lastRender = 0;
  tick();
}

function freshRoom() {
  cancelHash();
  episodes.reset();
  revokeObjectUrl();
  clearOverlays();
  clearMediaSession();
  cancelVideoClick();
  app.preferredAudio = null;
  app.preferredEmbeddedSub = null;
  flushPendingPurges(null);
  app.connectAt = null;
  app.streamOpening = false;
  app.streamFilm = null;
  app.copiedAt = null;
  app.invited = false;
  app.resumeAt = null;
  app.resumedFrom = null;
  app.popoverOpen = false;
  app.chatTab = false;
  chat.clear();
  $("chat-input").value = "";
  trimField($("chat-input"), $("chat-left"));
  app.dragging = false;
  app.pendingSeek = null;
  app.toast = null;
  app.refused = null;
  app.hostHidden = false;
  app.streamNames.clear();
  setNotice(null);
}

function createRoom(saved) {
  forget();
  closeSocket();
  freshRoom();
  closeGuest();
  app.role = "host";
  app.code = null;
  app.wantStream = false;
  app.everConnected = true;
  app.hostEnded = false;
  app.nameAsked = !savedName();
  $("host-name").value = "";
  hostCtrl.start(myName(), saved || null);
}

function join(code) {
  clearSavedHost();
  freshRoom();
  app.stream?.stop();
  app.stream = null;
  hostCtrl.close();
  closeHostMedia();
  setAudioTracks([], null);
  subtitles.clearAll();
  app.role = "guest";
  let guest;
  try {
    guest = new WebGuest(code, myName());
  } catch (error) {
    askInvite("", String(error && error.message || error));
    return;
  }
  closeGuest();
  app.guest = guest;
  app.code = code;
  app.everConnected = false;
  app.wantStream = true;
  const saved = remembered();
  if (saved && saved.code === code && saved.key) guest.resume_with(unhex(saved.key));
  guest.start(now());
  pump();
}

function closeGuest() {
  const guest = app.guest;
  app.guest = null;
  if (guest) {
    try { guest.free(); } catch {}
  }
}

function closeHostMedia() {
  hostStream.setFile({});
  app.hostLocalMse?.close();
  app.hostLocalMse = null;
  app.hostRemux?.close();
  app.hostRemux = null;
  app.refused = null;
}

function formatMkvError(error) {
  const what = error?.kind === "unsupported_audio"
    ? `O navegador não toca o áudio ${error.codecs?.join(", ") || "deste arquivo"}.`
    : error?.kind === "unsupported_video"
    ? "O navegador não toca o vídeo deste arquivo."
    : "O navegador não conseguiu abrir este MKV.";
  return `${what} Abra a sala pelo app ou escolha um MP4.`;
}

function leave() {
  exitFullscreenIfActive();
  if (app.role === "host") {
    sittings.close(now());
    closeHostMedia();
    hostCtrl.leave();
  } else {
    app.stream?.stop(true);
    app.stream = null;
    call((g) => g.leave(now()));
    forget();
  }
  setAudioTracks([], null);
  subtitles.clearAll();
  player.unload(0);
  goHome();
}

function goHome() {
  closeSocket();
  app.stream?.stop();
  app.stream = null;
  freshRoom();
  closeGuest();
  app.role = "guest";
  app.view = null;
  app.everConnected = false;
  app.wantStream = false;
  showEntry("");
}

function openPicker(resuming = null) {
  player.unlock();
  app.resuming = resuming;
  $("pick").multiple = app.role === "guest" && Boolean(app.guest) && Boolean(app.view?.episodes?.rows.length);
  $("pick").click();
}

function choseFiles(files, fromFolder) {
  if (!files.length) return;
  if (app.guest && app.role === "guest") {
    if (app.view?.episodes?.rows.length) useOwnEpisodes(files, fromFolder);
    else checkOwnFile(files[0]);
    return;
  }
  if (!hostCtrl.active()) createRoom(null);
  hostFile(files[0], app.resuming);
  app.resuming = null;
}

function useOwnEpisodes(files, fromFolder) {
  cancelHash();
  clearOverlays();
  setAudioTracks([], null);
  subtitles.clearEmbedded();
  dropStream();
  episodes.setFiles(files, { append: false, fromFolder });
}

function hashFile(file, { includeTable, progress, done, failed }) {
  cancelHash();
  const id = ++app.hashJob;
  $("hashing").hidden = false;
  $("hashing-text").textContent = "Conferindo o arquivo";
  $("hashing-bar").style.width = "0%";
  const worker = new Worker(new URL("./hash-worker.js", import.meta.url), { type: "module" });
  app.hashWorker = worker;
  const over = () => {
    worker.terminate();
    if (app.hashWorker === worker) app.hashWorker = null;
    return id === app.hashJob;
  };
  const fail = () => {
    $("hashing").hidden = true;
    failed();
    setNotice("Não foi possível ler este arquivo.", NOTICE_MS);
  };
  worker.onmessage = (event) => {
    const data = event.data;
    if (id !== app.hashJob) {
      over();
    } else if (data.progress !== undefined) {
      $("hashing-bar").style.width = `${(100 * data.progress / Math.max(1, data.total)).toFixed(1)}%`;
      progress(data.progress, data.total);
    } else if (over()) {
      if (data.error) {
        fail();
        return;
      }
      rememberFileHash(file, data.media);
      done(data, id);
    }
  };
  worker.onerror = () => {
    if (over()) fail();
  };
  worker.postMessage({ id, file, includeTable });
}

function checkOwnFile(file) {
  const cached = lookupCachedHash(file);
  if (cached) {
    useOwnFile(file, cached);
    return;
  }
  const quiet = Boolean(app.stream) || Boolean(app.view?.host_web_stream);
  const report = (done, total) => call((g) => g.set_loading(file.name, done, total));
  const checking = (done, total) => `Conferindo o seu arquivo (${Math.floor(100 * done / Math.max(1, total))}%). O filme continua.`;
  if (quiet) setNotice(checking(0, file.size), 0);
  else report(0, file.size);
  hashFile(file, {
    includeTable: false,
    progress: (done, total) => {
      if (quiet) setNotice(checking(done, total), 0);
      else report(done, total);
    },
    done: ({ media }) => {
      $("hashing").hidden = true;
      if (quiet) setNotice(null);
      useOwnFile(file, media);
    },
    failed: () => {
      if (quiet) setNotice(null);
      else call((g) => g.set_media(undefined, 0, undefined));
    },
  });
}

function useOwnFile(file, media) {
  const same = app.view?.host_media?.hash === media.hash;
  if (!same && (app.stream || app.view?.host_web_stream)) {
    setNotice("Esse arquivo não é igual ao da sala. Você continua recebendo o filme.", NOTICE_MS);
    render(true);
    return;
  }
  dropStream();
  resetMovieState();
  episodes.addSingleFile(file, media);
  loadOwnFile(file, media);
}

function hostFile(file, resuming) {
  clearOverlays();
  closeHostMedia();
  revokeObjectUrl();
  resetMovieState();
  sittings.open(file.name, resuming, now());
  app.resumeAt = resuming?.position > 0 ? resuming.position : null;
  app.resumedFrom = null;
  hostCtrl.call((h) => h.set_loading(file.name, 0, file.size, now()));
  hashFile(file, {
    includeTable: true,
    progress: (done, total) => hostCtrl.call((h) => h.set_loading(file.name, done, total, now())),
    done: (data, id) => openHostFile(file, data, id),
    failed: () => hostCtrl.call((h) => h.set_media(undefined, 0, undefined, now())),
  });
}

function offerHostFile(file, data, remux) {
  hostStream.setFile({ file, media: data.media, chunkSize: data.chunkSize, digest: data.digest, hashTable: data.hashTable, remux });
  let generation = 0;
  hostCtrl.call((h) => {
    generation = h.set_media(data.media.hash, data.media.bytes, file.name, now());
    h.set_stream_capability(true, Boolean(remux), now());
  });
  return generation;
}

function refuseHostFile(file, data, text) {
  app.refused = text;
  hostCtrl.call((h) => {
    h.set_media(data.media.hash, data.media.bytes, file.name, now());
    h.set_stream_capability(false, false, now());
  });
  player.unload(hostCtrl.host ? hostCtrl.host.generation() : 0);
  hostCtrl.pump();
}

async function openHostFile(file, data, id) {
  if (!/\.(mkv|mka|mks)$/i.test(file.name)) {
    $("hashing").hidden = true;
    app.objectUrl = URL.createObjectURL(file);
    player.load(app.objectUrl, offerHostFile(file, data, null));
    hostCtrl.pump();
    return;
  }
  const remux = new RemuxBridge();
  const probe = await remux.open(file);
  if (id !== app.hashJob) {
    remux.close();
    return;
  }
  $("hashing").hidden = true;
  if (!probe.ok || !isMseSupported(probe.mse.mime)) {
    remux.close();
    refuseHostFile(file, data, probe.ok
      ? "Este navegador não toca o vídeo deste MKV. Abra a sala pelo app ou escolha um MP4."
      : formatMkvError(probe.error));
    return;
  }
  app.hostRemux = remux;
  const generation = offerHostFile(file, data, remux);
  remux.index(0, remux).then((index) => {
    if (app.hostRemux === remux) hostCtrl.call((h) => h.use_index(index));
  }, () => {});
  if (probe.skippedAudio?.length) {
    setNotice(`O navegador não toca o áudio ${probe.skippedAudio.join(", ")} deste arquivo. Pelo app, todas as faixas tocam.`, NOTICE_MS);
  }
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
    now,
  });
  hostCtrl.pump();
}

function minuteOfHost(view) {
  const status = player.status();
  if (view.host_loading || !status.loaded || status.duration <= 0) return;
  if (app.resumeAt !== null) {
    if (!view.matched || view.preparing || view.scheduled) return;
    const at = app.resumeAt;
    app.resumeAt = null;
    if (at < status.duration) {
      hostCtrl.call((h) => {
        app.resumedFrom = h.key_before(at);
        h.seek(app.resumedFrom, now());
      });
    }
    return;
  }
  if (status.seeking) return;
  sittings.note({ position: status.ended ? status.duration : status.position, duration: status.duration, people: others(view) }, now());
}

export function startStreaming(createStream) {
  if (!app.guest) return;
  cancelHash();
  episodes.cancelHash();
  revokeObjectUrl();
  resetMovieState();
  app.wantStream = true;
  app.streamFilm = app.view?.host_media?.hash || null;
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
  if (!app.guest || app.streamOpening) return;
  app.streamOpening = true;
  const guest = app.guest;
  let module = null;
  try {
    module = await import("./stream.js");
  } catch {
    app.streamOpening = false;
    app.wantStream = false;
    setNotice("Não foi possível carregar a página inteira. Recarregue e tente de novo.", NOTICE_MS);
    render(true);
    return;
  }
  app.streamOpening = false;
  if (app.guest !== guest || app.role !== "guest") return;
  startStreaming(module.createStream);
}

function followFilm(view) {
  if (!app.wantStream || app.streamOpening || !view.connected || view.matched) return;
  if (!view.host_web_stream || !view.host_media || view.host_loading || view.episodes?.switching) return;
  if (app.stream) {
    if (app.stream.phase !== "failed" || app.streamFilm === view.host_media.hash) return;
    app.stream.stop();
    app.stream = null;
  }
  if (view.episodes?.rows.length && episodes.hasFiles() && !view.episodes.missing) return;
  launchGuestStream();
}

function guestStreamLive() {
  return Boolean(app.stream) && app.stream.phase !== "failed";
}

function closeConfirmLeave() {
  const dialog = $("confirm-leave");
  if (dialog.open) dialog.close();
}

function askToLeave() {
  const view = app.view;
  if (!inRoom(view)) {
    leave();
    return;
  }
  const isHost = app.role === "host";
  $("confirm-leave-title").textContent = isHost ? "Encerrar a sala?" : "Sair da sala?";
  $("confirm-leave-detail").textContent = isHost
    ? `A sala fecha para ${company(view)} também. O filme fica em Últimas sessões, para continuar outro dia.`
    : `O filme continua para ${company(view)}. Dá para voltar pelo mesmo convite.`;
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
    setTrayOpen(false);
    $("react-btn").hidden = true;
    reactions.clear();
    talk.clear();
    $("talk-input").value = "";
    trimSaying();
    setPopoverOpen(false);
    setSubtitleMenuOpen(false);
  }
}

function showConnecting() {
  app.connectingSince = now();
  $("connecting-text").textContent = CONNECT_TEXT;
  $("connecting-back").hidden = false;
  show("connecting");
}

function connectingText() {
  const since = app.connectingSince ?? now();
  return now() - since >= CONNECT_TRYING_MS ? CONNECT_TRYING_TEXT : CONNECT_TEXT;
}

export function show(id) {
  for (const section of ["entry", "join", "connecting", "ended", "room"]) {
    $(section).hidden = section !== id;
  }
  const inRoom = id === "room";
  $("brand").hidden = inRoom;
  $("leave").hidden = !inRoom;
  if (!inRoom) {
    closeConfirmLeave();
    $("stage-title").hidden = true;
    $("presence-btn").hidden = true;
    setPlayerMode(false);
  }
}

export function showEntry(error, list = sittings.list(), day = today()) {
  show("entry");
  const latest = list[0];
  $("first-lead").hidden = Boolean(latest);
  $("latest").hidden = !latest;
  $("continue").hidden = !latest;
  $("continue-hint").hidden = !latest;
  $("choose-film").textContent = latest ? "Escolher outro" : "Escolher o filme";
  $("choose-film").classList.toggle("primary", !latest);
  $("choose-film").classList.toggle("secondary", Boolean(latest));
  $("entry").classList.toggle("has-latest", Boolean(latest));
  if (latest) {
    $("latest-name").textContent = mediaTitle(latest.name);
    $("latest-where").textContent = `parou em ${formatTime(latest.position)}`;
    $("latest-when").textContent = `${dayLabel(latest.day, day)}${latest.people.length ? `, com ${company({ people: latest.people.map((name, id) => ({ id, name })) })}` : ""}`;
    $("latest-forget").setAttribute("aria-label", `Tirar ${mediaTitle(latest.name)} da lista`);
    $("latest-forget").onclick = () => forgetSitting(latest.id);
    $("continue").onclick = () => openPicker(latest);
    $("continue-hint").textContent = `O navegador pede o arquivo de novo: ${latest.name}`;
  }
  $("sittings").hidden = list.length < 2;
  $("sittings-list").replaceChildren(...list.slice(1).map((entry) => sittingRow(entry, day)));
  $("entry-error").hidden = !error;
  $("entry-error").textContent = error || "";
}

function forgetSitting(id) {
  sittings.forget(id);
  showEntry("");
}

function sittingRow(entry, day) {
  const row = document.createElement("div");
  row.className = "sitting";
  const go = document.createElement("button");
  go.type = "button";
  go.className = "sitting-go";
  const name = document.createElement("span");
  name.className = "sitting-name";
  name.textContent = mediaTitle(entry.name);
  const detail = document.createElement("span");
  detail.className = "sitting-detail";
  const people = company({ people: entry.people.map((person, id) => ({ id, name: person })) });
  detail.textContent = `Parou em ${formatTime(entry.position)}${entry.people.length ? `, com ${people}` : ""} · ${dayLabel(entry.day, day)}`;
  go.append(name, detail);
  go.addEventListener("click", () => openPicker(entry));
  const drop = $("latest-forget").cloneNode(true);
  drop.removeAttribute("id");
  drop.setAttribute("aria-label", `Tirar ${mediaTitle(entry.name)} da lista`);
  drop.onclick = () => forgetSitting(entry.id);
  row.append(go, drop);
  return row;
}

export function askInvite(code, error) {
  show("join");
  $("join-title").textContent = error ? "Não deu para entrar" : code ? "Você recebeu um convite" : "Cole o convite que você recebeu";
  $("entry-code").value = code;
  $("entry-code").hidden = Boolean(code);
  $("entry-name").value = savedName();
  $("join-error").hidden = !error;
  $("join-error").textContent = error || "";
  $(code ? "entry-name" : "entry-code").focus();
}

export function showEnded(title, text) {
  show("ended");
  $("ended-title").textContent = title;
  $("ended-text").textContent = text;
}

function noteActivity() {
  app.lastActivity = now();
  app.hostHidden = false;
  if (!app.controlsVisible) {
    app.controlsVisible = true;
    document.body.classList.remove("controls-hidden");
  }
}

function hiddenHint() {
  return app.hostHidden ? "Esta aba ficou escondida. O filme sai dela: deixe-a à vista para ninguém travar." : null;
}

function updateControlsVisibility(view) {
  if (!document.body.classList.contains("in-player")) return;
  const keep = app.popoverOpen
    || app.trayOpen
    || app.subtitleMenuOpen
    || app.dragging
    || !view.playing
    || (view.role !== "host" && !inRoom(view))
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

function showOver(view) {
  const text = view.error || view.notice || "A sala acabou.";
  const at = text.indexOf(". ") + 1;
  showEnded((at ? text.slice(0, at) : text).replace(/\.$/, ""), at ? text.slice(at + 1) : "");
}

function renderHostView(view, force) {
  const time = now();
  if (!force && !view.ended && time - app.lastRender < 120) return;
  app.lastRender = time;
  app.view = view;
  if (view.ended) {
    if (!app.hostEnded) {
      app.hostEnded = true;
      sittings.close(now());
      clearSavedHost();
      hostCtrl.closeAll();
      closeHostMedia();
      hostCtrl.forget();
    }
    if (!$("ended").hidden) return;
    exitFullscreenIfActive();
    clearOverlays();
    clearMediaSession();
    cancelHash();
    revokeObjectUrl();
    setAudioTracks([], null);
    showOver(view);
    subtitles.clearAll();
    player.unload(0);
    return;
  }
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
  if (view.connected) {
    app.everConnected = true;
    remember();
  }
  if (view.ended) {
    forget();
    closeSocket();
    exitFullscreenIfActive();
    freshRoom();
    app.wantStream = false;
    app.stream?.stop();
    app.stream = null;
    setAudioTracks([], null);
    if (!$("ended").hidden) return;
    showOver(view);
    subtitles.clearAll();
    player.unload(0);
    return;
  }
  if (!app.everConnected) {
    show("connecting");
    $("connecting-text").textContent = connectingText();
    return;
  }
  followFilm(view);
  renderRoom(view);
}

function filmOver(view) {
  if (!view.watching || !view.loaded || !view.paused || view.episodes?.next || view.episodes?.switching) return false;
  const moving = view.preparing || view.scheduled || view.waiting_buffer;
  const stopped = inRoom(view) && !view.paused_by && !moving && (view.host_ended || (view.host_duration > 0 && view.position + LAST_SECOND >= view.host_duration));
  return player.status().ended || stopped;
}

export function renderRoom(view, over = filmOver(view)) {
  expireNotice();
  show("room");
  if (app.toast && now() > app.toastUntil) app.toast = null;

  const isHost = view.role === "host";
  $("leave").querySelector(".back-label").textContent = isHost ? "Encerrar sala" : "Sair da sala";
  const switching = Boolean(view.episodes?.switching);
  const inPlayer = view.watching && (Boolean(isHost ? view.host_media : view.guest_media) || switching);
  setPlayerMode(inPlayer);
  $("lobby").hidden = inPlayer;
  $("stage").hidden = !inPlayer;
  const currentEp = view.episodes?.rows?.find((r) => r.current);
  const film = mediaTitle(view.host_file_name || currentEp?.name);
  $("stage-title").hidden = !inPlayer;
  $("stage-title").textContent = film;
  $("presence-btn").hidden = !inPlayer;
  const receiving = !isHost && guestStreamLive();
  episodes.render(view, { isHost, streamLive: receiving });

  const link = roomLink(isHost ? view.code : null);
  const copied = app.copiedAt !== null && now() - app.copiedAt < COPIED_MS;
  renderInvite(view, { link, copied, invited: app.invited });
  if (inPlayer) renderPlayer(view, { isHost, film, receiving, over });
  else {
    renderLobby(view, {
      stream: app.stream,
      wantStream: app.wantStream,
      checking: Boolean(app.hashWorker) && (isHost || !app.stream),
      refused: app.refused,
      notice: app.notice || hiddenHint(),
      over,
      invited: app.invited && !copied,
      resumedFrom: app.resumedFrom,
      folders: app.folderSupported,
    });
    $("host-name").hidden = !(isHost && app.nameAsked);
  }
  updateMediaSession(view, localVideoPaused(view), view.host_duration || player.status().duration);
}

function renderPanel(view, { isHost, film, receiving }) {
  drawPeople($("popover-people"), view);
  $("popover-film").textContent = film;
  const sending = isHost ? speedText(hostStream.metrics().bps) : "";
  $("popover-flow").textContent = receiving ? app.stream.describe() : sending ? `Enviando o filme a ${sending}` : isHost ? "" : "Usando o seu arquivo";
  const change = $("popover-change");
  const queue = Boolean(view.episodes?.rows.length);
  change.hidden = !isHost && !receiving;
  change.textContent = isHost ? "Trocar filme" : queue ? "Usar meus arquivos" : "Já tenho este arquivo";
  $("popover-metrics").textContent = metricsText(view);
}

function renderBanner(view) {
  const banner = bannerState(view, app.notice, app.toast, hiddenHint());
  $("video-notice").hidden = !banner;
  $("notice").textContent = banner?.text || "";
  if (!banner) return;
  $("video-notice").dataset.tone = banner.kind === "alert" ? "warning" : "info";
  const icon = $("video-notice-icon");
  if (icon.dataset.kind === banner.kind) return;
  icon.dataset.kind = banner.kind;
  icon.innerHTML = banner.kind === "alert" ? ICON_ALERT : ICON_INFO;
}

function renderCentre(view, { isHost, film, over }) {
  const centre = centreState(view, { stream: app.stream, over });
  const ending = Boolean(centre?.ending);
  $("stage-dim").dataset.dim = centre ? centre.dim : "";
  $("ending").hidden = !ending;
  $("center-notice").hidden = !centre || ending;
  $("center-notice").toggleAttribute("data-calm", centre?.calm === true);
  if (ending) {
    drawCircles($("ending-people"), view);
    $("ending-seen").textContent = `Você viu ${film}${others(view).length ? ` com ${company(view)}` : ""}`;
    $("choose-other").hidden = !isHost;
  } else if (centre) {
    $("center-spinner").hidden = !centre.spinner;
    $("center-notice-title").textContent = centre.title;
    $("center-notice-detail").textContent = centre.detail;
    $("stream-retry").hidden = !centre.retry;
  }
}

function renderPlayer(view, shown) {
  const localPaused = localVideoPaused(view);
  drawCircles($("presence-people"), view);
  renderReactions(view);
  renderPanel(view, shown);
  renderCentre(view, shown);
  renderBanner(view);

  const cancelling = view.preparing || view.scheduled || view.waiting_buffer;
  const localPlaying = !localPaused;
  const toggle = $("toggle");
  const toggleIcon = $("toggle-icon");
  const canControl = live(view);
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

  $("time").textContent = formatTime(currentPos);
  $("duration").textContent = formatTime(duration);
  syncVolumeIcon();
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
  if (!live(app.view)) return null;
  noteActivity();
  const cancelling = app.view.preparing || app.view.scheduled || app.view.waiting_buffer;
  const localPaused = localVideoPaused(app.view);
  if (cancelling) {
    dispatch((s) => s.pause(now()));
    return null;
  }
  if (app.view.playing) {
    if (localPaused) {
      $("unlock").hidden = true;
      player.resume();
      return null;
    }
    dispatch((s) => s.pause(now()));
    return "pause";
  }
  if (!localPaused) {
    player.run({ kind: "pause", paused: true });
    dispatch((s) => s.pause(now()));
    return "pause";
  }
  player.unlock();
  dispatch((s) => s.play(now()));
  return "play";
}

function undoLastVideoClick() {
  const last = app.clickUndo;
  app.clickUndo = null;
  if (!last || now() - last.at >= DBLCLICK_UNDO_MS) return;
  if (!live(app.view)) return;
  const at = now();
  if (last.act === "play") dispatch((s) => s.pause(at));
  else dispatch((s) => s.play(at));
}

function seekBy(delta) {
  if (!live(app.view)) return;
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
  $("choose-film").addEventListener("click", () => openPicker());
  $("choose-other").addEventListener("click", () => openPicker());
  $("got-invite").addEventListener("click", () => askInvite("", ""));
  $("join-back").addEventListener("click", goHome);
  $("connecting-back").addEventListener("click", goHome);
  for (const id of ["copy-invite", "popover-invite"]) {
    $(id).addEventListener("click", async () => {
      noteActivity();
      const { link } = $(id).dataset;
      if (!link) return;
      if (await copyText(link)) {
        app.copiedAt = now();
        app.invited = true;
      } else {
        setNotice(`Não foi possível copiar. Selecione o link: ${link}`, NOTICE_MS);
      }
      render(true);
    });
  }
  $("host-name").addEventListener("input", (event) => {
    const name = event.target.value;
    saveName(name);
    hostCtrl.call((h) => h.set_name(name.trim() || browserName(), now()));
  });
  $("start-watching").addEventListener("click", (event) => {
    if (!app.view) return;
    player.unlock();
    const { act } = event.currentTarget.dataset;
    if (act === "start") dispatch((s) => s.play(now()));
    else if (act === "cancel") dispatch((s) => s.pause(now()));
    else if (act === "film" || act === "copy") openPicker();
    else if (act === "retry") launchGuestStream();
  });
  $("from-start").addEventListener("click", (event) => {
    const to = Number(event.currentTarget.dataset.to);
    dispatch((s) => s.seek(to, now()));
  });
  for (const id of ["change-film", "own-file", "popover-change"]) {
    $(id).addEventListener("click", () => {
      setPopoverOpen(false);
      openPicker();
    });
  }
  $("own-folder").addEventListener("click", () => {
    player.unlock();
    $("pick-folder").click();
  });
  $("entry-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const value = $("entry-code").value.trim();
    const code = value.includes("#") ? value.slice(value.indexOf("#") + 1) : value;
    saveName($("entry-name").value);
    player.unlock();
    showConnecting();
    join(safeDecode(code));
  });
  $("again").addEventListener("click", goHome);
  $("leave").addEventListener("click", askToLeave);
  $("confirm-stay").addEventListener("click", closeConfirmLeave);
  $("confirm-leave-btn").addEventListener("click", () => {
    closeConfirmLeave();
    leave();
  });
  $("ending-close").addEventListener("click", leave);
  for (const [id, fromFolder] of [["pick", false], ["pick-folder", true]]) {
    $(id).addEventListener("change", (event) => {
      const files = Array.from(event.target.files || []);
      event.target.value = "";
      choseFiles(files, fromFolder);
    });
  }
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
  $("stream-retry").addEventListener("click", () => {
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
    if (app.popoverOpen || app.subtitleMenuOpen || app.trayOpen) {
      cancelVideoClick();
      setTrayOpen(false);
      setPopoverOpen(false);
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
      const act = togglePlay();
      app.clickUndo = act ? { act, at: now() } : null;
    }, DBLCLICK_MS);
  });
  $("video").addEventListener("dblclick", () => {
    if (app.lastVideoPointerType === "touch") return;
    cancelVideoClick();
    noteActivity();
    undoLastVideoClick();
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
    if (!live(app.view)) {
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

  $("react-btn").addEventListener("click", () => {
    noteActivity();
    if (app.subtitleMenuOpen) setSubtitleMenuOpen(false);
    if (app.popoverOpen) setPopoverOpen(false);
    setTrayOpen(!app.trayOpen);
  });
  $("talk-invite").addEventListener("click", () => {
    noteActivity();
    openTalk();
  });
  $("talk-form").addEventListener("submit", (event) => {
    event.preventDefault();
    noteActivity();
    if (!say($("talk-input"))) return;
    trimSaying();
    setTrayOpen(false);
  });
  $("chat-form").addEventListener("submit", (event) => {
    event.preventDefault();
    noteActivity();
    if (!say($("chat-input"))) return;
    trimField($("chat-input"), $("chat-left"));
    chat.toEnd();
  });
  $("chat-input").addEventListener("input", () => {
    noteActivity();
    trimField($("chat-input"), $("chat-left"));
  });
  $("tab-room").addEventListener("click", () => setChatTab(false));
  $("tab-chat").addEventListener("click", () => setChatTab(true));
  $("sayings-btn").addEventListener("click", () => {
    noteActivity();
    setQuiet(!app.quiet);
  });
  $("talk-input").addEventListener("input", () => {
    noteActivity();
    trimSaying();
  });
  $("presence-btn").addEventListener("click", () => {
    noteActivity();
    setTrayOpen(false);
    if (app.subtitleMenuOpen) setSubtitleMenuOpen(false);
    setPopoverOpen(!app.popoverOpen);
  });
  $("subtitles-btn").addEventListener("click", () => {
    noteActivity();
    setTrayOpen(false);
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
  $("popover-close").addEventListener("click", () => setPopoverOpen(false));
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
    } else if ((event.key === "c" || event.key === "C") && !event.shiftKey) {
      if (isTextLike || !app.view?.can_talk) return;
      event.preventDefault();
      if (event.repeat) return;
      noteActivity();
      openTalk();
    } else if (/^[1-6]$/.test(event.key)) {
      if (isTextLike || event.repeat) return;
      react(FACES[Number(event.key) - 1][0]);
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
    } else if (event.key === "Escape" && (app.popoverOpen || app.subtitleMenuOpen || app.trayOpen)) {
      setTrayOpen(false);
      setPopoverOpen(false);
      setSubtitleMenuOpen(false);
    }
  });

  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      if (app.role === "host" && hostStream.active()) {
        app.hostHidden = true;
        render(true);
      }
      return;
    }
    resumeConnection();
  });

  window.addEventListener("online", resumeConnection);

  window.addEventListener("pagehide", () => {
    if (app.role === "host") {
      sittings.keep(now());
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
    if (remembered()?.code === fragment) {
      showConnecting();
      join(fragment);
    } else {
      askInvite(fragment, "");
    }
    return;
  }
  const savedHost = loadSavedHost();
  if (savedHost && savedHost.secret) {
    createRoom(savedHost);
    return;
  }
  const saved = remembered();
  if (saved && saved.code) {
    showConnecting();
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
