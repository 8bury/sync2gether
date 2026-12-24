const HAVE_FUTURE_DATA = 3;
const START_LEAD_MS = 45;
const START_SPIN_MS = 25;
const SPIN_LIMIT_MS = 30;
const LATE_START_MS = 100;
const RETRY_START_MS = 1000;
const BUFFER_STALL_MS = 500;
const OWN_EVENT_WINDOW_MS = 500;
const MEDIA_ERR_ABORTED = 1;
const MEDIA_ERR_NETWORK = 2;
const MAX_NETWORK_RETRIES = 3;
const NETWORK_RETRY_BASE_MS = 1000;

export function now() {
  return performance.now();
}

export class Player {
  constructor(video, hooks) {
    this.video = video;
    this.hooks = hooks;
    this.generation = 0;
    this.loaded = false;
    this.lastTime = 0;
    this.stallSince = null;
    this.incompatible = null;
    this.preparing = null;
    this.prepared = null;
    this.scheduled = null;
    this.startingToken = null;
    this.timer = null;
    this.retry = null;
    this.silentWarned = false;
    this.ownPauses = [];
    this.ownPlays = [];
    this.unlockSeq = 0;
    this.sourceUrl = null;
    this.reloading = false;
    this.pendingReloadSeek = null;
    this.networkRetries = 0;
    this.networkRetryTimer = null;

    for (const name of ["canplay", "canplaythrough", "seeked"]) {
      video.addEventListener(name, () => {
        if (video.readyState >= HAVE_FUTURE_DATA) this.stallSince = null;
        this.checkPrepared();
      });
    }
    video.addEventListener("playing", () => {
      if (video.readyState >= HAVE_FUTURE_DATA) this.stallSince = null;
      this.hooks.playing?.();
      this.checkPrepared();
    });
    video.addEventListener("seeking", () => {
      this.stallSince = null;
    });
    video.addEventListener("loadedmetadata", () => this.inspect());
    video.addEventListener("pause", () => {
      if (this.preparing === null) this.stallSince = null;
      if (this.consumeOwn(this.ownPauses)) return;
      if (
        video.ended
        || video.error
        || !this.loaded
        || !video.getAttribute("src")
        || this.incompatible !== null
        || this.preparing !== null
        || this.reloading
      ) {
        return;
      }
      if (document.hidden && !this.isPictureInPicture()) return;
      this.hooks.externalPause?.();
    });
    video.addEventListener("play", () => {
      if (this.consumeOwn(this.ownPlays)) return;
      if (
        !this.loaded
        || !video.getAttribute("src")
        || this.incompatible !== null
        || this.preparing !== null
        || this.reloading
      ) {
        return;
      }
      if (document.hidden && !this.isPictureInPicture()) return;
      this.hooks.externalPlay?.();
    });
    video.addEventListener("emptied", () => {
      this.stallSince = null;
      this.lastTime = 0;
      this.ownPauses = [];
      this.ownPlays = [];
    });
    video.addEventListener("timeupdate", () => {
      const time = video.currentTime || 0;
      if (Math.abs(time - this.lastTime) > 0.01) {
        this.stallSince = null;
        this.lastTime = time;
        if (this.loaded && !video.error) this.networkRetries = 0;
      }
      this.checkAudio();
    });
    video.addEventListener("error", () => this.handleError());
  }

  isPictureInPicture() {
    return document.pictureInPictureElement === this.video
      || this.video.webkitPresentationMode === "picture-in-picture";
  }

  pruneOwn(list, current) {
    while (list.length && current - list[0] > OWN_EVENT_WINDOW_MS) {
      list.shift();
    }
  }

  consumeOwn(list) {
    this.pruneOwn(list, now());
    if (list.length) {
      list.shift();
      return true;
    }
    return false;
  }

  internalPause() {
    const video = this.video;
    if (!video.paused) {
      const current = now();
      this.pruneOwn(this.ownPauses, current);
      this.ownPauses.push(current);
    }
    video.pause();
  }

  internalPlay() {
    const video = this.video;
    let marker = null;
    if (video.paused) {
      const current = now();
      this.pruneOwn(this.ownPlays, current);
      marker = current;
      this.ownPlays.push(marker);
    }
    const promise = video.play();
    if (promise && typeof promise.then === "function") {
      return promise.catch((error) => {
        if (marker !== null && video.paused) {
          const idx = this.ownPlays.indexOf(marker);
          if (idx !== -1) this.ownPlays.splice(idx, 1);
        }
        throw error;
      });
    }
    return Promise.resolve();
  }

