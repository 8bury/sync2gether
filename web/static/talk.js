import { drawFace } from "./faces.js";
import { initial, people, toneOf } from "./people.js";

export const MAX_SAYING = 140;
const SPOKEN_MS = 3500;
const LETTER_MS = 55;
const LONGEST_MS = 10_000;
const RESUMED_MS = 2500;
const LEAVING_MS = 280;
const MOST_LINES = 12;

export const letters = (text) => Array.from(text).length;

export function readingMs(text) {
  return Math.min(SPOKEN_MS + letters(text) * LETTER_MS, LONGEST_MS);
}

function part(className, text) {
  const el = document.createElement("span");
  el.className = className;
  if (text !== undefined) el.textContent = text;
  return el;
}

export class Talk {
  constructor(layer, faceOf, changed) {
    this.layer = layer;
    this.list = layer.querySelector(".talk-lines");
    this.faceOf = faceOf;
    this.changed = changed;
    this.lines = [];
    this.view = null;
    this.resting = false;
    this.silent = false;
  }

  silence(silent) {
    this.silent = silent;
    if (silent) for (const line of this.lines) if (!line.leaving) this.leave(line);
  }

  speaking() {
    return this.lines.some((line) => !line.leaving);
  }

  speaks(who) {
    return this.lines.some((line) => line.who === who && !line.leaving);
  }

  hear(who, text) {
    if (this.silent) return;
    const index = this.view ? people(this.view).findIndex((person) => person.id === who) : -1;
    if (index < 0) return;
    const person = people(this.view)[index];
    const el = part("saying");
    el.style.setProperty("--shade", `${toneOf(index)}%`);
    const pill = part("saying-pill");
    const end = part("saying-end");
    const letter = part("saying-letter", initial(person.name));
    const face = part("saying-face");
    letter.setAttribute("aria-hidden", "true");
    face.setAttribute("aria-hidden", "true");
    end.append(letter, face);
    pill.append(part("saying-name", person.name), part("saying-text", text), end);
    el.append(pill);
    const line = { who, el, face, until: performance.now() + readingMs(text), timer: null, leaving: false };
    this.lines.push(line);
    this.list.append(el);
    while (this.lines.filter((each) => !each.leaving).length > MOST_LINES) this.leave(this.lines.find((each) => !each.leaving));
    this.wait(line);
    this.wear();
    this.fit();
    this.changed();
  }

  fit() {
    document.body.classList.toggle("talking", this.speaking());
    if (!this.lines.length) return;
    const high = this.layer.parentElement.clientHeight;
    let room = (this.resting ? high - 168 : high * 0.62) - this.layer.offsetTop;
    const live = this.lines.filter((line) => !line.leaving).reverse();
    for (const { el } of live) el.classList.remove("is-out");
    const tall = live.map(({ el }) => el.firstChild.scrollHeight + 10);
    live.forEach(({ el }, index) => {
      room -= tall[index];
      if (index > 0 && room < 0) el.classList.add("is-out");
    });
  }

  wait(line) {
    clearTimeout(line.timer);
    if (this.resting || line.leaving) return;
    line.timer = setTimeout(() => this.leave(line), Math.max(line.until - performance.now(), 0));
  }

  leave(line) {
    clearTimeout(line.timer);
    line.leaving = true;
    line.el.classList.add("is-leaving");
    line.timer = setTimeout(() => {
      line.el.remove();
      this.lines = this.lines.filter((each) => each !== line);
    }, LEAVING_MS);
    this.wear();
    this.fit();
    this.changed();
  }

  update(view) {
    this.view = view;
    const resting = Boolean(view.watching && view.paused);
    if (resting === this.resting) return this.fit();
    this.resting = resting;
    for (const line of this.lines) {
      line.until = Math.max(line.until, performance.now() + RESUMED_MS);
      this.wait(line);
    }
    this.fit();
  }

  wear() {
    const last = new Map(this.lines.filter((line) => !line.leaving).map((line) => [line.who, line]));
    for (const line of this.lines) {
      const face = last.get(line.who) === line ? this.faceOf(line.who) : null;
      line.el.classList.toggle("is-wearing", Boolean(face));
      if (!face || line.face.dataset.face === face) continue;
      line.face.dataset.face = face;
      line.face.innerHTML = drawFace(face);
    }
  }

  clear() {
    for (const line of this.lines) clearTimeout(line.timer);
    this.lines = [];
    this.resting = false;
    this.list.replaceChildren();
    document.body.classList.remove("talking");
  }
}
