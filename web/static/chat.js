import { initial } from "./people.js";

const MOST_TOLD = 200;
const NEAR_END = 60;

export function clock(date) {
  return [date.getHours(), date.getMinutes()].map((part) => String(part).padStart(2, "0")).join(":");
}

function part(className, text) {
  const el = document.createElement("span");
  el.className = className;
  el.textContent = text;
  return el;
}

export class Chat {
  constructor(list, empty) {
    this.list = list;
    this.empty = empty;
  }

  isEmpty() {
    return !this.list.childElementCount;
  }

  keep(person, tone, text, date = new Date()) {
    const follows = this.list.scrollHeight - this.list.scrollTop - this.list.clientHeight < NEAR_END;
    const row = document.createElement("div");
    row.className = "told";
    const circle = part("circle", initial(person.name));
    circle.style.setProperty("--shade", `${tone}%`);
    circle.setAttribute("aria-hidden", "true");
    row.append(circle, part("told-name", person.name), part("told-time mono", clock(date)), part("told-text", text));
    this.list.append(row);
    while (this.list.childElementCount > MOST_TOLD) this.list.firstElementChild.remove();
    this.empty.hidden = true;
    if (follows) this.toEnd();
  }

  toEnd() {
    this.list.scrollTop = this.list.scrollHeight;
  }

  clear() {
    this.list.replaceChildren();
    this.empty.hidden = false;
  }
}
