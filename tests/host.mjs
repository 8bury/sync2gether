import { run, seek, sleep, starts, text, until, video, visit } from "./browser.mjs";

const link = "document.getElementById('copy-invite').dataset.link";
const playing = video("!v.paused && v.currentTime > 1 && v.readyState >= 3");
const received = "document.querySelectorAll('#lobby-people .circle[data-mood=here]').length > 1";

async function together(what) {
  await sleep(2500);
  const seen = await text("popover-metrics");
  if (!(Number(seen.match(/Diferença: (\d+) ms/)?.[1]) <= 150)) throw new Error(`${what}: ${seen || "no sign of the app"}`);
  console.log(`ok ${what} (${seen})`);
}

await visit(async (page) => {
  await until("the page opens", "document.getElementById('entry')?.hidden === false");
  await run("document.getElementById('video').muted = true");
  await page.pick("/film", "film.mkv");
  await until("choosing the film opens the room", `${link}?.split('-').length === 3`);
  console.log(`invite ${(await page.evaluate(link)).split("#")[1]}`);
  await until("the film reaches the app", `${starts} && ${received}`, 30);
  await run("document.getElementById('start-watching').click()");
  await until("the browser plays", playing);
  await together("the app plays with it");
  await sleep(1500);
  await seek(24);
  await until("a jump lands", video("v.currentTime >= 23.5 && !v.paused && v.readyState >= 3"));
  await together("the app follows the jump");
  await until("the app pauses the browser", video("v.paused"));
  await until("the app starts it again", playing);
  await together("they go on");
});
