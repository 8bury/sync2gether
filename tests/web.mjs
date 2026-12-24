import { cue, run, seek, sleep, starts, text, until, video, visit } from "./browser.mjs";

const blocked = `(() => {
  const Plain = window.RTCPeerConnection;
  window.RTCPeerConnection = class extends Plain {
    get connectionState() { return this.walled ? "failed" : super.connectionState; }
    async setRemoteDescription() { this.walled = true; setTimeout(() => this.onconnectionstatechange?.(), 200); }
  };
  window.unblock = () => { window.RTCPeerConnection = Plain; };
})()`;

const unreadable = `(() => {
  const Plain = window.Worker;
  window.Worker = function () {
    window.Worker = Plain;
    return { terminate() {}, postMessage() { setTimeout(() => this.onerror(), 100); } };
  };
  const kept = new DataTransfer();
  kept.items.add(new File(["x"], "filme.mkv"));
  const pick = document.getElementById("pick");
  pick.files = kept.files;
  pick.dispatchEvent(new Event("change", { bubbles: true }));
})()`;

await visit(async (page) => {
  await until("the page opens", "document.getElementById('join')?.hidden === false");
  await run(blocked);
  await page.enter("Ana");
  await until("a blocked connection is explained", "document.getElementById('lobby-note').textContent.includes('Não foi possível conectar direto') && document.getElementById('start-watching').textContent === 'Tentar de novo'");
  await run("window.unblock(); document.getElementById('start-watching').click()");
  await until("the converted film arrives by itself", starts);
  await until("both audio tracks are listed", "document.querySelectorAll('#audio-list button').length === 2");
  await until("both subtitles are listed", "document.querySelectorAll('#embedded-subtitle-list button').length === 2");
  await run("document.getElementById('start-watching').click()");
  await until("the browser plays", video("!v.paused && v.currentTime > 1"));
  await sleep(4000);
  const synced = await text("popover-metrics");
  console.log(synced);
  if (!(Number(synced.match(/Diferença: (\d+) ms/)?.[1]) <= 150)) throw new Error(`fora de sincronia: ${synced}`);
  await run("window.dispatchEvent(new Event('online'))");
  await run(unreadable);
  await until("an unreadable file is explained and the film goes on", `document.getElementById('notice').textContent === 'Não foi possível ler este arquivo.' && ${video("!v.paused")}`);
  await run("document.getElementById('subtitles-btn').click(); document.querySelector('#embedded-subtitle-list button[data-embedded-index=\"0\"]').click()");
  await until("the SRT subtitle shows", cue("Legenda embutida SRT"));
  await run("document.querySelector('#embedded-subtitle-list button[data-embedded-index=\"1\"]').click()");
  await until("the ASS subtitle shows", cue("Embedded ASS"));
  await seek(12);
  await until("a jump lands", video("v.currentTime >= 11.5 && v.currentTime < 19 && v.readyState >= 3"));
  await until("the second ASS line shows", cue("Embedded ASS middle"));
  await run("document.querySelector('#audio-list button[data-audio-index=\"1\"]').click()");
  await until("the second audio track is chosen", "document.querySelector('#audio-list button[data-audio-index=\"1\"]').getAttribute('aria-checked') === 'true'");
  await until("the whole film arrives", "document.getElementById('popover-flow').textContent === 'O filme inteiro já chegou'", 25);
});
