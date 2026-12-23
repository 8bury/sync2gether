import { mediaTitle } from "./ui.js";

const VIDEO_EXT = /\.(mp4|m4v|mkv|webm|mov|avi|wmv|flv|ts|m2ts|ogv|mpg|mpeg|vob|3gp)$/i;

const $ = (id) => document.getElementById(id);

function baseName(name) {
  return String(name || "").split(/[\\/]/).pop() || "";
}

function norm(value) {
  return String(value || "").trim().toLowerCase();
}

export function supportsFolderPicker() {
  if (typeof document === "undefined") return false;
  const input = document.createElement("input");
  if (!("webkitdirectory" in input)) return false;
  const ua = typeof navigator !== "undefined" ? String(navigator.userAgent || "") : "";
  const platform = typeof navigator !== "undefined" ? String(navigator.platform || "") : "";
  const touchPoints = typeof navigator !== "undefined" ? Number(navigator.maxTouchPoints) || 0 : 0;
  const isIos = /iPhone|iPad|iPod/.test(ua) || (platform === "MacIntel" && touchPoints > 1);
  return !isIos;
}

export function filterVideoFiles(fileList, fromFolder) {
  const all = Array.from(fileList || []).filter((file) => file && typeof file.size === "number");
  if (!fromFolder) return all;
  const videos = all.filter((file) => {
    const name = baseName(file.name);
    if (!name || name.startsWith(".")) return false;
    return VIDEO_EXT.test(name) || String(file.type || "").startsWith("video/");
  });
  return videos.length ? videos : all.filter((file) => file.size > 0);
}

export function matchTrackPreference(tracks, pref) {
  if (!pref || !Array.isArray(tracks) || tracks.length === 0) return null;
  const wantLang = norm(pref.language);
  const wantTitle = norm(pref.title);
  if (wantLang && wantTitle) {
    const both = tracks.find((t) => norm(t.language) === wantLang && norm(t.title) === wantTitle);
    if (both) return both.index;
  }
  if (wantTitle) {
    const byTitle = tracks.find((t) => norm(t.title) === wantTitle);
    if (byTitle) return byTitle.index;
  }
  if (wantLang) {
    const byLang = tracks.find((t) => norm(t.language) === wantLang);
    if (byLang) return byLang.index;
  }
  return null;
}

function copyChip(row, { streamLive, hasLocalFiles, hashingCurrent }) {
  if (streamLive && row.current) {
    return { text: "Via streaming", tone: "ok" };
  }
  if (row.copy === "ready") {
    return { text: "Pronto", tone: "ok" };
  }
  if (row.copy === "candidate") {
    return { text: hashingCurrent ? "Conferindo…" : "Na fila", tone: "muted" };
  }
  if (row.copy === "different") {
    return { text: "Diferente", tone: "warning" };
  }
  if (row.copy === "missing" && (!streamLive || hasLocalFiles)) {
    return { text: "Falta arquivo", tone: row.current ? "warning" : "muted" };
  }
  return null;
}

function buildRowsFragment(rows, { streamLive, watching, hasLocalFiles, hashingActive }) {
  const frag = document.createDocumentFragment();
  rows.forEach((row, index) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "episode-row" + (row.current ? " is-current" : "");
    btn.dataset.episodeId = String(row.id);
    if (row.current) {
      btn.setAttribute("aria-current", "true");
    }

    const num = document.createElement("span");
    num.className = "episode-num mono";
    num.textContent = String(index + 1);
    btn.appendChild(num);

    const title = document.createElement("span");
    title.className = "episode-name";
    const clean = mediaTitle(row.name);
    title.textContent = clean;
    title.title = clean;
    btn.appendChild(title);

    const meta = document.createElement("span");
    meta.className = "episode-meta";

    if (row.current) {
      const badge = document.createElement("span");
      badge.className = "episode-badge is-current";
      badge.textContent = watching ? "Assistindo" : "Atual";
      meta.appendChild(badge);
    }

    const chip = copyChip(row, {
      streamLive,
      hasLocalFiles,
      hashingCurrent: Boolean(hashingActive && row.copy === "candidate" && row.current),
    });
    if (chip) {
      const status = document.createElement("span");
      status.className = `episode-copy is-${chip.tone}`;
      status.textContent = chip.text;
      meta.appendChild(status);
    }

    btn.appendChild(meta);
    frag.appendChild(btn);
  });
  return frag;
}

