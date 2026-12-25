import { drawCircles, hostName, joined, others, stranded } from "./people.js";
import { formatTime, inRoom, lengthLabel, mediaTitle } from "./ui.js";

const $ = (id) => document.getElementById(id);
const state = (note, tone, main) => ({ note, tone, main });

export function canStart(view) {
  if (!view.matched || !view.ready) return false;
  if (view.role === "host") return true;
  return inRoom(view)
    && view.host_ready
    && view.clock_ready
    && !view.blocked
    && !view.host_blocked
    && !view.buffering
    && !view.host_buffering;
}

function hostNeeds(view, { checking, refused }) {
  if (checking || view.host_loading) return state("", "muted", "wait");
  if (!view.host_media) return state("", "muted", "film");
  if (refused) return state(refused, "warning", "film");
  return view.error ? state(view.error, "warning", "film") : null;
}

function guestNeeds(view, { checking, stream, wantStream }) {
  if (!inRoom(view)) return state("Voltando para a sala…", "busy", "wait");
  if (view.matched) return null;
  const missing = view.episodes?.rows.find((row) => row.id === view.episodes.missing);
  const offered = Boolean(view.host_web_stream && view.host_media);
  if (stream?.phase === "failed") return state(`O filme não chegou até aqui. ${stream.error || ""}`.trim(), "warning", offered ? "retry" : "copy");
  if (view.host_loading) return state(`Conferindo o filme de ${hostName(view)}…`, "busy", "wait");
  if (stream || (offered && wantStream)) return state("Abrindo o filme…", "busy", "wait");
  if (offered) return state("O filme parou de chegar.", "warning", "retry");
  if (checking || !view.host_media) return state("", "muted", "wait");
  if (missing) return state(`Você ainda não tem ${mediaTitle(missing.name)}`, "muted", "copy");
  if (view.guest_media) return state(`Esse arquivo não é igual ao de ${hostName(view)}.`, "warning", "copy");
  if (view.host_outdated) return state(`${hostName(view)} está com uma versão antiga do sync2gether e não envia o filme para cá. Peça para atualizar o app ou abra a sua cópia.`, "warning", "copy");
  return state("Escolha a sua cópia deste filme.", "muted", "copy");
}

export function readiness(view, ctx) {
  if (view.preparing || view.scheduled || view.waiting_buffer) {
    return state("Preparando…", "busy", view.starting || view.waiting_buffer ? "cancel" : "wait");
  }
  const hosting = view.role === "host";
  const needs = hosting ? hostNeeds(view, ctx) : guestNeeds(view, ctx);
  if (needs) return needs;
  if (!canStart(view)) return state("Preparando…", "busy", "wait");
  const advice = hosting ? null : ctx.stream?.advice();
  if (advice) return state(advice, "warning", "start");
  const without = stranded(view);
  if (without) return state(without, "warning", "start");
  if (hosting) return state("", "muted", "start");
  return state(ctx.stream ? "" : "Usando o seu arquivo", "muted", "start");
}

function title(view) {
  if (view.host_file_name) return mediaTitle(view.host_file_name);
  return view.role === "host" ? "Escolha o filme" : `${hostName(view)} está escolhendo o filme`;
}

function detail(view, ctx) {
  if (ctx.checking || !view.host_media) return "";
  if (view.position >= 1 && !ctx.over) return `Continua em ${formatTime(view.position)}`;
  return view.host_duration > 0 ? lengthLabel(view.host_duration) : "";
}

function whoIsHere(view, invited) {
  const names = others(view);
  if (names.length) return `${joined(names)} ${names.length > 1 ? "estão" : "está"} aqui`;
  if (view.role !== "host") return "";
  return invited ? "Convite copiado. Cole no grupo." : "Chame quem vai assistir.";
}

function outdated(view) {
  if (!view.guest_outdated) return "";
  const names = others(view);
  return `${names.length === 1 ? names[0] : "Alguém na sala"} está com uma versão antiga do sync2gether. Para receber o filme daqui, precisa atualizar o app ou recarregar a página.`;
}

const MAIN = {
  start: "Começar",
  wait: "Começar",
  cancel: "Cancelar",
  film: "Escolher o filme",
  copy: "Escolher meu arquivo",
  retry: "Tentar de novo",
};

function say(id, text) {
  const el = $(id);
  el.hidden = !text;
  if (el.textContent !== text) el.textContent = text;
}

export function renderInvite(view, { link, copied, invited }) {
  for (const id of ["copy-invite", "popover-invite"]) {
    const button = $(id);
    button.hidden = view.role !== "host";
    button.disabled = !link;
    button.dataset.link = link;
    const text = !link ? "Criando o convite…" : copied ? "Copiado" : invited && id === "copy-invite" ? "Copiar de novo" : "Copiar convite";
    if (button.textContent !== text) button.textContent = text;
  }
}

export function renderLobby(view, ctx) {
  const hosting = view.role === "host";
  const alone = others(view).length === 0;
  const ready = readiness(view, ctx);
  say("lobby-title", title(view));
  say("lobby-detail", detail(view, ctx));
  drawCircles($("lobby-people"), view, true);
  say("lobby-here", whoIsHere(view, ctx.invited));
  say("lobby-note", ready.note);
  $("lobby-note").dataset.tone = ready.tone;

  const calling = hosting && alone && !ctx.invited && ready.main !== "film";
  $("lobby-actions").classList.toggle("is-calling", calling);
  const invite = $("copy-invite");
  invite.classList.toggle("primary", calling);
  invite.classList.toggle("secondary", !calling);
  const start = $("start-watching");
  start.dataset.act = ready.main;
  start.disabled = ready.main === "wait";
  start.textContent = MAIN[ready.main];
  const quiet = calling || ready.main === "cancel";
  start.classList.toggle("primary", !quiet);
  start.classList.toggle("secondary", quiet);

  const idle = !ctx.checking && !view.preparing && !view.scheduled;
  const from = $("from-start");
  const resumed = view.position >= 1;
  from.hidden = !(hosting && idle && view.matched && ctx.resumedFrom);
  from.textContent = resumed ? "Começar do início" : `Voltar para ${formatTime(ctx.resumedFrom || 0)}`;
  from.dataset.to = String(resumed ? 0 : ctx.resumedFrom || 0);
  $("change-film").hidden = !(hosting && idle && view.host_media && ready.main !== "film");
  const receiving = Boolean(ctx.stream) || Boolean(view.host_web_stream && ctx.wantStream);
  const queue = Boolean(view.episodes?.rows.length);
  const own = $("own-file");
  own.hidden = hosting || !idle || !view.host_media || !receiving;
  own.textContent = queue ? "Usar meus arquivos" : "Já tenho este arquivo";
  $("own-folder").hidden = own.hidden || !queue || !ctx.folders;

  say("lobby-warning", ctx.notice || view.notice || (view.relay_offline ? "Sem contato com o servidor. Tentando de novo…" : outdated(view)));
  $("lobby-seen").hidden = !(hosting && alone);
  $("lobby-tab").hidden = !(hosting && view.host_media);
}
