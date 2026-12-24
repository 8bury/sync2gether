const ROOT = "sync2gether-stream";
const LOCK_PREFIX = "sync2gether-stream-cache:";
const LEGACY_PREFIX = "session-";
const NAMESPACE_PREFIX = "v1-";
const DEFAULT_NAMESPACE = "v1-default";
const META_FILE = "meta.json";
const IDB_NAME = "sync2gether-video-cache";
const IDB_VERSION = 1;
const BLOB_STORE = "blobs";
const NAMESPACE_STORE = "namespaces";
const MIN_BUDGET = 32 * 1024 * 1024;
const MOBILE_DISK_CAP = 1536 * 1024 * 1024;
const DESKTOP_DISK_CAP = 4096 * 1024 * 1024;
const MOBILE_TOTAL_CAP = 2 * 1024 * 1024 * 1024;
const DESKTOP_TOTAL_CAP = 8 * 1024 * 1024 * 1024;
const DISK_SHARE = 0.45;
const FALLBACK_DISK = 512 * 1024 * 1024;
const STALE_MS = 7 * 24 * 60 * 60 * 1000;
const RECENT_MS = 60 * 60 * 1000;
const META_THROTTLE_MS = 30000;
const QUOTA_COOLDOWN_MS = 60000;
const LOCK_MS = 1500;
const SEGMENT_KEY = /^t(\d+)-s(\d+)$/;
const CHUNK_KEY = /^c(\d+)$/;
const META_KEY = /^m-.+/;

export function isMobileDevice() {
  if (typeof navigator === "undefined") return false;
  if (/Mobi|Android|iPhone|iPad|iPod/.test(String(navigator.userAgent || ""))) return true;
  const memory = navigator.deviceMemory;
  return typeof memory === "number" && memory > 0 && memory <= 4;
}

export function memoryBudget() {
  return (isMobileDevice() ? 48 : 128) * 1024 * 1024;
}

const opfsSupported = () => (
  typeof navigator !== "undefined"
  && Boolean(navigator.storage?.getDirectory && navigator.locks)
  && typeof FileSystemFileHandle !== "undefined"
  && "createWritable" in FileSystemFileHandle.prototype
);

const idbSupported = () => typeof indexedDB !== "undefined" && indexedDB !== null;

const cleanName = (value) => String(value ?? "").replace(/[^A-Za-z0-9._-]/g, "_").slice(0, 96);
const namespaceName = (value) => {
  const clean = cleanName(value) || "default";
  return clean.startsWith(NAMESPACE_PREFIX) ? clean : `${NAMESPACE_PREFIX}${clean}`;
};
const segmentKey = (track, segment) => `t${track & 0xff}-s${segment >>> 0}`;
const chunkKey = (index) => `c${index >>> 0}`;
const metaKey = (name) => `m-${cleanName(name) || "meta"}`;
const isDataKey = (name) => SEGMENT_KEY.test(name) || CHUNK_KEY.test(name) || META_KEY.test(name);

function storageEstimate() {
  if (typeof navigator === "undefined" || typeof navigator.storage?.estimate !== "function") {
    return Promise.resolve(null);
  }
  return Promise.resolve(navigator.storage.estimate()).catch(() => null);
}

function idbRequest(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error || new Error("IndexedDB falhou."));
  });
}

function idbTransaction(tx) {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error || new Error("IndexedDB falhou."));
    tx.onabort = () => reject(tx.error || new Error("IndexedDB abortou."));
  });
}

function openDatabase() {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(IDB_NAME, IDB_VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(BLOB_STORE)) {
        db.createObjectStore(BLOB_STORE).createIndex("ns", "ns", { unique: false });
      }
      if (!db.objectStoreNames.contains(NAMESPACE_STORE)) {
        db.createObjectStore(NAMESPACE_STORE, { keyPath: "ns" });
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error || new Error("IndexedDB falhou."));
    request.onblocked = () => reject(new Error("IndexedDB bloqueado."));
  });
}