export class EpisodesController {
  constructor(hooks) {
    this.hooks = hooks;
    this.files = new Map();
    this.nextLocalId = 1;
    this.hashJob = 0;
    this.hashWorker = null;
    this.hashingLocal = null;
    this.hashingForeground = false;
    this.lastPrepareKey = "";
    this.lastPopoverKey = "";
    this.revealed = new Map();
  }

  hasFiles() {
    return this.files.size > 0;
  }

  isHashingForeground() {
    return this.hashingLocal !== null && this.hashingForeground;
  }

  reset() {
    this.cancelHash();
    this.files.clear();
    this.nextLocalId = 1;
    this.lastPrepareKey = "";
    this.lastPopoverKey = "";
    this.hideUi();
  }

  hideUi() {
    for (const id of [
      "prepare-episodes",
      "popover-episodes",
      "episode-missing",
      "episode-countdown",
      "prev-episode",
      "next-episode",
    ]) {
      const el = $(id);
      if (el) el.hidden = true;
    }
  }

  revealCurrent(listEl, currentId) {
    if (!listEl) return;
    if (listEl.offsetParent === null) {
      this.revealed.delete(listEl.id);
      return;
    }
    if (this.revealed.get(listEl.id) === currentId) return;
    const row = listEl.querySelector(".is-current");
    if (!row) return;
    this.revealed.set(listEl.id, currentId);
    listEl.scrollTop = row.offsetTop - listEl.offsetTop - (listEl.clientHeight - row.offsetHeight) / 2;
  }

  cancelHash() {
    this.hashJob += 1;
    if (this.hashWorker) {
      try { this.hashWorker.terminate(); } catch {}
      this.hashWorker = null;
    }
    const wasForeground = this.hashingForeground;
    this.hashingLocal = null;
    this.hashingForeground = false;
    if (wasForeground) {
      this.hooks.getGuest()?.set_media(undefined, 0, undefined);
      this.hooks.onHashingUi?.(false, "", 0);
    }
  }

  findExisting(file) {
    const name = baseName(file.name);
    const size = Number(file.size);
    const modified = Number(file.lastModified);
    for (const entry of this.files.values()) {
      if (
        entry.name === name
        && entry.bytes === size
        && Number(entry.file.lastModified) === modified
      ) {
        return entry;
      }
    }
    return null;
  }

  setFiles(fileList, { append = false, fromFolder = false } = {}) {
    const guest = this.hooks.getGuest();
    if (!guest) return 0;
    const picked = filterVideoFiles(fileList, fromFolder);
    if (!picked.length) return 0;
    if (!append) {
      this.cancelHash();
      this.files.clear();
    }
    for (const file of picked) {
      const existing = append ? this.findExisting(file) : null;
      if (existing) {
        existing.file = file;
        existing.failed = false;
        if (!existing.hash) {
          const cached = this.hooks.lookupCachedHash?.(file);
          if (cached) existing.hash = cached.hash;
        }
        continue;
      }
      const local = this.nextLocalId++;
      const cached = this.hooks.lookupCachedHash?.(file);
      this.files.set(local, {
        local,
        file,
        name: baseName(file.name) || "arquivo",
        bytes: Number(file.size) || 0,
        hash: cached ? cached.hash : null,
        failed: false,
      });
    }
    this.syncToGuest();
    this.hooks.pump?.();
    this.pumpHashing();
    return picked.length;
  }

  addSingleFile(file, media) {
    if (!file || !this.hooks.getGuest()) return;
    const existing = this.findExisting(file);
    if (existing) {
      existing.file = file;
      existing.hash = media?.hash || existing.hash;
      existing.failed = false;
    } else {
      const local = this.nextLocalId++;
      this.files.set(local, {
        local,
        file,
        name: baseName(file.name) || "arquivo",
        bytes: Number(file.size) || 0,
        hash: media?.hash || null,
        failed: false,
      });
    }
    this.syncToGuest();
  }

  syncToGuest() {
    const guest = this.hooks.getGuest();
    if (!guest) return;
    const payload = [];
    for (const entry of this.files.values()) {
      payload.push({
        local: entry.local,
        name: entry.name,
        bytes: entry.bytes,
        hash: entry.hash || null,
      });
    }
    guest.set_local_files(JSON.stringify(payload));
  }

