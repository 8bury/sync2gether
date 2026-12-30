const INK = "#161616";
const RED = "#e5484d";
const BLUE = "#3f8fe0";

const line = (d, width = 6) => `<path d="${d}" fill="none" stroke="${INK}" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round"/>`;
const shape = (d, fill = INK) => `<path d="${d}" fill="${fill}"/>`;
const oval = (x, y, rx, ry, fill = INK) => `<ellipse cx="${x}" cy="${y}" rx="${rx}" ry="${ry}" fill="${fill}"/>`;
const moving = (name, inner) => `<g class="move-${name}">${inner}</g>`;
const HEART = "M0 9C-14 0-11-10-5-9C-2-9 0-6 0-4C0-6 2-9 5-9C11-10 14 0 0 9Z";
const TEAR = "M0-9C3-3 6 0 6 4A6 6 0 0 1-6 4C-6 0-3-3 0-9Z";
const heart = (x) => `<g transform="translate(${x} 42) scale(1.22)">${moving("beat", shape(HEART, RED))}</g>`;
const tear = (x, side) => `<g transform="translate(${x} 55)">${moving(`fall is-${side}`, shape(TEAR, BLUE))}</g>`;

const DRAWN = {
  laugh: moving("shake", line("M22 44Q32 30 42 44") + line("M58 44Q68 30 78 44") + shape("M26 57H74C74 77 63 86 50 86C37 86 26 77 26 57Z") + shape("M38 78C42 72 58 72 62 78C59 83 55 86 50 86C45 86 41 83 38 78Z", RED)),
  cry: line("M22 42Q32 50 42 42") + line("M58 42Q68 50 78 42") + line("M24 30L36 25", 5) + line("M76 30L64 25", 5) + line("M36 76Q50 60 64 76") + tear(29, "left") + tear(71, "right"),
  scare: oval(32, 40, 12, 14, "#fff") + oval(68, 40, 12, 14, "#fff") + moving("tremble", oval(32, 40, 4.6, 5.6) + oval(68, 40, 4.6, 5.6)) + line("M22 20Q30 13 38 17", 5) + line("M78 20Q70 13 62 17", 5) + oval(50, 73, 10, 14),
  love: heart(31) + heart(69) + line("M30 64Q50 84 70 64"),
  doubt: oval(32, 46, 5.5, 5.5) + oval(68, 46, 5.5, 5.5) + line("M22 36H42") + moving("lift", line("M58 27Q68 19 78 27")) + line("M36 74L64 67"),
  sleep: line("M21 48Q31 55 41 48") + line("M59 48Q69 55 79 48") + oval(50, 72, 7, 6) + moving("drift", line("M69 14H81L69 28H81", 5)),
};

export const FACES = [
  ["laugh", "Rir"],
  ["cry", "Chorar"],
  ["scare", "Susto"],
  ["love", "Amor"],
  ["doubt", "Dúvida"],
  ["sleep", "Sono"],
];

export function drawFace(face) {
  return `<svg class="face" viewBox="0 0 100 100" aria-hidden="true">${DRAWN[face] || ""}</svg>`;
}
