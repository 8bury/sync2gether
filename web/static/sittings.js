const STORE = "sync2gether.sessions";
const MAX_SITTINGS = 5;
const WORTH_KEEPING = 60;
const CREDITS = 0.04;
const KEEP_MS = 15_000;
const MAX_COMPANY = 12;
const DAY_MS = 86_400_000;
const WEEKDAYS = ["Domingo", "Segunda", "Terça", "Quarta", "Quinta", "Sexta", "Sábado"];
const MONTHS = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];

export function today(at = new Date()) {
  return Math.floor((at.getTime() - at.getTimezoneOffset() * 60_000) / DAY_MS);
}

export function dayLabel(day, now) {
  const ago = now - day;
  if (ago <= 0) return "Hoje";
  if (ago === 1) return "Ontem";
  const date = new Date(day * DAY_MS);
  return ago < 7 ? WEEKDAYS[date.getUTCDay()] : `${date.getUTCDate()} de ${MONTHS[date.getUTCMonth()]}`;
}

function valid(entry) {
  return Boolean(entry)
    && Number.isSafeInteger(entry.id)
    && typeof entry.name === "string"
    && Number.isFinite(entry.position)
    && entry.position >= 0
    && Number.isFinite(entry.duration)
    && Number.isSafeInteger(entry.day)
    && Array.isArray(entry.people)
    && entry.people.every((name) => typeof name === "string");
}

export class Sittings {
  constructor(storage) {
    this.storage = storage;
    this.current = null;
    this.keptAt = 0;
  }

  list() {
    try {
      const saved = JSON.parse(this.storage.getItem(STORE) || "[]");
      return Array.isArray(saved) ? saved.filter(valid).slice(0, MAX_SITTINGS) : [];
    } catch {
      return [];
    }
  }

  save(list) {
    try {
      if (list.length) this.storage.setItem(STORE, JSON.stringify(list.slice(0, MAX_SITTINGS)));
      else this.storage.removeItem(STORE);
    } catch {}
  }

  forget(id) {
    this.save(this.list().filter((entry) => entry.id !== id));
  }

  open(name, resumed, now) {
    this.keep(now);
    const id = Math.max(0, ...this.list().map((entry) => entry.id), this.current?.id || 0) + 1;
    this.current = resumed
      ? { ...resumed, name }
      : { id, name, position: 0, duration: 0, day: today(), people: [] };
    this.keptAt = now;
  }

  note({ position, duration, people }, now) {
    if (!this.current || !(duration > 0)) return;
    Object.assign(this.current, { position, duration, day: today() });
    for (const name of people) {
      if (this.current.people.length < MAX_COMPANY && !this.current.people.includes(name)) this.current.people.push(name);
    }
    if (now - this.keptAt >= KEEP_MS) this.keep(now);
  }

  keep(now) {
    const current = this.current;
    if (!current) return;
    this.keptAt = now;
    const old = this.list();
    if (current.position < WORTH_KEEPING && !old.some((entry) => entry.id === current.id)) return;
    const rest = old.filter((entry) => entry.id !== current.id);
    const over = current.duration > 0 && current.position >= current.duration * (1 - CREDITS);
    this.save(over ? rest : [current, ...rest]);
  }

  close(now) {
    this.keep(now);
    this.current = null;
  }
}