  cancelNetworkRetry() {
    if (this.networkRetryTimer !== null) {
      clearTimeout(this.networkRetryTimer);
      this.networkRetryTimer = null;
    }
  }

  handleError() {
    const video = this.video;
    if (!video.getAttribute("src")) return;
    const code = video.error ? video.error.code : 0;
    if (code === MEDIA_ERR_ABORTED) return;
    if (code === MEDIA_ERR_NETWORK) {
      const streaming = Boolean(this.hooks.isStreaming?.());
      if (streaming && this.networkRetries < MAX_NETWORK_RETRIES) {
        const resumeAt = Number.isFinite(video.currentTime) && video.currentTime > 0
          ? video.currentTime
          : this.lastTime;
        this.networkRetries += 1;
        this.reloading = true;
        this.loaded = false;
        this.stallSince = null;
        this.cancelSchedule();
        this.cancelNetworkRetry();
        const gen = this.generation;
        const delay = NETWORK_RETRY_BASE_MS * this.networkRetries;
        this.hooks.notice?.("Conexão do vídeo interrompida. Tentando recarregar…");
        this.networkRetryTimer = setTimeout(() => {
          this.networkRetryTimer = null;
          if (gen !== this.generation || !this.reloading) return;
          if (this.hooks.reloadStream?.(resumeAt)) return;
          if (!this.sourceUrl) {
            this.reloading = false;
            return;
          }
          this.pendingReloadSeek = resumeAt;
          this.internalPause();
          video.src = this.sourceUrl;
          video.load();
        }, delay);
        return;
      }
      this.reloading = false;
      this.pendingReloadSeek = null;
      this.fail(
        streaming
          ? "A conexão do vídeo falhou ao carregar. Tente novamente ou use sua cópia do filme."
          : "Não foi possível ler este arquivo durante a reprodução. Escolha o arquivo novamente.",
      );
      return;
    }
    this.reloading = false;
    this.pendingReloadSeek = null;
    this.fail("O navegador não conseguiu abrir este arquivo. Tente um MP4 (H.264 e AAC) ou use o app.");
  }

  load(url, generation) {
    this.cancelSchedule();
    this.cancelNetworkRetry();
    if (generation !== this.generation) {
      this.networkRetries = 0;
    }
    this.generation = generation;
    this.sourceUrl = url;
    this.loaded = false;
    this.reloading = false;
    this.pendingReloadSeek = null;
    this.stallSince = null;
    this.lastTime = 0;
    this.incompatible = null;
    this.silentWarned = false;
    this.preparing = null;
    this.prepared = null;
    this.ownPauses = [];
    this.ownPlays = [];
    this.internalPause();
    this.video.src = url;
    this.video.load();
  }

  unload(generation) {
    this.cancelSchedule();
    this.cancelNetworkRetry();
    this.generation = generation;
    this.sourceUrl = null;
    this.loaded = false;
    this.reloading = false;
    this.pendingReloadSeek = null;
    this.networkRetries = 0;
    this.stallSince = null;
    this.lastTime = 0;
    this.incompatible = null;
    this.silentWarned = false;
    this.preparing = null;
    this.prepared = null;
    this.ownPauses = [];
    this.ownPlays = [];
    this.internalPause();
    this.video.removeAttribute("src");
    this.video.load();
  }

  inspect() {
    const video = this.video;
    if (video.videoWidth === 0 && video.videoHeight === 0) {
      this.reloading = false;
      this.pendingReloadSeek = null;
      this.fail("O navegador não encontrou uma faixa de vídeo que consiga tocar neste arquivo. Use o app ou um MP4 (H.264 e AAC).");
      return;
    }
    const wasReloading = this.reloading;
    const seekTo = this.pendingReloadSeek;
    this.reloading = false;
    this.pendingReloadSeek = null;
    this.loaded = true;
    if (wasReloading) {
      if (seekTo !== null && Number.isFinite(seekTo) && seekTo > 0) {
        const target = Number.isFinite(video.duration) && video.duration > 0
          ? Math.min(seekTo, video.duration)
          : seekTo;
        try { video.currentTime = target; } catch {}
        this.lastTime = target;
      }
      if (this.hooks.shouldResume?.()) {
        this.resume();
      }
    }
    this.hooks.loaded?.();
  }

