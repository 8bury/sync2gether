import { cue, run, seek, sleep, text, until, video, visit } from "./browser.mjs";

await visit(async () => {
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
});