  activateLocal(local) {
    const guest = this.hooks.getGuest();
    if (!guest) return;
    const entry = this.files.get(local);
    if (!entry || !entry.hash) {
      guest.local_file_hashed(local, undefined);
      this.hooks.pump?.();
      return;
    }
    this.hooks.onActivateFile?.(entry.file, { hash: entry.hash, bytes: entry.bytes });
  }

  pumpHashing() {
    const guest = this.hooks.getGuest();
    if (!guest || this.files.size === 0) return;
    while (true) {
      const next = guest.next_to_hash();
      if (next === undefined || next === null) {
        if (this.hashingLocal !== null) {
          this.cancelHash();
        }
        return;
      }
      if (this.hashingLocal === next) return;
      if (this.hashingLocal !== null) {
        this.cancelHash();
      }
      const entry = this.files.get(next);
      if (!entry) {
        guest.local_file_hashed(next, undefined);
        this.hooks.pump?.();
        continue;
      }
      const cached = entry.hash
        ? { hash: entry.hash, bytes: entry.bytes }
        : this.hooks.lookupCachedHash?.(entry.file);
      if (cached) {
        entry.hash = cached.hash;
        entry.failed = false;
        guest.local_file_hashed(next, cached.hash);
        this.hooks.pump?.();
        continue;
      }
      this.startHash(entry);
      return;
    }
  }

  startHash(entry) {
    const guest = this.hooks.getGuest();
    if (!guest) return;
    const id = ++this.hashJob;
    const foreground = guest.current_awaits_hash();
    this.hashingLocal = entry.local;
    this.hashingForeground = foreground;
    if (foreground) {
      guest.set_loading(entry.name, 0, entry.bytes);
      this.hooks.onHashingUi?.(true, `Conferindo ${mediaTitle(entry.name)}…`, 0);
    }
    const worker = new Worker(new URL("./hash-worker.js", import.meta.url), { type: "module" });
    this.hashWorker = worker;
    worker.onmessage = (event) => {
      const data = event.data;
      if (data.id !== id || id !== this.hashJob) {
        worker.terminate();
        if (this.hashWorker === worker) this.hashWorker = null;
        return;
      }
      const activeGuest = this.hooks.getGuest();
      if (!activeGuest) {
        worker.terminate();
        if (this.hashWorker === worker) this.hashWorker = null;
        return;
      }
      if (data.progress !== undefined) {
        if (this.hashingForeground) {
          const pct = 100 * data.progress / Math.max(1, data.total);
          activeGuest.set_loading(entry.name, data.progress, data.total);
          this.hooks.onHashingUi?.(true, `Conferindo ${mediaTitle(entry.name)}…`, pct);
          this.hooks.pump?.();
        }
        return;
      }
      worker.terminate();
      if (this.hashWorker === worker) this.hashWorker = null;
      const wasForeground = this.hashingForeground;
      this.hashingLocal = null;
      this.hashingForeground = false;
      if (wasForeground) {
        this.hooks.onHashingUi?.(false, "", 0);
      }
      if (data.error || !data.media) {
        entry.failed = true;
        entry.hash = null;
        if (wasForeground) {
          activeGuest.set_media(undefined, 0, undefined);
        }
        activeGuest.local_file_hashed(entry.local, undefined);
      } else {
        entry.hash = data.media.hash;
        entry.failed = false;
        this.hooks.rememberFileHash?.(entry.file, data.media);
        activeGuest.local_file_hashed(entry.local, data.media.hash);
      }
      this.hooks.pump?.();
      this.pumpHashing();
    };
    worker.onerror = () => {
      worker.terminate();
      if (this.hashWorker === worker) this.hashWorker = null;
      if (id !== this.hashJob) return;
      const wasForeground = this.hashingForeground;
      this.hashingLocal = null;
      this.hashingForeground = false;
      if (wasForeground) {
        this.hooks.onHashingUi?.(false, "", 0);
      }
      entry.failed = true;
      entry.hash = null;
      const activeGuest = this.hooks.getGuest();
      if (activeGuest) {
        if (wasForeground) {
          activeGuest.set_media(undefined, 0, undefined);
        }
        activeGuest.local_file_hashed(entry.local, undefined);
        this.hooks.pump?.();
      }
      this.pumpHashing();
    };
    worker.postMessage({ id, file: entry.file, includeTable: false });
  }