  checkAudio() {
    const video = this.video;
    if (!this.loaded || video.paused || video.currentTime < 2) return;
    const silent = (typeof video.mozHasAudio === "boolean" && !video.mozHasAudio) ||
      (typeof video.webkitAudioDecodedByteCount === "number" && video.webkitAudioDecodedByteCount === 0 &&
        (video.audioTracks === undefined || video.audioTracks.length > 0));
    if (silent && !this.silentWarned) {
      this.silentWarned = true;
      this.hooks.notice?.("O navegador não está tocando o áudio deste arquivo (AC-3 e DTS não funcionam na maioria dos navegadores). Use o app para ter som.");
    }
  }

  fail(message) {
    this.incompatible = message;
    this.loaded = false;
    this.stallSince = null;
    this.hooks.error?.(message);
  }

  bufferedUntil() {
    const { buffered, currentTime } = this.video;
    for (let i = 0; i < buffered.length; i++) {
      if (buffered.start(i) <= currentTime + 0.05 && buffered.end(i) >= currentTime) {
        return buffered.end(i);
      }
    }
    return currentTime;
  }

  isBuffering(current) {
    const video = this.video;
    const time = video.currentTime || 0;
    const wantPlayback = !video.paused || this.preparing !== null;
    if (
      !this.loaded
      || this.incompatible !== null
      || video.ended
      || !wantPlayback
      || video.seeking
      || video.readyState >= HAVE_FUTURE_DATA
    ) {
      this.stallSince = null;
      this.lastTime = time;
      return false;
    }
    if (Math.abs(time - this.lastTime) > 0.01) {
      this.lastTime = time;
      this.stallSince = null;
      return false;
    }
    if (this.stallSince === null) {
      this.stallSince = current;
      return false;
    }
    return current - this.stallSince >= BUFFER_STALL_MS;
  }

  status() {
    const video = this.video;
    const current = now();
    const duration = Number.isFinite(video.duration) ? video.duration : 0;
    return {
      generation: this.generation,
      measured_ms: current,
      position: video.currentTime || 0,
      duration,
      speed: video.playbackRate || 1,
      paused: video.paused,
      seeking: video.seeking,
      loaded: this.loaded && this.incompatible === null,
      buffering: this.isBuffering(current),
      blocked: this.incompatible !== null,
      ended: video.ended,
      buffered_until: this.bufferedUntil(),
    };
  }

  run(command) {
    const video = this.video;
    switch (command.kind) {
      case "prepare":
        this.cancelSchedule();
        this.prepared = null;
        this.preparing = command.token;
        this.stallSince = null;
        this.internalPause();
        if (Math.abs((video.playbackRate || 1) - 1) >= 0.001) {
          video.playbackRate = 1;
        }
        if (Math.abs(video.currentTime - command.position) > 0.001) {
          video.currentTime = command.position;
          this.lastTime = command.position;
        }
        queueMicrotask(() => this.checkPrepared());
        break;
      case "schedule":
        this.schedule(command.token, command.at);
        break;
      case "pause":
        if (command.paused) {
          this.cancelSchedule();
          this.stallSince = null;
          this.internalPause();
        } else {
          this.resume();
        }
        break;
      case "seek":
        this.cancelSchedule();
        this.stallSince = null;
        {
          const target = Math.max(0, command.position);
          video.currentTime = target;
          this.lastTime = target;
        }
        break;
      case "speed": {
        const speed = Math.round(command.speed * 200) / 200;
        if (Math.abs((video.playbackRate || 1) - speed) >= 0.004) {
          video.playbackRate = speed;
        }
        break;
      }
    }
  }

  resume() {
    this.unlockSeq += 1;
    const video = this.video;
    const gen = this.generation;
    const blocked = () => {
      if (gen === this.generation) this.hooks.unlock?.();
    };
    this.internalPlay().then(() => {}, (error) => {
      if (gen !== this.generation) return;
      if (!error || error.name === "AbortError") return;
      if (error.name !== "NotAllowedError" || video.muted) {
        blocked();
        return;
      }
      video.muted = true;
      this.hooks.muted?.();
      this.internalPlay().then(() => {}, blocked);
    });
  }

