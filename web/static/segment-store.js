const ROOT = "sync2gether-stream";
const LOCK_PREFIX = "sync2gether-stream-cache:";
const DISK_SHARE = 0.8;

function memoryBudget() {
  const mobile = /Mobi|Android|iPhone|iPad/.test(navigator.userAgent);
  const small = typeof navigator.deviceMemory === "number" && navigator.deviceMemory <= 4;
  return (mobile || small ? 128 : 256) * 1024 * 1024;
}

function diskSupported() {
  return Boolean(
    navigator.storage
    && typeof navigator.storage.getDirectory === "function"
    && navigator.locks
    && typeof FileSystemFileHandle !== "undefined"
    && "createWritable" in FileSystemFileHandle.prototype,
  );
}

function fileName(track, segment) {
  return `t${track}-s${segment}`;
}

async function rootDirectory() {
  const root = await navigator.storage.getDirectory();
  return root.getDirectoryHandle(ROOT, { create: true });
}

async function sweep(base) {
  const names = [];
  for await (const [name, handle] of base.entries()) {
    if (handle.kind === "directory") names.push(name);
  }
  for (const name of names) {
    await navigator.locks.request(LOCK_PREFIX + name, { ifAvailable: true }, async (lock) => {
      if (!lock) return;
      try { await base.removeEntry(name, { recursive: true }); } catch {}
    });
  }
}

export async function sweepStaleCaches() {
  if (!diskSupported()) return;
  try {
    await sweep(await rootDirectory());
  } catch {}
}

export class SegmentStore {
  constructor(memoryLimit) {
    this.memoryLimit = memoryLimit;
    this.memory = new Map();
    this.memoryBytes = 0;
    this.entries = new Map();
    this.pending = new Map();
    this.writes = new Set();
    this.base = null;
    this.dir = null;
    this.name = null;
    this.diskLimit = 0;
    this.diskBytes = 0;
    this.releaseLock = null;
    this.closed = false;
    this.onPageHide = () => this.close();
  }

  static memoryOnly(limit) {
    return new SegmentStore(limit);
  }

  static async open() {
    const store = new SegmentStore(memoryBudget());
    await store.openDisk();
    return store;
  }

  async openDisk() {
    if (!diskSupported()) return;
    try {
      const name = `session-${Date.now().toString(36)}-${crypto.getRandomValues(new Uint32Array(1))[0].toString(36)}`;
      await new Promise((granted, refused) => {
        navigator.locks.request(LOCK_PREFIX + name, () => {
          granted();
          return new Promise((release) => { this.releaseLock = release; });
        }).catch(refused);
      });
      const base = await rootDirectory();
      await sweep(base);
      const dir = await base.getDirectoryHandle(name, { create: true });
      let free = 0;
      try {
        const estimate = await navigator.storage.estimate();
        free = Math.max(0, (estimate.quota || 0) - (estimate.usage || 0));
      } catch {}
      if (this.closed) {
        try { await base.removeEntry(name, { recursive: true }); } catch {}
        this.unlock();
        return;
      }
      this.base = base;
      this.dir = dir;
      this.name = name;
      this.diskLimit = Math.floor(free * DISK_SHARE);
      window.addEventListener("pagehide", this.onPageHide);
    } catch {
      this.unlock();
      this.base = null;
      this.dir = null;
      this.diskLimit = 0;
    }
  }

  onDisk() {
    return Boolean(this.dir);
  }

  budget() {
    return this.diskLimit + this.memoryLimit;
  }

  has(track, segment) {
    return this.entries.has(fileName(track, segment));
  }

  put(track, segment, bytes) {
    if (this.closed) return Promise.resolve();
    const key = fileName(track, segment);
    this.discard(key);
    this.pending.set(key, bytes);
    const job = this.write(key, bytes).finally(() => {
      this.writes.delete(job);
      if (this.pending.get(key) === bytes) this.pending.delete(key);
    });
    this.writes.add(job);
    return job;
  }

  async write(key, bytes) {
    const size = bytes.byteLength;
    if (this.dir && this.diskBytes + size <= this.diskLimit) {
      const dir = this.dir;
      try {
        const handle = await dir.getFileHandle(key, { create: true });
        const writable = await handle.createWritable();
        await writable.write(bytes);
        await writable.close();
        if (this.closed || this.dir !== dir || this.pending.get(key) !== bytes) {
          try { await dir.removeEntry(key); } catch {}
          return;
        }
        this.entries.set(key, { disk: true, size });
        this.diskBytes += size;
        return;
      } catch {
        this.diskLimit = this.diskBytes;
        try { await dir.removeEntry(key); } catch {}
      }
    }
    if (this.closed || this.pending.get(key) !== bytes) return;
    this.memory.set(key, bytes);
    this.memoryBytes += size;
    this.entries.set(key, { disk: false, size });
  }

  async get(track, segment) {
    const key = fileName(track, segment);
    const pending = this.pending.get(key);
    if (pending) return pending;
    const entry = this.entries.get(key);
    if (!entry || this.closed) return null;
    if (!entry.disk) return this.memory.get(key) || null;
    try {
      const handle = await this.dir.getFileHandle(key);
      const file = await handle.getFile();
      return new Uint8Array(await file.arrayBuffer());
    } catch {
      this.discard(key);
      return null;
    }
  }

  delete(track, segment) {
    this.discard(fileName(track, segment));
  }

  dropTrack(track) {
    const prefix = `t${track}-`;
    for (const key of [...this.entries.keys(), ...this.pending.keys()]) {
      if (key.startsWith(prefix)) this.discard(key);
    }
  }

  discard(key) {
    this.pending.delete(key);
    const entry = this.entries.get(key);
    if (!entry) return;
    this.entries.delete(key);
    if (entry.disk) {
      this.diskBytes -= entry.size;
      const dir = this.dir;
      if (dir) dir.removeEntry(key).catch(() => {});
    } else {
      this.memory.delete(key);
      this.memoryBytes -= entry.size;
    }
  }

  unlock() {
    if (this.releaseLock) {
      this.releaseLock();
      this.releaseLock = null;
    }
  }

  async close() {
    if (this.closed) return;
    this.closed = true;
    window.removeEventListener("pagehide", this.onPageHide);
    this.memory.clear();
    this.pending.clear();
    this.entries.clear();
    this.memoryBytes = 0;
    this.diskBytes = 0;
    const { base, name } = this;
    this.dir = null;
    this.base = null;
    if (base && name) {
      await Promise.allSettled([...this.writes]);
      try { await base.removeEntry(name, { recursive: true }); } catch {}
    }
    this.unlock();
  }
}
