import { FACES, drawFace } from "./faces.js";
import { initial, lineUp, toneOf } from "./people.js";

const SHOWN_MS = 4000;
const LEAVING_MS = 380;

function seat(person, index) {
  const el = document.createElement("span");
  el.className = "reacting";
  el.style.setProperty("--shade", `${toneOf(index)}%`);
  const head = document.createElement("span");
  head.className = "reacting-head";
  const letter = document.createElement("span");
  letter.className = "reacting-letter";
  letter.textContent = initial(person.name);
  const face = document.createElement("span");
  face.className = "reacting-face";
  head.append(letter, face);
  const name = document.createElement("span");
  name.className = "reacting-name";
  name.textContent = person.name;
  el.append(head, name);
  return el;
}

export function everyoneAgrees(people, live) {
  const present = people.filter((person) => person.mood !== "away");
  const first = live.get(present[0]?.id)?.face;
  return present.length > 1 && Boolean(first) && present.every((person) => live.get(person.id)?.face === first);
}

export class Reactions {
  constructor(layer, tray, choose) {
    this.layer = layer;
    this.row = layer.querySelector(".reactions-row");
    this.live = new Map();
    this.view = null;
    this.key = "";
    this.seats = new Map();
    this.clearing = null;
    this.speaks = () => false;
    this.changed = () => {};
    tray.replaceChildren(...FACES.map(([face, label], index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "face-choice";
      button.setAttribute("aria-label", label);
      button.title = label;
      button.innerHTML = `<span class="face-disc">${drawFace(face)}</span><span class="face-key" aria-hidden="true">${index + 1}</span>`;
      button.addEventListener("click", () => choose(face));
      return button;
    }));
  }

  show(who, face) {
    const people = this.view ? lineUp(this.view).map(([person]) => person) : [];
    if (!people.some((person) => person.id === who)) return;
    this.hold(who, face);
    if (everyoneAgrees(people, this.live)) for (const [id, known] of [...this.live]) this.hold(id, known.face);
    this.draw();
  }

  hold(who, face) {
    clearTimeout(this.live.get(who)?.timer);
    this.live.set(who, { face, timer: setTimeout(() => {
      this.live.delete(who);
      this.draw();
    }, SHOWN_MS) });
  }

  faceOf(who) {
    return this.agreed() ? null : this.live.get(who)?.face ?? null;
  }

  agreed() {
    return this.view ? everyoneAgrees(lineUp(this.view).map(([person]) => person), this.live) : false;
  }

  clear() {
    for (const { timer } of this.live.values()) clearTimeout(timer);
    this.live.clear();
    this.wipe();
  }

  wipe() {
    clearTimeout(this.clearing);
    this.clearing = null;
    this.key = "";
    this.seats.clear();
    this.row.replaceChildren();
    this.layer.hidden = true;
    document.body.classList.remove("reacting-now", "faces-out");
  }

  refresh() {
    if (!this.layer.hidden) this.drawRow();
  }

  update(view) {
    this.view = view;
    if (!this.layer.hidden) this.draw();
  }

  draw() {
    this.drawRow();
    this.changed();
  }

  drawRow() {
    const line = lineUp(this.view);
    for (const [id, { timer }] of [...this.live]) {
      if (line.some(([person]) => person.id === id)) continue;
      clearTimeout(timer);
      this.live.delete(id);
    }
    if (!this.live.size) {
      if (this.layer.hidden) return;
      this.clearing ??= setTimeout(() => this.wipe(), LEAVING_MS);
    } else if (this.clearing) {
      clearTimeout(this.clearing);
      this.clearing = null;
    }
    const key = line.map(([person, index]) => `${person.id}:${index}:${person.name}`).join("|");
    if (key !== this.key) {
      this.key = key;
      this.seats = new Map(line.map(([person, index]) => [person.id, seat(person, index)]));
      this.row.replaceChildren(...this.seats.values());
    }
    if (this.layer.hidden) {
      this.layer.hidden = false;
      document.body.classList.add("reacting-now");
      void this.row.offsetWidth;
    }
    this.layer.style.setProperty("--count", String(Math.max(this.live.size, 1)));
    const together = this.agreed();
    this.layer.classList.toggle("is-together", together);
    let big = false;
    for (const [id, el] of this.seats) {
      const face = together || !this.speaks(id) ? this.live.get(id)?.face : null;
      big ||= Boolean(face);
      el.classList.toggle("is-live", Boolean(face));
      if (!face || el.dataset.face === face) continue;
      el.dataset.face = face;
      el.querySelector(".reacting-face").innerHTML = drawFace(face);
    }
    document.body.classList.toggle("faces-out", big);
  }
}
