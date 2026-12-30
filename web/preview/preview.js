import { askInvite, bindEvents, renderRoom, setAudioTracks, setChatTab, setPopoverOpen, setQuiet, setRefused, setSubtitleMenuOpen, setTrayOpen, show, showEnded, showEntry, showReaction, showRoom, showSaying, start, subtitles } from "./app.js";
import { today } from "./sittings.js";

const FILM = { hash: "a".repeat(64), bytes: 1_450_000_000 };
const person = (id, name, mood = "here") => ({ id, name, mood });
const TWO = [person(0, "Pedro"), person(1, "Ana")];
const FOUR = [...TWO, person(2, "Léo"), person(3, "Bia")];

const base = {
  role: "guest",
  code: "4821-gato-lua",
  connected: true,
  ended: false,
  peer: "Pedro",
  people: TWO,
  me: 1,
  error: null,
  notice: null,
  clock_ready: true,
  rtt_ms: 28,
  host_media: FILM,
  host_file_name: "Aurora.mkv",
  host_duration: 6720,
  host_ready: true,
  host_web_stream: true,
  guest_media: FILM,
  guest_file_name: "Aurora.mkv",
  matched: true,
  paused: false,
  paused_by: null,
  paused_name: null,
  playing: true,
  position: 1454,
  buffered_until: 2480,
  loaded: true,
  watching: true,
  ready: true,
  drift_ms: 14,
  generation: 1,
};
const waiting = { paused: true, playing: false, watching: false, position: 0, drift_ms: null };
const host = { ...base, role: "host", me: 0, peer: "Ana", people: TWO };
const alone = { ...host, peer: null, people: [person(0, "Pedro")], connected: false };
const stuck = { paused: true, playing: false, waiting_buffer: true };
const EPISODES = ["Piloto", "Sinais", "A travessia", "Horizonte"].map((name, i) => ({ id: i + 1, name: `Aurora E${i + 1} ${name}.mkv`, bytes: 1, current: i === 1, copy: "missing" }));
const queue = { current: 2, next: 3, previous: 1, missing: null, countdown_ms: null, switching: false, rows: EPISODES };

const ROOMS = {
  "host-empty": { ...alone, ...waiting, host_media: null, host_file_name: null, host_duration: 0, matched: false, ready: false },
  "host-waiting": { ...alone, ...waiting },
  "host-ready": { ...host, ...waiting, people: FOUR },
  "host-resuming": { ...host, ...waiting, position: 4360 },
  "host-refused": { ...alone, ...waiting, host_ready: false, matched: false, ready: false },
  "guest-choosing": { ...base, ...waiting, host_media: null, host_file_name: null, matched: false, ready: false },
  "guest-ready": { ...base, ...waiting },
  "guest-own": { ...base, ...waiting, host_web_stream: false, guest_media: null, matched: false, ready: false },
  "guest-different": { ...base, ...waiting, host_web_stream: false, guest_media: { ...FILM, bytes: 1 }, matched: false, ready: false },
  player: { ...base, people: FOUR },
  panel: { ...base, people: [...FOUR.slice(0, 3), person(3, "Bia", "behind")] },
  "host-panel": { ...host, people: FOUR },
  paused: { ...base, people: FOUR, paused: true, playing: false, paused_by: "Guest", paused_name: "Léo" },
  awaited: { ...base, ...stuck, people: [person(0, "Pedro"), person(1, "Ana"), person(2, "Léo", "awaited")] },
  loading: { ...base, ...stuck, buffering: true },
  reconnecting: { ...base, connected: false, paused: true, playing: false },
  ended: { ...host, people: FOUR, paused: true, playing: false, position: 6720 },
  "guest-ended": { ...base, paused: true, playing: false, position: 6720 },
  episodes: { ...base, ...waiting, host_file_name: EPISODES[1].name, episodes: queue },
  countdown: { ...base, host_file_name: EPISODES[1].name, paused: true, playing: false, episodes: { ...queue, countdown_ms: 7000 } },
  reacting: { ...base, people: FOUR, can_react: true },
  "reacting-together": { ...base, people: FOUR, can_react: true },
  faces: { ...base, people: FOUR, can_react: true, can_talk: true },
  talking: { ...base, people: FOUR, can_react: true, can_talk: true },
  "talking-paused": { ...base, people: FOUR, can_react: true, can_talk: true, paused: true, playing: false, paused_by: "Guest", paused_name: "Bia" },
  conversation: { ...base, people: FOUR, can_react: true, can_talk: true },
  quiet: { ...base, people: FOUR, can_react: true, can_talk: true },
  "audio-menu": base,
  subtitles: base,
  "subtitles-menu": base,
};

