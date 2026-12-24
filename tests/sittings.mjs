import assert from "node:assert/strict";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const { Sittings, dayLabel } = await import(pathToFileURL(join(resolve(process.argv[2]), "sittings.js")).href);

function store() {
  const kept = new Map();
  return { getItem: (key) => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value), removeItem: (key) => kept.delete(key) };
}

const at = (position, people = []) => ({ position, duration: 6000, people });
const box = store();
const mine = new Sittings(box);

mine.open("aurora.mkv", null, 0);
mine.note(at(30, ["Ana"]), 20_000);
assert.deepEqual(mine.list(), [], "um minuto de filme é o mínimo");
mine.note(at(900, ["Ana", "Léo"]), 40_000);
mine.close(41_000);
assert.equal(mine.list()[0].position, 900);
assert.deepEqual(mine.list()[0].people, ["Ana", "Léo"]);

mine.open("aurora.mkv", null, 50_000);
mine.note(at(300, ["Bia"]), 70_000);
mine.close(71_000);
assert.deepEqual(mine.list().map((entry) => entry.people.join()), ["Bia", "Ana,Léo"], "o mesmo filme com outro grupo é outra sessão");

const first = mine.list()[1];
mine.open("aurora novo.mkv", first, 80_000);
mine.note(at(20), 100_000);
assert.deepEqual(mine.list().map((entry) => entry.id), [first.id, 2], "continuar leva a sessão para o topo");
assert.equal(mine.list()[0].name, "aurora novo.mkv");
mine.note(at(5900), 120_000);
assert.deepEqual(mine.list().map((entry) => entry.id), [2], "filme terminado sai da lista");
mine.close(121_000);

for (let i = 0; i < 7; i += 1) {
  mine.open(`filme ${i}.mkv`, null, 200_000);
  mine.note(at(100), 200_001);
  mine.close(200_002);
}
assert.equal(mine.list().length, 5);
assert.equal(mine.list()[0].name, "filme 6.mkv");
const [top] = mine.list();
mine.forget(top.id);
assert.equal(mine.list().length, 4);
for (const entry of mine.list()) mine.forget(entry.id);
assert.equal(box.getItem("sync2gether.sessions"), null);
box.setItem("sync2gether.sessions", '[{"id":1},{"id":2,"name":"a.mkv","position":70,"duration":100,"day":3,"people":[]}]');
assert.deepEqual(mine.list().map((entry) => entry.id), [2], "entradas estragadas são ignoradas");

const day = Date.UTC(2026, 2, 12) / 86_400_000;
assert.deepEqual([0, 1, 3, 30].map((ago) => dayLabel(day, day + ago)), ["Hoje", "Ontem", "Quinta", "12 de março"]);
console.log("ok the page keeps the last sessions");
