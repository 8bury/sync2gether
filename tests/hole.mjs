import { open, starts, video, visit } from "./browser.mjs";

const torn = `(() => {
  const Plain = window.Worker;
  window.Worker = class extends Plain {
    postMessage(job) {
      if (job?.type === "segment" && job.segment === 0) setTimeout(() => this.onmessage({ data: { id: job.id, ok: false, error: "vazio" } }));
      else super.postMessage(job);
    }
  };
})()`;

await visit(async (host) => {
  await host.until("the page is there", "document.getElementById('entry')?.hidden === false");
  await host.run(torn);
  const guest = await open(await host.share("/film", "film.mkv"));
  await guest.enter("Ana");
  for (const tab of [host, guest]) await tab.until("a film without its first piece gets ready", starts, 30);
  await guest.run("document.getElementById('start-watching').click()");
  for (const tab of [host, guest]) await tab.until("it goes on from the second piece", video("!v.paused && v.currentTime > 6 && v.readyState >= 3"));
});
