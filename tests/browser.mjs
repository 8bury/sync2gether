import { createServer } from "node:http";
import { createServer as listen } from "node:net";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { extname, join } from "node:path";
import { spawn } from "node:child_process";

const [name, site, relay, code, out, film, other] = process.argv.slice(2);
export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const types = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".ttf": "font/ttf" };
const policy = readFileSync(new URL("../web/Caddyfile", import.meta.url), "utf8")
  .match(/Content-Security-Policy "([^"]+)"/)[1].replace("connect-src 'self'", `connect-src 'self' ${new URL(relay).origin}`);

const server = createServer((request, response) => {
  const path = new URL(request.url, "http://x").pathname.replace(/^\/$/, "/index.html");
  try {
    const body = path === "/config.js" ? `export const RELAY_URL = "${relay}";\n` : readFileSync({ "/film": film, "/other": other }[path] ?? join(site, path));
    response.writeHead(200, { "Content-Type": types[extname(path)] ?? "application/octet-stream", "Content-Security-Policy": policy });
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const page = `http://127.0.0.1:${server.address().port}/`;

const freePort = () => new Promise((done) => {
  const probe = listen().listen(0, "127.0.0.1", () => {
    const { port } = probe.address();
    probe.close(() => done(port));
  });
});

const profile = join(out, `profile-${name}-${process.pid}`);
rmSync(profile, { recursive: true, force: true });
mkdirSync(profile, { recursive: true });
const port = await freePort();
const env = { ...process.env, MOZ_HEADLESS: "1" };
delete env.DISPLAY;
delete env.WAYLAND_DISPLAY;
const firefox = name === "firefox";
if (firefox) {
  writeFileSync(join(profile, "user.js"), [
    'user_pref("media.autoplay.default", 0);', 'user_pref("media.autoplay.blocking_policy", 0);',
    'user_pref("browser.shell.checkDefaultBrowser", false);', 'user_pref("datareporting.policy.dataSubmissionEnabled", false);',
    'user_pref("browser.aboutwelcome.enabled", false);', 'user_pref("app.update.disabledForTesting", true);',
    'user_pref("media.volume_scale", "0.0");',
  ].join("\n"));
}
const child = firefox
  ? spawn("firefox", ["--headless", "--no-remote", "--profile", profile, "--remote-debugging-port", String(port), "about:blank"], { env, stdio: "ignore" })
  : spawn("google-chrome-stable", ["--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--no-first-run",
    "--no-default-browser-check", "--disable-background-networking", "--disable-sync", "--autoplay-policy=no-user-gesture-required",
    "--mute-audio", "about:blank"], { env, stdio: "ignore" });

async function address() {
  if (firefox) return `ws://127.0.0.1:${port}/session`;
  return (await (await fetch(`http://127.0.0.1:${port}/json/version`)).json()).webSocketDebuggerUrl;
}

async function connect() {
  for (let i = 0; i < 100; i += 1) {
    try {
      const socket = new WebSocket(await address());
      await new Promise((done, fail) => { socket.onopen = done; socket.onerror = fail; });
      return socket;
    } catch {
      await sleep(200);
    }
  }
  throw new Error("navegador indisponível");
}

let next = 0;
const waiting = new Map();
const thrown = [];
const socket = await connect();
socket.onmessage = (event) => {
  const value = JSON.parse(event.data);
  const { exceptionDetails: details } = value.params ?? {};
  if (value.method === "Runtime.exceptionThrown") thrown.push(details.exception?.description ?? details.text);
  if (value.method === "log.entryAdded" && value.params.type === "javascript" && value.params.level === "error") thrown.push(value.params.text);
  waiting.get(value.id)?.(value);
  waiting.delete(value.id);
};

function call(method, params, sessionId) {
  const id = ++next;
  socket.send(JSON.stringify({ id, method, params, sessionId }));
  return new Promise((done, fail) => waiting.set(id, (value) => (
    value.error ? fail(new Error(`${method}: ${JSON.stringify(value)}`)) : done(value.result)
  )));
}

class Tab {
  constructor(id) { this.id = id; }

  static async open(hash) {
    const url = `${page}${hash ? `#${hash}` : ""}`;
    if (firefox) {
      const { context } = await call("browsingContext.create", { type: "window" });
      await call("browsingContext.navigate", { context, url, wait: "complete" });
      return new Tab(context);
    }
    const { targetId } = await call("Target.createTarget", { url, newWindow: true });
    const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
    await call("Runtime.enable", {}, sessionId);
    return new Tab(sessionId);
  }

  async evaluate(expression) {
    if (firefox) {
      const result = await call("script.evaluate", { expression, target: { context: this.id }, awaitPromise: true });
      if (result.type !== "success") throw new Error(JSON.stringify(result).slice(0, 600));
      return result.result.value;
    }
    const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, this.id);
    if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails).slice(0, 600));
    return result.result.value;
  }

  text(id) { return this.evaluate(`document.getElementById('${id}').textContent`); }

  run(script) { return this.evaluate(`${script}; true`); }

  async until(what, expression, seconds = 20) {
    const limit = Date.now() + seconds * 1000;
    while ((await this.evaluate(expression)) !== true) {
      if (Date.now() > limit) {
        throw new Error(`${what}; lobby=${await this.text("lobby-title")}: ${await this.text("lobby-note")} centre=${await this.text("center-notice-title")} notice=${await this.text("notice")} ${await this.text("lobby-warning")}`);
      }
      await sleep(100);
    }
    console.log(`ok ${what}`);
  }

  async enter(name) {
    await this.until(`${name} opens the invite`, "document.getElementById('join')?.hidden === false && document.getElementById('entry-code').hidden");
    await this.run(`document.getElementById('video').muted = true; document.getElementById('entry-name').value = '${name}'; document.getElementById('entry-form').requestSubmit()`);
  }

  pick(path, file) {
    return this.run(`(async () => { const film = await (await fetch('${path}')).blob(); const kept = new DataTransfer();
      kept.items.add(new File([film], '${file}')); const pick = document.getElementById('pick'); pick.files = kept.files;
      pick.dispatchEvent(new Event('change', { bubbles: true })); })()`);
  }

  async share(path, file) {
    await this.until("the page opens", "document.getElementById('entry')?.hidden === false");
    await this.run("document.getElementById('video').muted = true");
    await this.pick(path, file);
    await this.until("choosing the film opens the room", "document.getElementById('copy-invite').dataset.link?.split('-').length === 3");
    return this.evaluate("document.getElementById('copy-invite').dataset.link.split('#')[1]");
  }

  seek(seconds) {
    return this.run(`(() => { const bar = document.getElementById('seekbar'); const v = document.getElementById('video');
      bar.value = String(Math.round(${seconds} / v.duration * Number(bar.max))); bar.dispatchEvent(new Event('input', { bubbles: true }));
      bar.dispatchEvent(new Event('change', { bubbles: true })); })()`);
  }
}

export const open = (hash) => Tab.open(hash);
let first = null;
export const text = (id) => first.text(id);
export const run = (script) => first.run(script);
export const seek = (seconds) => first.seek(seconds);
export const until = (what, expression, seconds) => first.until(what, expression, seconds);
export const video = (test) => `(() => { const v = document.getElementById('video'); return Boolean(${test}); })()`;
export const starts = "document.getElementById('start-watching').textContent === 'Começar' && !document.getElementById('start-watching').disabled";
export const cue = (words) => video(`v.textTracks[0]?.activeCues?.[0]?.text.includes('${words}')`);

export async function visit(steps) {
  let status = 0;
  try {
    if (firefox) {
      await call("session.new", { capabilities: {} });
      await call("session.subscribe", { events: ["log.entryAdded"] });
    }
    first = await open(code);
    await steps(first);
    if (thrown.length) throw new Error(`the page threw: ${[...new Set(thrown)].slice(0, 4).join(" | ").slice(0, 900)}`);
  } catch (error) {
    console.log(`FAILED ${error.message}`);
    status = 1;
  }
  socket.close();
  child.kill();
  await new Promise((done) => (child.exitCode === null ? child.on("exit", done) : done()));
  rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  server.close();
  process.exit(status);
}
