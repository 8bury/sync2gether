import { open, sleep, starts, video, visit } from "./browser.mjs";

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
  await tab.enter(who);
  return tab;
}

async function host(tab) {
  const code = await tab.share("/film", "film.mkv");
  await tab.run("const box = document.getElementById('host-name'); box.value = 'Pedro'; box.dispatchEvent(new Event('input', { bubbles: true }))");
  return code;
}

await visit(async (first) => {
  const invited = process.argv[5];
  const code = invited || await host(first);
  const crew = invited ? [] : [first];
  const ana = await enter(code, "Ana");
  const bia = await enter(code, "Bia");
  const start = "document.getElementById('start-watching')";
  for (const [who, tab] of [["Ana", ana], ["Bia", bia]]) await tab.until(`${who} has enough of the film`, starts, 30);
  for (const tab of crew) await tab.until("everyone is ready", starts);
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
  const names = JSON.parse(await bia.evaluate("JSON.stringify([...document.querySelectorAll('#popover-people .person-name')].map((name) => name.textContent))"));
  if (names.slice(1).join() !== "Ana,Bia,Rui" || (!invited && names[0] !== "Pedro")) throw new Error(`names: ${names}`);
  console.log("ok everyone sees who is in the room");
  const faces = (count) => `document.querySelectorAll('#reactions .reacting.is-live').length === ${count}`;
  const press = (key) => `window.dispatchEvent(new KeyboardEvent('keydown', { key: '${key}' }))`;
  await ana.run(press(3));
  for (const tab of [...crew, ana, bia, rui]) await tab.until("a reaction reaches everyone", faces(1), 5);
  await bia.until("the reaction leaves on its own", "document.getElementById('reactions').hidden", 8);
  if (!invited) {
    await first.run("document.getElementById('react-btn').click()");
    await first.run("document.querySelectorAll('#face-tray .face-choice')[1].click()");
    for (const tab of [ana, bia, rui]) await tab.run(press(2));
    for (const tab of [first, ana, bia, rui]) await tab.until("the same reaction joins everyone", "document.querySelector('#reactions.is-together') !== null", 5);
  }
  await together("the latecomer plays with them", [...crew, ana, bia, rui]);
  await ana.seek(12);
  for (const tab of [...crew, ana, bia, rui]) await tab.until("a jump takes everyone", video("v.currentTime >= 11.5 && v.readyState >= 3"));
  await bia.seek(39);
  for (const tab of [...crew, ana, bia, rui]) await tab.until("the end shows who watched", "document.getElementById('ending').hidden === false && document.getElementById('ending-seen').textContent.startsWith('Você viu film com ')", 25);
});