function withFreeLock(name, job) {
  if (typeof navigator === "undefined" || !navigator.locks) return Promise.resolve(job());
  return new Promise((resolve) => {
    const fail = () => resolve(false);
    try {
      navigator.locks.request(`${LOCK_PREFIX}${name}`, { ifAvailable: true }, async (lock) => {
        if (!lock) return resolve(false);
        try { resolve(await job()); } catch { resolve(false); }
      }).catch(fail);
    } catch { fail(); }
  });
}

async function rootDirectory(create) {
  const root = await navigator.storage.getDirectory();
  return root.getDirectoryHandle(ROOT, { create: Boolean(create) });
}

async function opfsNamespaces() {
  if (!opfsSupported()) return null;
  try {
    const base = await rootDirectory(false);
    const list = [];
    for await (const [name, handle] of base.entries()) {
      if (handle.kind === "directory") list.push({ name, handle });
    }
    return { base, list };
  } catch {
    return null;
  }
}

async function namespaceUsage(dir) {
  let lastUsed = 0;
  let bytes = 0;
  try {
    const file = await (await dir.getFileHandle(META_FILE)).getFile();
    const meta = JSON.parse(await file.text());
    lastUsed = Number(meta?.lastUsed) || 0;
    bytes = Number(meta?.totalBytes) || 0;
  } catch {}
  if (lastUsed && bytes) return { lastUsed, bytes };
  let newest = 0;
  let total = 0;
  try {
    for await (const [, handle] of dir.entries()) {
      if (handle.kind !== "file") continue;
      try {
        const file = await handle.getFile();
        total += file.size || 0;
        if ((file.lastModified || 0) > newest) newest = file.lastModified || 0;
      } catch {}
    }
  } catch {}
  return { lastUsed: lastUsed || newest, bytes: bytes || total };
}

const removeOpfsNamespace = async (base, name) => {
  await base.removeEntry(name, { recursive: true });
  return true;
};

const dropOpfsNamespace = (base, name) => withFreeLock(name, () => removeOpfsNamespace(base, name));

async function idbNamespaces(db) {
  try {
    const tx = db.transaction([NAMESPACE_STORE], "readonly");
    const records = await idbRequest(tx.objectStore(NAMESPACE_STORE).getAll());
    return Array.isArray(records) ? records : [];
  } catch {
    return [];
  }
}

async function dropIdbNamespace(db, ns) {
  try {
    const tx = db.transaction([BLOB_STORE, NAMESPACE_STORE], "readwrite");
    const blobs = tx.objectStore(BLOB_STORE);
    const request = blobs.index("ns").openCursor(IDBKeyRange.only(ns));
    request.onsuccess = () => {
      const cursor = request.result;
      if (!cursor) return;
      blobs.delete(cursor.primaryKey);
      cursor.continue();
    };
    tx.objectStore(NAMESPACE_STORE).delete(ns);
    await idbTransaction(tx);
    return true;
  } catch {
    return false;
  }
}

async function collectPersistentNamespaces(exclude) {
  const candidates = [];
  const opfs = await opfsNamespaces();
  if (opfs) {
    for (const item of opfs.list) {
      if (!item.name.startsWith(NAMESPACE_PREFIX) || item.name === exclude) continue;
      const usage = await namespaceUsage(item.handle);
      candidates.push({
        name: item.name,
        ...usage,
        drop: () => dropOpfsNamespace(opfs.base, item.name),
      });
    }
  }
  let db = null;
  if (idbSupported()) {
    try { db = await openDatabase(); } catch { db = null; }
  }
  if (db) {
    for (const record of await idbNamespaces(db)) {
      const name = record?.ns;
      if (!name || !String(name).startsWith(NAMESPACE_PREFIX) || name === exclude) continue;
      candidates.push({
        name,
        lastUsed: Number(record.lastUsed) || 0,
        bytes: Number(record.totalBytes) || 0,
        untracked: !Number(record.lastUsed),
        drop: () => dropIdbNamespace(db, name),
      });
    }
  }
  candidates.sort((a, b) => a.lastUsed - b.lastUsed);
  return { candidates, close: () => { try { db?.close(); } catch {} } };
}

