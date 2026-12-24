import { open, sleep, video, visit } from "./browser.mjs";

const place = (tab) => tab.evaluate("document.getElementById('video').currentTime");
const playing = video("!v.paused && v.currentTime > 1 && v.readyState >= 3");

async function together(what, tabs) {
  await sleep(1500);
  const seen = await Promise.all(tabs.map(async (tab) => {
    const before = Date.now();
    const at = await place(tab);
    return at - (before + Date.now()) / 2000;
  }));
  const apart = Math.max(...seen) - Math.min(...seen);
  if (apart > 0.25) throw new Error(`${what}: ${apart.toFixed(3)} s apart`);
  console.log(`ok ${what} (${Math.round(apart * 1000)} ms apart)`);
}

async function enter(code, who) {
  const tab = await open(code);
  await tab.until(`${who} is offered the film`, "document.getElementById('room')?.hidden === false && !document.getElementById('stream').hidden");
  await tab.run("document.getElementById('video').muted = true; document.getElementById('stream').click()");
  return tab;
}

async function host(tab) {
  await tab.until("the page opens", "document.getElementById('entry')?.hidden === false");
  await tab.run("document.getElementById('video').muted = true; document.getElementById('create-room').click()");
  await tab.until("the first page opens a room", "document.getElementById('host-invite-code').textContent.split('-').length === 3");
  await tab.run(`(async () => { const film = await (await fetch('/film')).blob(); const kept = new DataTransfer();
    kept.items.add(new File([film], 'film.mkv')); const pick = document.getElementById('pick'); pick.files = kept.files;
    pick.dispatchEvent(new Event('change', { bubbles: true })); })()`);
  return tab.text("host-invite-code");
}

await visit(async (first) => {
  const invited = process.argv[5];
  const code = invited || await host(first);
  const crew = invited ? [] : [first];
  const ana = await enter(code, "Ana");
  const bia = await enter(code, "Bia");
  const start = "document.getElementById('start-watching')";
  for (const [who, tab] of [["Ana", ana], ["Bia", bia]]) await tab.until(`${who} has enough of the film`, `!${start}.disabled`, 30);
  for (const tab of crew) await tab.until("everyone is ready", `!${start}.disabled`);
  await ana.run(`${start}.click()`);
  for (const [who, tab] of [...crew.map((tab) => ["the host", tab]), ["Ana", ana], ["Bia", bia]]) await tab.until(`${who} plays`, playing);
  await together("they play together", [...crew, ana, bia]);
  await bia.run("document.getElementById('toggle').click()");
  for (const tab of [...crew, ana, bia]) await tab.until("a pause reaches everyone", video("v.paused"));
  await sleep(500);
  await bia.run("document.getElementById('toggle').click()");
  for (const tab of [...crew, ana, bia]) await tab.until("they go on", playing);
  const rui = await enter(code, "Rui");
  await rui.until("a latecomer joins the film", playing, 30);
  await together("the latecomer plays with them", [...crew, ana, bia, rui]);
  await ana.seek(12);
  for (const tab of [...crew, ana, bia, rui]) await tab.until("a jump takes everyone", video("v.currentTime >= 11.5 && v.readyState >= 3"));
});