  render(view, { isHost, streamLive }) {
    if (isHost || !view || !view.episodes) {
      if (this.lastPrepareKey || this.lastPopoverKey) {
        this.lastPrepareKey = "";
        this.lastPopoverKey = "";
      }
      this.hideUi();
      return;
    }

    const ep = view.episodes;
    const rows = Array.isArray(ep.rows) ? ep.rows : [];
    const hasRows = rows.length > 0;

    const prevBtn = $("prev-episode");
    const nextBtn = $("next-episode");
    if (prevBtn) {
      prevBtn.hidden = false;
      prevBtn.disabled = !view.connected || !ep.previous;
    }
    if (nextBtn) {
      nextBtn.hidden = false;
      nextBtn.disabled = !view.connected || !ep.next;
    }

    const curIndex = rows.findIndex((row) => row.current);
    const counter = curIndex >= 0
      ? `Episódio ${curIndex + 1} de ${rows.length}`
      : `${rows.length} ${rows.length === 1 ? "episódio" : "episódios"}`;

    const prepareSection = $("prepare-episodes");
    const popoverSection = $("popover-episodes");
    if (prepareSection) prepareSection.hidden = !hasRows;
    if (popoverSection) popoverSection.hidden = !hasRows;
    const prepareCounter = $("prepare-episodes-counter");
    const popoverCounter = $("popover-episodes-counter");
    if (prepareCounter) prepareCounter.textContent = counter;
    if (popoverCounter) popoverCounter.textContent = counter;

    if (hasRows) {
      const hasLocalFiles = this.files.size > 0;
      const hashingActive = this.hashingLocal !== null;
      const key = `${streamLive ? 1 : 0}|${view.watching ? 1 : 0}|${hasLocalFiles ? 1 : 0}|${hashingActive ? 1 : 0}|`
        + rows.map((r) => `${r.id}:${r.current ? 1 : 0}:${r.copy}:${r.name}`).join("\n");
      const opts = {
        streamLive,
        watching: Boolean(view.watching),
        hasLocalFiles,
        hashingActive,
      };
      if (key !== this.lastPrepareKey) {
        this.lastPrepareKey = key;
        const listEl = $("prepare-episodes-list");
        if (listEl) {
          listEl.replaceChildren(buildRowsFragment(rows, opts));
        }
      }
      if (key !== this.lastPopoverKey) {
        this.lastPopoverKey = key;
        const popListEl = $("popover-episodes-list");
        if (popListEl) {
          popListEl.replaceChildren(buildRowsFragment(rows, opts));
        }
      }
    }

    const currentId = curIndex >= 0 ? rows[curIndex].id : null;
    this.revealCurrent($("prepare-episodes-list"), currentId);
    this.revealCurrent($("popover-episodes-list"), currentId);

    const missingEl = $("episode-missing");
    const showMissing = Boolean(ep.missing && !streamLive && !view.matched && !this.isHashingForeground());
    if (missingEl) {
      missingEl.hidden = !showMissing;
      if (showMissing) {
        const missingRow = rows.find((row) => row.id === ep.missing);
        const title = missingRow ? mediaTitle(missingRow.name) : "este episódio";
        const text = missingRow?.copy === "different"
          ? `Seu arquivo tem conteúdo diferente de ${title}.`
          : `Falta seu arquivo para ${title}.`;
        $("episode-missing-text").textContent = text;
        $("missing-stream").hidden = !(view.host_web_stream && view.host_media);
      }
    }

    const countdownEl = $("episode-countdown");
    const showCountdown = ep.countdown_ms !== null
      && ep.countdown_ms !== undefined
      && Boolean(ep.next)
      && !ep.switching;
    if (countdownEl) {
      countdownEl.hidden = !showCountdown;
      if (showCountdown) {
        const secs = Math.max(0, Math.ceil(ep.countdown_ms / 1000));
        const nextRow = rows.find((row) => row.id === ep.next);
        const nextTitle = nextRow ? mediaTitle(nextRow.name) : "Próximo episódio";
        $("episode-countdown-label").textContent = `Próximo episódio em ${secs} s`;
        const titleEl = $("episode-countdown-title");
        titleEl.textContent = nextTitle;
        titleEl.title = nextTitle;
      }
    }
  }
}