const day = today();
const SITTINGS = [
  { id: 3, name: "Aurora.mkv", position: 4360, duration: 6720, day: day - 1, people: ["Ana", "Léo"] },
  { id: 2, name: "Maré Alta.mkv", position: 2110, duration: 7000, day: day - 4, people: ["Bia"] },
  { id: 1, name: "Vento Sul.mp4", position: 910, duration: 5200, day: day - 20, people: [] },
];
const VTT = "WEBVTT\n\n00:00:00.000 --> 02:00:00.000\nO mesmo filme, no mesmo segundo.\n";

const SCREENS = {
  entry: () => showEntry("", [], day),
  sittings: () => showEntry("", SITTINGS, day),
  invite: () => askInvite("4821-gato-lua", ""),
  join: () => askInvite("", ""),
  connecting: () => show("connecting"),
  "room-over": () => showEnded("Esta sala já acabou", "Peça um convite novo a quem chamou você."),
};

const MORE = {
  panel: () => setPopoverOpen(true),
  faces: () => setTrayOpen(true),
  talking: () => {
    keepReacting([[1, "scare"]]);
    keepTalking([[1, "Não vai olhar"], [2, "ela vai olhar"]], 5000);
  },
  "talking-paused": () => {
    keepReacting([[2, "laugh"]]);
    keepTalking([[3, "Pausei, fui pegar água"], [1, "Esse barco não volta"], [2, "No livro volta, mas sem ele"], [1, "LÉO"], [2, "Desculpa! Prometo ficar quieto até o fim do filme"]]);
  },
  conversation: () => {
    keepTalking([[1, "Não vai olhar"], [2, "ela vai olhar"], [3, "Pausei, fui pegar água"], [1, "Esse barco não volta"], [2, "No livro volta, mas sem ele"], [1, "LÉO"], [2, "Desculpa! Prometo ficar quieto até o fim do filme"]]);
    setPopoverOpen(true);
    setChatTab(true);
  },
  quiet: () => setQuiet(true),
  reacting: () => keepReacting([[0, "scare"], [2, "laugh"]]),
  "reacting-together": () => keepReacting(FOUR.map(({ id }) => [id, "cry"])),
  "host-panel": () => setPopoverOpen(true),
  ended: () => renderRoom(ROOMS.ended, true),
  "guest-ended": () => renderRoom(ROOMS["guest-ended"], true),
  "host-refused": () => setRefused("O navegador não toca o áudio AC-3. Abra a sala pelo app ou escolha um MP4."),
  "audio-menu": () => {
    subtitles.setEmbeddedTracks([
      { index: 0, language: "por", title: "Português", codec: "subrip", default: true },
      { index: 1, language: "eng", title: "English", codec: "ass", default: false },
    ]);
    subtitles.setEmbeddedVtt(0, "Português", VTT);
    subtitles.selectEmbedded(0);
    setAudioTracks([
      { index: 0, language: "por", title: "Dublado", codec: "ac3", channels: 6, default: true },
      { index: 1, language: "eng", title: "Original", codec: "dts", channels: 6, default: false },
    ], 0);
    setSubtitleMenuOpen(true);
  },
  subtitles: () => showSubtitle(false),
  "subtitles-menu": () => showSubtitle(true),
};

function keepReacting(felt) {
  const again = () => felt.forEach(([who, face]) => showReaction({ who, face }));
  again();
  setInterval(again, 2000);
}

function keepTalking(lines, every) {
  const again = () => lines.forEach(([who, text]) => showSaying({ who, text }));
  again();
  if (every) setInterval(again, every);
}

function showSubtitle(open) {
  subtitles.setHost("Aurora.pt-BR.srt", VTT);
  subtitles.delayMs = 500;
  const cue = document.createElement("div");
  cue.className = "preview-cue";
  cue.textContent = "O mesmo filme, no mesmo segundo.";
  document.getElementById("stage").appendChild(cue);
  setSubtitleMenuOpen(open);
}

function runPreview(scenario, theme) {
  document.documentElement.dataset.theme = theme === "light" ? "light" : "dark";
  if (SCREENS[scenario]) {
    SCREENS[scenario]();
    return;
  }
  document.getElementById("stage").classList.add("preview-backdrop");
  showRoom(ROOMS[scenario] || ROOMS.player);
  MORE[scenario]?.();
}

const asked = new URLSearchParams(location.search);
if (asked.has("preview")) {
  bindEvents();
  runPreview(asked.get("preview"), asked.get("theme"));
} else {
  start();
}