  checkPrepared() {
    const video = this.video;
    if (this.preparing === null || video.seeking || video.readyState < HAVE_FUTURE_DATA) return;
    const token = this.preparing;
    this.preparing = null;
    this.prepared = token;
    this.stallSince = null;
    this.hooks.prepared?.(token);
  }

  cancelSchedule() {
    this.scheduled = null;
    this.startingToken = null;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.hooks.wakeAt?.(-1);
    this.cancelRetry();
  }

  cancelRetry() {
    const cancel = this.retry;
    this.retry = null;
    if (cancel) cancel();
  }

  schedule(token, at) {
    this.cancelSchedule();
    const current = now();
    if (this.prepared !== token || current - at > LATE_START_MS) {
      this.hooks.missed?.(token);
      return;
    }
    this.scheduled = { token, at: at - START_LEAD_MS };
    const wait = Math.max(0, at - START_LEAD_MS - current - START_SPIN_MS);
    if (wait > 0) {
      this.hooks.wakeAt?.(wait);
    }
    this.armScheduleTimer();
  }

  armScheduleTimer() {
    const pending = this.scheduled;
    if (!pending) return;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    const left = pending.at - now();
    if (left <= START_SPIN_MS) {
      this.fireScheduled();
      return;
    }
    const wait = left - START_SPIN_MS;
    this.timer = setTimeout(() => {
      this.timer = null;
      this.pollSchedule();
    }, wait);
  }

  pollSchedule() {
    const pending = this.scheduled;
    if (!pending) return;
    const left = pending.at - now();
    if (left <= START_SPIN_MS) {
      this.fireScheduled();
    } else if (this.timer === null) {
      this.armScheduleTimer();
    }
  }

  fireScheduled() {
    const pending = this.scheduled;
    if (!pending) return;
    const { token, at } = pending;
    this.scheduled = null;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.hooks.wakeAt?.(-1);
    const spinLimit = now() + SPIN_LIMIT_MS;
    while (now() < at && now() < spinLimit) {}
    this.start(token, false);
  }

  start(token, retried) {
    this.unlockSeq += 1;
    const video = this.video;
    const gen = this.generation;
    this.startingToken = token;
    const stale = () => gen !== this.generation || this.startingToken !== token;
    this.internalPlay().then(
      () => {
        if (stale()) return;
        this.startingToken = null;
        this.hooks.started?.(token, now());
      },
      (error) => {
        if (stale()) return;
        if (error && error.name === "AbortError") {
          if (retried) {
            this.blocked(token);
            return;
          }
          this.retryStart(token);
          return;
        }
        if (error && error.name === "NotAllowedError" && !video.muted) {
          video.muted = true;
          this.internalPlay().then(
            () => {
              if (stale()) return;
              this.startingToken = null;
              this.hooks.muted?.();
              this.hooks.started?.(token, now());
            },
            () => {
              if (!stale()) this.blocked(token);
            },
          );
          return;
        }
        this.blocked(token);
      },
    );
  }

  retryStart(token) {
    this.cancelRetry();
    const video = this.video;
    const gen = this.generation;
    let timer = setTimeout(() => {
      timer = null;
      this.cancelRetry();
      if (gen === this.generation && this.startingToken === token) {
        this.blocked(token);
      }
    }, RETRY_START_MS);
    const onCanPlay = () => {
      this.cancelRetry();
      if (gen === this.generation && this.startingToken === token) {
        this.start(token, true);
      }
    };
    this.retry = () => {
      video.removeEventListener("canplay", onCanPlay);
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    };
    video.addEventListener("canplay", onCanPlay);
  }

  blocked(token) {
    this.cancelRetry();
    this.startingToken = null;
    this.hooks.unlock?.();
    this.hooks.missed?.(token);
  }

  unlock() {
    const video = this.video;
    if (this.loaded && video.readyState < HAVE_FUTURE_DATA) return Promise.resolve();
    const wasPaused = video.paused;
    if (!wasPaused) return Promise.resolve();
    const gen = this.generation;
    const seq = ++this.unlockSeq;
    return this.internalPlay().then(() => {
      if (wasPaused && gen === this.generation && seq === this.unlockSeq) {
        this.internalPause();
      }
    }, () => {});
  }
}
