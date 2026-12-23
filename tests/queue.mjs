import { cue, run, until, video, visit } from "./browser.mjs";

const playing = (title, more = "true") => video(`document.getElementById('stage-title').textContent === '${title}' && !v.paused && v.currentTime > 0.5 && (${more})`);

await visit(async () => {
  await until("the page lists both episodes", "!document.getElementById('prepare-episodes').hidden && document.querySelectorAll('#prepare-episodes-list .episode-row').length === 2 && !document.getElementById('stream').hidden");
  await run("document.getElementById('video').muted = true; document.getElementById('stream').click()");
  await until("the first episode is ready", "!document.getElementById('start-watching').disabled && document.getElementById('status').textContent.startsWith('Pronto')");
  await run("document.getElementById('start-watching').click()");
  await until("the first episode plays", playing("Show E1"));
  await until("the countdown shows", "!document.getElementById('episode-countdown').hidden && document.getElementById('episode-countdown-label').textContent.startsWith('Próximo episódio em ')", 25);
  await until("the second episode starts by itself", playing("Show E2"), 25);
  await run("document.getElementById('subtitles-btn').click(); document.querySelector('#embedded-subtitle-list button[data-embedded-index=\"0\"]').click()");
  await until("its own subtitle shows", cue("Second episode"));
  await run("document.getElementById('presence-btn').click(); document.querySelectorAll('#popover-episodes-list .episode-row')[0].click()");
  await until("a click goes back to the first episode", playing("Show E1", "v.currentTime < 11"));
});
