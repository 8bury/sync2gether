import { createServer } from "node:http";
import { createServer as listen } from "node:net";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { extname, join } from "node:path";
import { spawn } from "node:child_process";

const [name, site, relay, code, out] = process.argv.slice(2);
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const types = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".ttf": "font/ttf" };
const policy = readFileSync(new URL("../../web/Caddyfile", import.meta.url), "utf8")
  .match(/Content-Security-Policy "([^"]+)"/)[1].replace("connect-src 'self'", `connect-src 'self' ${new URL(relay).origin}`);

const server = createServer((request, response) => {
  const path = new URL(request.url, "http://x").pathname.replace(/^\/$/, "/index.html");
  try {
    const body = path === "/config.js" ? `export const RELAY_URL = "${relay}";\n` : readFileSync(join(site, path));
    response.writeHead(200, { "Content-Type": types[extname(path)] ?? "application/octet-stream", "Content-Security-Policy": policy });
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const page = `http://127.0.0.1:${server.address().port}/#${code}`;

const freePort = () => new Promise((done) => {
  const probe = listen().listen(0, "127.0.0.1", () => {
    const { port } = probe.address();
    probe.close(() => done(port));
  });
});

const profile = join(out, `profile-${name}`);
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
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  return targets.find((target) => target.type === "page").webSocketDebuggerUrl;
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
let context = null;
const waiting = new Map();
const socket = await connect();
socket.onmessage = (event) => {
  const value = JSON.parse(event.data);
  waiting.get(value.id)?.(value);
  waiting.delete(value.id);
};

function call(method, params) {
  const id = ++next;
  socket.send(JSON.stringify({ id, method, params }));
  return new Promise((done, fail) => waiting.set(id, (value) => (
    value.error ? fail(new Error(`${method}: ${JSON.stringify(value)}`)) : done(value.result)
  )));
}

async function evaluate(expression) {
  if (firefox) {
    const result = await call("script.evaluate", { expression, target: { context }, awaitPromise: true });
    if (result.type !== "success") throw new Error(JSON.stringify(result).slice(0, 600));
    return result.result.value;
  }
  const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails).slice(0, 600));
  return result.result.value;
}

const text = (id) => evaluate(`document.getElementById('${id}').textContent`);
const video = (test) => `(() => { const v = document.getElementById('video'); return Boolean(${test}); })()`;
const cue = (words) => video(`v.textTracks[0]?.activeCues?.[0]?.text.includes('${words}')`);

async function until(what, expression, seconds = 20) {
  const limit = Date.now() + seconds * 1000;
  while ((await evaluate(expression)) !== true) {
    if (Date.now() > limit) {
      throw new Error(`${what}; status=${await text("status")} copy=${await text("copy-status")} notice=${await text("notice")}`);
    }
    await sleep(100);
  }
  console.log(`ok ${what}`);
}

const run = (script) => evaluate(`${script}; true`);
const seek = (seconds) => run(`(() => { const bar = document.getElementById('seekbar'); const v = document.getElementById('video');
  bar.value = String(Math.round(${seconds} / v.duration * Number(bar.max))); bar.dispatchEvent(new Event('input', { bubbles: true }));
  bar.dispatchEvent(new Event('change', { bubbles: true })); })()`);

let status = 0;
try {
  if (firefox) {
    await call("session.new", { capabilities: {} });
    context = (await call("browsingContext.getTree", {})).contexts[0].context;
    await call("browsingContext.navigate", { context, url: page, wait: "complete" });
  } else {
    await call("Page.navigate", { url: page });
  }
  await until("the page offers to stream", "Boolean(document.getElementById('room')) && !document.getElementById('room').hidden && !document.getElementById('stream').hidden");
  await run("document.getElementById('video').muted = true; document.getElementById('stream').click()");
  await until("the converted film is ready", "!document.getElementById('start-watching').disabled && document.getElementById('status').textContent.startsWith('Pronto')");
  await until("both audio tracks are listed", "document.querySelectorAll('#audio-list button').length === 2");
  await until("both subtitles are listed", "document.querySelectorAll('#embedded-subtitle-list button').length === 2");
  await run("document.getElementById('start-watching').click()");
  await until("the browser plays", video("!v.paused && v.currentTime > 1"));
  await sleep(4000);
  const synced = await text("status");
  console.log(`status: ${synced}`);
  if (!synced.startsWith("Sincronizado")) throw new Error(synced);
  await run("document.getElementById('subtitles-btn').click(); document.querySelector('#embedded-subtitle-list button[data-embedded-index=\"0\"]').click()");
  await until("the SRT subtitle shows", cue("Legenda embutida SRT"));
  await run("document.querySelector('#embedded-subtitle-list button[data-embedded-index=\"1\"]').click()");
  await until("the ASS subtitle shows", cue("Embedded ASS"));
  await seek(12);
  await until("a jump lands", video("v.currentTime >= 11.5 && v.currentTime < 19 && v.readyState >= 3"));
  await until("the second ASS line shows", cue("Embedded ASS middle"));
  await run("document.querySelector('#audio-list button[data-audio-index=\"1\"]').click()");
  await until("the second audio track is chosen", "document.querySelector('#audio-list button[data-audio-index=\"1\"]').getAttribute('aria-checked') === 'true'");
  await until("the whole film arrives", "document.getElementById('stream-hud').textContent.includes('filme inteiro baixado')", 25);
} catch (error) {
  console.log(`FAILED ${error.message}`);
  status = 1;
}
socket.close();
child.kill();
server.close();
process.exit(status);
