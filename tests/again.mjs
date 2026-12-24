import { open, starts, video, visit } from "./browser.mjs";

const el = (id) => `document.getElementById('${id}')`;
const says = (id, words) => `${el(id)}.textContent.includes('${words}')`;
const playing = video("!v.paused && v.currentTime > 0.5 && v.readyState >= 3");
const link = `${el("copy-invite")}.dataset.link`;
const click = (id) => `${el(id)}.click()`;

await visit(async (host) => {
  await host.until("a first visit only asks for the film", `${el("entry")}?.hidden === false && ${el("latest")}.hidden && ${el("sittings")}.hidden`);
  await host.run(`${el("video")}.muted = true`);
  await host.pick("/film", "Aurora.mp4");
  await host.until("the room opens", `${link}?.split('-').length === 3`);
  const code = await host.evaluate(`${link}.split('#')[1]`);
  await host.until("one may start alone", starts);
  const ana = await open(code);
  await ana.enter("Ana");
  await ana.until("the film arrives by itself", starts, 30);
  await ana.run(click("start-watching"));
  for (const tab of [host, ana]) await tab.until("they play", playing);
  await ana.pick("/other", "Aurora.mp4");
  await ana.until("another film is refused and the room's goes on", `${says("notice", "não é igual ao da sala")} && !${says("popover-flow", "seu arquivo")}`);
  await ana.pick("/film", "meu.mp4");
  await ana.until("the same film takes the place of the stream", `${says("popover-flow", "Usando o seu arquivo")} && ${playing}`);
  await host.seek(70);
  for (const tab of [host, ana]) await tab.until("a jump takes both", video("v.currentTime >= 69.5 && !v.paused"));

  await host.pick("/other", "Vento Sul.mp4");
  await ana.until("the next film arrives by itself too", `${says("lobby-title", "Vento Sul")} && ${starts}`, 30);
  await host.until("the host is ready again", starts);
  await host.run(click("start-watching"));
  for (const tab of [host, ana]) await tab.until("they play the next film", playing);

  await host.run(`${click("leave")}; ${click("confirm-leave-btn")}`);
  await ana.until("the guest hears that it is over", `${el("ended")}.hidden === false && ${says("ended-title", "encerrou a sala")}`);
  await host.until("the session waits at home", `${el("entry")}.hidden === false && ${says("latest-name", "Aurora")} && ${says("latest-where", "parou em 1:1")} && ${says("latest-when", "Hoje, com Ana")}`);
  await ana.run(click("again"));
  const late = await open(code);
  await late.enter("Bia");
  await late.until("an old invite says so", `${el("ended")}.hidden === false && ${says("ended-title", "Esta sala já acabou")}`);

  await host.run(`${el("pick")}.click = () => {}; ${click("continue")}`);
  await host.pick("/film", "Aurora.mp4");
  await host.until("continuing goes back to the minute", `${says("lobby-detail", "Continua em 1:1")} && ${starts} && ${link}?.split('-').length === 3`);
  if ((await host.evaluate(`${link}.split('#')[1]`)) === code) throw new Error("o convite se repetiu");
  await host.run(click("from-start"));
  await host.until("or to the start", `${says("lobby-detail", "2 min")} && ${says("from-start", "Voltar para 1:1")}`);
});