async function namespaceCap() {
  const cap = isMobileDevice() ? MOBILE_TOTAL_CAP : DESKTOP_TOTAL_CAP;
  const estimate = await storageEstimate();
  const quota = estimate ? Number(estimate.quota) || 0 : 0;
  return quota > 0 ? Math.min(cap, Math.max(MIN_BUDGET, Math.floor(quota * 0.5))) : cap;
}

async function evictOtherNamespaces(namespace, needed) {
  let released = 0;
  const { candidates, close } = await collectPersistentNamespaces(namespace);
  try {
    for (const item of candidates) {
      if (released >= needed) break;
      if (await item.drop()) released += item.bytes;
    }
  } finally {
    close();
  }
  return released;
}

export async function purgeNamespace(namespace) {
  if (!namespace) return;
  const name = namespaceName(namespace);
  await withFreeLock(name, async () => {
    try {
      const opfs = await opfsNamespaces();
      if (opfs && opfs.list.some((item) => item.name === name)) {
        await removeOpfsNamespace(opfs.base, name);
      }
    } catch {}
    if (idbSupported()) {
      let db = null;
      try {
        db = await openDatabase();
        await dropIdbNamespace(db, name);
      } catch {} finally {
        try { db?.close(); } catch {}
      }
    }
    return true;
  });
}

export async function sweepStaleCaches() {
  try {
    const opfs = await opfsNamespaces();
    if (opfs) {
      for (const item of opfs.list) {
        if (item.name.startsWith(LEGACY_PREFIX)) await dropOpfsNamespace(opfs.base, item.name);
      }
    }
  } catch {}
  try {
    const now = Date.now();
    const cap = await namespaceCap();
    const { candidates: all, close } = await collectPersistentNamespaces(null);
    const candidates = all.filter((item) => !item.untracked);
    let total = candidates.reduce((sum, item) => sum + (item.bytes || 0), 0);
    try {
      for (const item of candidates) {
        const age = now - (item.lastUsed || 0);
        const stale = item.lastUsed > 0 && age > STALE_MS;
        const overCap = total > cap && age > RECENT_MS;
        if ((stale || overCap) && await item.drop()) {
          total = Math.max(0, total - (item.bytes || 0));
        }
      }
    } finally {
      close();
    }
  } catch {}
}

export class SegmentStore {
  constructor(memoryLimit) {
    this.memoryLimit = Math.max(1, Number(memoryLimit) || memoryBudget());
    this.memory = new Map();
    this.memoryBytes = 0;
    this.entries = new Map();
    this.keyChains = new Map();
    this.writes = new Set();
    this.kind = "memory";
    this.namespace = DEFAULT_NAMESPACE;
    this.base = null;
    this.dir = null;
    this.db = null;
    this.diskLimit = 0;
    this.diskBytes = 0;
    this.lastUsed = Date.now();
    this.metaSavedAt = 0;
    this.releaseLock = null;
    this.recovering = false;
    this.quotaCooldownUntil = 0;
    this.closed = false;
    this.purging = false;
  }

  static memoryOnly(limit) {
    return new SegmentStore(limit);
  }

  static async open(namespace) {
    const store = new SegmentStore(memoryBudget());
    store.namespace = namespaceName(namespace || DEFAULT_NAMESPACE);
    await store.openStorage();
    return store;
  }

  async openStorage() {
    try { navigator.storage?.persist?.().catch?.(() => {}); } catch {}
    for (const [supported, opener] of [[opfsSupported(), () => this.openOpfs()], [idbSupported(), () => this.openIdb()]]) {
      if (!supported) continue;
      try {
        if (await opener()) return;
      } catch {}
      this.resetBackend();
    }
    this.kind = "memory";
  }

  resetBackend() {
    this.kind = "memory";
    this.dir = null;
    this.base = null;
    this.db = null;
    this.diskBytes = 0;
    this.entries.clear();
    this.unlock();
  }

