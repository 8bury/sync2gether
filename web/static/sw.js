const WAIT_MS = 60000;
const PROBE_MS = 8000;
const STREAM = /\/stream\/(\d+)\/[^/]+$/;
const SIZE_PROBE = { start: Number.MAX_SAFE_INTEGER, end: Number.MAX_SAFE_INTEGER };
const NO_STORE = { "Cache-Control": "no-store" };
let requestCount = 0;

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;
  const match = url.pathname.match(STREAM);
  if (!match || event.request.method !== "GET") return;
  const id = Number(match[1]);
  event.respondWith(serve(event, id).catch(() => new Response(null, { status: 502, statusText: "Bad Gateway" })));
});

function parseRange(header) {
  const value = header === null || header === undefined ? "" : String(header).trim();
  if (value === "") return { start: 0, end: Number.MAX_SAFE_INTEGER, full: true };
  const suffix = /^bytes=-(\d+)$/.exec(value);
  if (suffix) {
    const count = Number(suffix[1]);
    return count > 0 ? { suffix: count, full: false } : null;
  }
  const match = /^bytes=(\d+)-(\d*)$/.exec(value);
  if (!match) return null;
  const start = Number(match[1]);
  const end = match[2] === "" ? Number.MAX_SAFE_INTEGER : Number(match[2]);
  if (!Number.isFinite(start) || end < start) return null;
  return { start, end, full: false };
}

function ask(client, id, range, signal, timeoutMs) {
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    const reqId = ++requestCount;
    let settled = false;
    let timer = null;
    const onAbort = () => {
      if (settled) return;
      try { client.postMessage({ type: "range_abort", id, reqId }); } catch {}
      finish(null);
    };
    const finish = (value) => {
      if (settled) return;
      settled = true;
      if (timer !== null) clearTimeout(timer);
      try { channel.port1.onmessage = null; } catch {}
      try { channel.port1.close(); } catch {}
      if (signal) {
        try { signal.removeEventListener("abort", onAbort); } catch {}
      }
      resolve(value);
    };
    timer = setTimeout(() => finish(null), timeoutMs);
    channel.port1.onmessage = (event) => {
      const data = event.data;
      if (!data || data.missing) {
        finish(null);
        return;
      }
      finish(data);
    };
    if (signal) {
      if (signal.aborted) {
        onAbort();
        return;
      }
      try { signal.addEventListener("abort", onAbort); } catch {}
    }
    try {
      client.postMessage({ type: "range", id, reqId, start: range.start, end: range.end }, [channel.port2]);
    } catch {
      finish(null);
    }
  });
}

function buildResponse(answer, range) {
  const bytes = answer.bytes;
  const length = bytes && typeof bytes.byteLength === "number" ? bytes.byteLength : 0;
  const total = Number(answer.total) || 0;
  const mime = answer.mime || "application/octet-stream";
  const start = Math.max(0, Number(range.start) || 0);
  if (!length) {
    if (total === 0) {
      return new Response(null, {
        status: 200,
        headers: { "Content-Type": mime, "Content-Length": "0", "Accept-Ranges": "bytes", ...NO_STORE },
      });
    }
    return new Response(null, {
      status: 416,
      headers: { "Content-Range": `bytes */${total}`, ...NO_STORE },
    });
  }
  if (total > 0 && start >= total) {
    return new Response(null, {
      status: 416,
      headers: { "Content-Range": `bytes */${total}`, ...NO_STORE },
    });
  }
  const end = start + length - 1;
  if (range.full && start === 0 && (total === 0 || length >= total)) {
    return new Response(bytes, {
      status: 200,
      headers: { "Content-Type": mime, "Content-Length": String(length), "Accept-Ranges": "bytes", ...NO_STORE },
    });
  }
  return new Response(bytes, {
    status: 206,
    headers: {
      "Content-Type": mime,
      "Content-Length": String(length),
      "Content-Range": `bytes ${start}-${end}/${total}`,
      "Accept-Ranges": "bytes",
      ...NO_STORE,
    },
  });
}

async function serve(event, id) {
  const request = parseRange(event.request.headers.get("range"));
  if (!request) return new Response(null, { status: 416, statusText: "Range Not Satisfiable", headers: NO_STORE });
  const signal = event.request.signal;
  const own = event.clientId ? await self.clients.get(event.clientId) : null;
  const clients = own ? [own] : await self.clients.matchAll({ type: "window" });
  for (const client of clients) {
    let range = request;
    if (request.suffix !== undefined) {
      const probe = await ask(client, id, SIZE_PROBE, signal, PROBE_MS);
      if (!probe) continue;
      const total = Number(probe.total) || 0;
      if (total === 0) {
        return new Response(null, { status: 416, headers: { "Content-Range": "bytes */0", ...NO_STORE } });
      }
      range = { start: Math.max(0, total - request.suffix), end: total - 1, full: false };
    }
    const answer = await ask(client, id, range, signal, WAIT_MS);
    if (!answer) continue;
    return buildResponse(answer, range);
  }
  return new Response(null, { status: 504, statusText: "Gateway Timeout", headers: NO_STORE });
}
