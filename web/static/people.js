const SHADES = [0, 17, 34, 45];
const STRAYS = new Set(["awaited", "behind", "away", "stranded"]);
const MOODS = {
  here: ["Na sala", "Em sincronia"],
  awaited: ["Carregando", "Carregando"],
  behind: ["Ficou para trás", "Ficou para trás"],
  arriving: ["Entrando", "Entrando"],
  away: ["Sem conexão", "Sem conexão"],
  idle: ["Sem este filme", "Sem este filme"],
  stranded: ["Sem este filme", "Sem este filme"],
};

export function people(view) {
  if (view?.people?.length) return view.people;
  const hosting = view?.role === "host";
  const list = [{ id: view?.me ?? 0, name: view?.name || "Você", mood: "here" }];
  if (view?.peer) list[hosting ? "push" : "unshift"]({ id: hosting ? 1 : 0, name: view.peer, mood: view.connected || view.blinking ? "here" : "away" });
  if (!hosting) list[list.length - 1].id = view?.me || 1;
  return list;
}

export function others(view) {
  if (!view?.people?.length) return view?.peer ? [view.peer] : [];
  return view.people.filter((person) => person.id !== view.me).map((person) => person.name);
}

export function joined(names) {
  if (names.length < 2) return names[0] || "";
  return `${names.slice(0, -1).join(", ")} e ${names[names.length - 1]}`;
}

export function company(view) {
  return joined(others(view)) || "a outra pessoa";
}

export function hostName(view) {
  const host = view?.people?.find((person) => person.id === 0 && person.id !== view.me);
  return host?.name || view?.peer || "Quem abriu a sala";
}

export function waitedFor(view) {
  return (view?.people || [])
    .filter((person) => person.id !== view.me && (person.mood === "awaited" || person.mood === "away"))
    .map((person) => person.name);
}

export function stranded(view) {
  const names = (view?.people || []).filter((person) => person.id !== view.me && person.mood === "stranded").map((person) => person.name);
  return names.length ? `${joined(names)} ${names.length > 1 ? "estão" : "está"} sem o filme` : "";
}

export function awaitsMe(view) {
  return Boolean(view?.people?.some((person) => person.id === view.me && person.mood === "awaited"));
}

export function moodText(person, view) {
  if (person.id === view.me && person.mood === "here") return "Você";
  const [ready, watching] = MOODS[person.mood] || MOODS.arriving;
  return view.watching ? watching : ready;
}

export function initial(name) {
  return (Array.from(name.trim())[0] || "?").toLocaleUpperCase("pt-BR");
}

export function toneOf(index) {
  return SHADES[index % SHADES.length];
}

export function lineUp(view) {
  const numbered = people(view).map((person, index) => [person, index]);
  return [...numbered.filter(([p]) => !STRAYS.has(p.mood)), ...numbered.filter(([p]) => STRAYS.has(p.mood))];
}

function circle(person, index) {
  const el = document.createElement("span");
  el.className = "circle";
  el.dataset.mood = person.mood;
  el.style.setProperty("--shade", `${person.mood === "here" ? toneOf(index) : 52 + toneOf(index) * 0.4}%`);
  el.dataset.id = String(person.id);
  el.textContent = initial(person.name);
  return el;
}

export function drawCircles(el, view, more = false) {
  const list = people(view);
  const key = `${more ? 1 : 0}|${list.map((person) => `${person.id}:${person.mood}:${person.name}`).join("|")}`;
  if (el.dataset.key === key) return;
  el.dataset.key = key;
  const drawn = lineUp(view).map(([person, index]) => circle(person, index));
  if (more) {
    const empty = document.createElement("span");
    empty.className = "circle is-empty";
    drawn.push(empty);
  }
  el.replaceChildren(...drawn);
  el.setAttribute("aria-label", list.map((person) => person.name).join(", "));
}

export function drawPeople(el, view) {
  const list = people(view);
  const key = `${view.me}|${view.watching ? 1 : 0}|${list.map((person) => `${person.id}:${person.mood}:${person.name}`).join("|")}`;
  if (el.dataset.key === key) return;
  el.dataset.key = key;
  el.replaceChildren(...list.map((person, index) => {
    const row = document.createElement("div");
    row.className = "person";
    const who = document.createElement("div");
    who.className = "person-who";
    const name = document.createElement("span");
    name.className = "person-name";
    name.textContent = person.name;
    const mood = document.createElement("span");
    mood.className = person.mood === "here" ? "person-mood" : "person-mood is-warning";
    mood.textContent = moodText(person, view);
    who.append(name, mood);
    row.append(circle(person, index), who);
    return row;
  }));
}

const NEWS = {
  arrived: "chegou",
  left: "saiu",
  fell_behind: "ficou para trás",
  caught_up: "alcançou",
  dropped: "perdeu a conexão",
  returned: "voltou",
  stranded: "está sem o filme",
};

export function newsText({ name, change }) {
  return NEWS[change] ? `${name} ${NEWS[change]}` : null;
}