  async openOpfs() {
    const base = await rootDirectory(true);
    await this.acquireLock(this.namespace);
    const dir = await base.getDirectoryHandle(this.namespace, { create: true });
    if (this.closed) {
      this.unlock();
      return false;
    }
    this.base = base;
    this.dir = dir;
    this.kind = "opfs";
    await this.hydrateOpfs(dir);
    this.diskLimit = await this.computeDiskLimit(this.diskBytes);
    this.touch(true);
    return true;
  }

  async openIdb() {
    await this.acquireLock(this.namespace);
    const db = await openDatabase();
    if (this.closed) {
      this.unlock();
      try { db.close(); } catch {}
      return false;
    }
    this.db = db;
    this.kind = "idb";
    await this.hydrateIdb(db);
    this.diskLimit = await this.computeDiskLimit(this.diskBytes);
    this.touch(true);
    return true;
  }

  acquireLock(name) {
    if (typeof navigator === "undefined" || !navigator.locks) return Promise.resolve(false);
    return new Promise((resolve) => {
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(value);
      };
      const timer = setTimeout(() => finish(false), LOCK_MS);
      try {
        navigator.locks.request(`${LOCK_PREFIX}${name}`, { ifAvailable: true, mode: "shared" }, (lock) => {
          if (!lock) return finish(false);
          finish(true);
          return new Promise((release) => { this.releaseLock = release; });
        }).catch(() => finish(false));
      } catch { finish(false); }
    });
  }

  async hydrateOpfs(dir) {
    const found = [];
    try {
      for await (const [name, handle] of dir.entries()) {
        if (handle.kind !== "file" || !isDataKey(name)) continue;
        let size = 0;
        try { size = (await handle.getFile()).size || 0; } catch {}
        if (size > 0) found.push([name, size]);
      }
    } catch {}
    for (const [name, size] of found) this.setEntry(name, "opfs", size);
  }

  async hydrateIdb(db) {
    let record = null;
    try {
      const tx = db.transaction([NAMESPACE_STORE], "readonly");
      record = await idbRequest(tx.objectStore(NAMESPACE_STORE).get(this.namespace));
    } catch {}
    if (Number(record?.lastUsed)) this.lastUsed = Number(record.lastUsed);
    if (record?.entries && typeof record.entries === "object") {
      for (const [key, size] of Object.entries(record.entries)) {
        const bytes = Number(size) || 0;
        if (bytes > 0 && isDataKey(key)) this.setEntry(key, "idb", bytes);
      }
      return;
    }
    const found = [];
    try {
      const tx = db.transaction([BLOB_STORE], "readonly");
      const index = tx.objectStore(BLOB_STORE).index("ns");
      const prefix = `${this.namespace}/`;
      await new Promise((resolve) => {
        const request = typeof index.openKeyCursor === "function"
          ? index.openKeyCursor(IDBKeyRange.only(this.namespace))
          : index.openCursor(IDBKeyRange.only(this.namespace));
        request.onerror = () => resolve();
        request.onsuccess = () => {
          const cursor = request.result;
          if (!cursor) return resolve();
          const primary = String(cursor.primaryKey || "");
          if (primary.startsWith(prefix)) {
            const key = primary.slice(prefix.length);
            const size = Number(cursor.value?.size) > 0 ? Number(cursor.value.size) : 1;
            if (isDataKey(key)) found.push([key, size]);
          }
          cursor.continue();
        };
      });
    } catch {}
    for (const [key, size] of found) this.setEntry(key, "idb", size);
  }

  idbEntriesSnapshot() {
    const map = {};
    for (const [key, entry] of this.entries) {
      if (entry.backend === "idb" && entry.size > 0) map[key] = entry.size;
    }
    return map;
  }

  async computeDiskLimit(existing) {
    const cap = isMobileDevice() ? MOBILE_DISK_CAP : DESKTOP_DISK_CAP;
    const estimate = await storageEstimate();
    const quota = Number(estimate?.quota) || 0;
    const usage = Number(estimate?.usage) || 0;
    const free = quota > 0 ? Math.max(0, quota - usage) : 0;
    const share = Math.floor(free * DISK_SHARE);
    const base = share > 0 ? Math.min(cap, share) : FALLBACK_DISK;
    return Math.max(MIN_BUDGET, base + Math.max(0, Number(existing) || 0));
  }

  backend() { return this.kind; }
  onDisk() { return this.kind !== "memory"; }
  budget() {
    const limit = this.onDisk() ? this.diskLimit : this.memoryLimit;
    return Math.max(MIN_BUDGET, Math.max(0, Number(limit) || 0));
  }
  has(track, segment) { return this.entries.has(segmentKey(track, segment)); }

  run(key, job) {
    const previous = this.keyChains.get(key) || Promise.resolve();
    const next = previous.then(job, job);
    const tail = next.then(() => {}, () => {});
    this.keyChains.set(key, tail);
    tail.then(() => { if (this.keyChains.get(key) === tail) this.keyChains.delete(key); });
    return next;
  }

  put(track, segment, bytes) { return this.write(segmentKey(track, segment), bytes); }
  get(track, segment) { return this.read(segmentKey(track, segment)); }
  delete(track, segment) { return this.remove(segmentKey(track, segment)); }
  putChunk(index, bytes) { return this.write(chunkKey(index), bytes); }
  getChunk(index) { return this.read(chunkKey(index)); }
  deleteChunk(index) { return this.remove(chunkKey(index)); }
  putMeta(name, bytes) { return this.write(metaKey(name), bytes); }
  getMeta(name) { return this.read(metaKey(name)); }

  write(key, bytes) {
    const size = bytes && Number(bytes.byteLength);
    if (this.closed || !size) return Promise.resolve(false);
    const job = this.run(key, () => this.writeNow(key, bytes, size));
    const tracked = job.then(() => {}, () => {});
    this.writes.add(tracked);
    tracked.then(() => this.writes.delete(tracked));
    return job.catch(() => false);
  }

  async writeNow(key, bytes, size) {
    if (this.kind === "opfs" && this.dir) {
      return this.writeDisk(key, bytes, size, () => this.dir && this.storeOpfs(this.dir, key, bytes, size));
    }
    if (this.kind === "idb" && this.db) {
      return this.writeDisk(key, bytes, size, () => this.db && this.storeIdb(this.db, key, bytes, size));
    }
    return this.writeMemory(key, bytes, size);
  }

  async writeDisk(key, bytes, size, tryStore) {
    if (this.diskBytes + size <= this.diskLimit) {
      try { if (await tryStore()) return true; } catch {}
    }
    if (this.closed) return false;
    if (await this.recoverQuota(size)) {
      try { if (await tryStore()) return true; } catch {}
    }
    return this.writeMemory(key, bytes, size);
  }

  async storeOpfs(dir, key, bytes, size) {
    if (this.closed) return false;
    const handle = await dir.getFileHandle(key, { create: true });
    const writable = await handle.createWritable();
    try {
      await writable.write(bytes);
      await writable.close();
    } catch (error) {
      try { await writable.abort(); } catch {}
      try { await dir.removeEntry(key); } catch {}
      throw error;
    }
    if (this.purging || (this.dir !== null && this.dir !== dir)) {
      try { await dir.removeEntry(key); } catch {}
      return false;
    }
    if (this.closed) return true;
    this.setEntry(key, "opfs", size);
    this.touch();
    return true;
  }

  async storeIdb(db, key, bytes, size) {
    if (this.purging) return false;
    const previous = this.entries.get(key);
    const previousDisk = previous && previous.backend !== "memory" ? previous.size : 0;
    const totalBytes = Math.max(0, this.diskBytes - previousDisk) + size;
    const entries = this.idbEntriesSnapshot();
    entries[key] = size;
    const payload = bytes instanceof Uint8Array
      && bytes.byteOffset === 0
      && bytes.byteLength === bytes.buffer.byteLength
      ? bytes
      : new Uint8Array(bytes);
    const tx = db.transaction([BLOB_STORE, NAMESPACE_STORE], "readwrite");
    tx.objectStore(BLOB_STORE).put({ ns: this.namespace, key, bytes: payload, size, ts: Date.now() }, `${this.namespace}/${key}`);
    tx.objectStore(NAMESPACE_STORE).put({ ns: this.namespace, lastUsed: Date.now(), totalBytes, entries });
    await idbTransaction(tx);
    if (this.closed) return true;
    this.setEntry(key, "idb", size);
    this.touch();
    return true;
  }

  writeMemory(key, bytes, size) {
    if (this.closed) return false;
    for (const [k, v] of [...this.memory]) {
      if (this.memoryBytes + size <= this.memoryLimit || this.memoryBytes <= 0) break;
      this.memory.delete(k);
      const entry = this.entries.get(k);
      this.memoryBytes = Math.max(0, this.memoryBytes - (entry ? entry.size : v.byteLength || 0));
      if (entry?.backend === "memory") this.entries.delete(k);
    }
    if (this.entries.has(key)) this.dropEntry(key);
    this.entries.set(key, { backend: "memory", size });
    this.memory.set(key, bytes);
    this.memoryBytes += size;
    this.touch();
    return true;
  }

  async recoverQuota(needed) {
    const now = Date.now();
    if (this.recovering || now < this.quotaCooldownUntil) return false;
    this.recovering = true;
    try {
      let released = 0;
      try { released = await evictOtherNamespaces(this.namespace, Math.max(1, Math.ceil(needed * 1.25))); } catch {}
      const reserve = Math.ceil(needed * 0.25);
      this.diskLimit = released > 0
        ? Math.max(MIN_BUDGET, this.diskBytes + Math.max(0, released - reserve))
        : Math.max(MIN_BUDGET, Math.floor(this.diskBytes * 0.85));
      this.quotaCooldownUntil = now + QUOTA_COOLDOWN_MS;
      return released > 0;
    } finally {
      this.recovering = false;
    }
  }

  read(key) {
    if (this.closed) return Promise.resolve(null);
    return this.run(key, () => this.readNow(key)).catch(() => null);
  }

  async readNow(key) {
    if (this.closed) return null;
    const entry = this.entries.get(key);
    if (!entry) return null;
    if (entry.backend === "memory") {
      const value = this.memory.get(key);
      if (!value) { this.dropEntry(key); return null; }
      this.memory.delete(key);
      this.memory.set(key, value);
      return value;
    }
    if (entry.backend === "opfs") {
      if (!this.dir) return null;
      try {
        const file = await (await this.dir.getFileHandle(key)).getFile();
        return new Uint8Array(await file.arrayBuffer());
      } catch {
        this.dropEntry(key);
        return null;
      }
    }
    try {
      if (!this.db) return null;
      const tx = this.db.transaction([BLOB_STORE], "readonly");
      const record = await idbRequest(tx.objectStore(BLOB_STORE).get(`${this.namespace}/${key}`));
      if (!record?.bytes) { this.dropEntry(key); return null; }
      return record.bytes instanceof Uint8Array ? record.bytes : new Uint8Array(record.bytes);
    } catch {
      return null;
    }
  }

  remove(key) {
    if (this.closed) {
      this.dropEntry(key);
      return Promise.resolve();
    }
    return this.run(key, () => this.removeNow(key)).then(() => {}, () => {});
  }

  async removeNow(key) {
    if (this.entries.has(key)) this.dropEntry(key);
    if (this.closed) return;
    if (this.kind === "opfs" && this.dir) {
      try { await this.dir.removeEntry(key); } catch {}
    } else if (this.kind === "idb" && this.db) {
      try {
        const tx = this.db.transaction([BLOB_STORE, NAMESPACE_STORE], "readwrite");
        tx.objectStore(BLOB_STORE).delete(`${this.namespace}/${key}`);
        tx.objectStore(NAMESPACE_STORE).put({
          ns: this.namespace,
          lastUsed: this.lastUsed,
          totalBytes: this.diskBytes,
          entries: this.idbEntriesSnapshot(),
        });
        await idbTransaction(tx);
      } catch {}
    }
  }

  dropTrack(track) {
    const prefix = `t${track & 0xff}-`;
    for (const key of [...this.entries.keys()]) {
      if (key.startsWith(prefix)) this.remove(key);
    }
  }

  listTrackSegments(track) {
    const wanted = track & 0xff;
    const out = [];
    for (const [key, entry] of this.entries) {
      const match = SEGMENT_KEY.exec(key);
      if (match && Number(match[1]) === wanted) out.push({ segment: Number(match[2]), size: entry.size });
    }
    return out.sort((a, b) => a.segment - b.segment);
  }

  listChunks() {
    const out = [];
    for (const [key, entry] of this.entries) {
      const match = CHUNK_KEY.exec(key);
      if (match) out.push({ index: Number(match[1]), size: entry.size });
    }
    return out.sort((a, b) => a.index - b.index);
  }

  setEntry(key, backend, size) {
    if (this.entries.has(key)) this.dropEntry(key);
    this.entries.set(key, { backend, size });
    if (backend === "memory") this.memoryBytes += size;
    else this.diskBytes += size;
  }

  dropEntry(key) {
    const entry = this.entries.get(key);
    if (!entry) return false;
    this.entries.delete(key);
    if (entry.backend === "memory") {
      const had = this.memory.delete(key);
      this.memoryBytes = Math.max(0, this.memoryBytes - (had ? entry.size : 0));
    } else {
      this.diskBytes = Math.max(0, this.diskBytes - entry.size);
    }
    return true;
  }

  touch(force) {
    this.lastUsed = Date.now();
    if (this.kind === "memory") return;
    if (!force && this.lastUsed - this.metaSavedAt < META_THROTTLE_MS) return;
    this.metaSavedAt = this.lastUsed;
    this.saveMeta();
  }

  async saveMeta() {
    if (this.kind === "opfs" && this.dir) {
      try {
        const writable = await (await this.dir.getFileHandle(META_FILE, { create: true })).createWritable();
        await writable.write(JSON.stringify({ ns: this.namespace, lastUsed: this.lastUsed, totalBytes: this.diskBytes }));
        await writable.close();
      } catch {}
    } else if (this.kind === "idb" && this.db) {
      try {
        const tx = this.db.transaction([NAMESPACE_STORE], "readwrite");
        tx.objectStore(NAMESPACE_STORE).put({
          ns: this.namespace,
          lastUsed: this.lastUsed,
          totalBytes: this.diskBytes,
          entries: this.idbEntriesSnapshot(),
        });
        await idbTransaction(tx);
      } catch {}
    }
  }

  unlock() {
    const release = this.releaseLock;
    this.releaseLock = null;
    if (release) { try { release(); } catch {} }
  }

  clearState() {
    this.memory.clear();
    this.memoryBytes = 0;
    this.entries.clear();
    this.diskBytes = 0;
    this.keyChains.clear();
    this.writes.clear();
    this.dir = null;
    this.base = null;
  }

  async close() {
    if (this.closed) return;
    this.closed = true;
    await Promise.allSettled([...this.writes, ...this.keyChains.values()]);
    await this.saveMeta();
    this.clearState();
    if (this.db) { try { this.db.close(); } catch {} this.db = null; }
    this.unlock();
  }

  async purge() {
    if (this.closed) return;
    this.closed = true;
    this.purging = true;
    await Promise.allSettled([...this.writes, ...this.keyChains.values()]);
    const { kind, base, db, namespace } = this;
    this.clearState();
    this.db = null;
    this.unlock();
    await withFreeLock(namespace, async () => {
      if (kind === "opfs" && base) {
        try { await base.removeEntry(namespace, { recursive: true }); } catch {}
      } else if (kind === "idb" && db) {
        await dropIdbNamespace(db, namespace);
      }
      return true;
    });
    if (db) { try { db.close(); } catch {} }
  }
}
