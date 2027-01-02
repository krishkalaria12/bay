import { required } from "../required";
import { c, T, H, box, ink, paper, rounded, scoped, shadow } from "../bay-horizon/pen";
import { lerp, swing } from "../bay-horizon/time";
import { X, Y, current, line, lockup, logo, move, pane, ramp, red, rings, sky, solid, title } from "../bay-1.9/design";
import type { Photos } from "./film";

/** The release named on screen. */
const VERSION = "1.10";
const PAGES = ["whirl", "moon", "stars", "earth", "eclipse"] as const;
const LOOKS = ["nord", "catppuccin", "paper", "terminal"] as const;
// Each language's Settings sidebar, with its width in points.
const LANGUAGES = [
  ["en", 222],
  ["ja", 286],
  ["es", 286],
  ["hi", 286],
  ["fr", 286],
  ["de", 286],
  ["pt-BR", 286],
] as const;

/** One beat of the montage around the centered mark. */
function iris(p: Photos, t: number, kind: "open" | "close") {
  const id = Math.floor(t * 4),
    u = t * 4 - id,
    flip = kind === "close";
  const n = flip ? 7 - id : id;
  if (n === 0) {
    sky(t);
    rings(t, paper, 0.32);
    logo(X, Y, 196 + u * 26, paper);
  } else if (n === 1 || n === 5) {
    const gap = 12 + 24 * u;
    solid(ink);
    for (let j = 0; j < 4; j++)
      pane(p, (j + (n === 5 ? 2 : 0)) % 4, (j % 2) * (X + gap / 2), Math.floor(j / 2) * (Y + gap / 2), X - gap / 2, Y - gap / 2, 1 + u * 0.028);
    box(X - 145, Y - 145, 290, 290, 80, n === 1 ? paper : red);
    logo(X, Y, 182, n === 1 ? "sun" : paper);
  } else if (n === 2) {
    current(0.25 * u, "surf");
    logo(X, Y, 190, ink);
  } else if (n === 3) {
    solid(red);
    rings(t, ink, 0.52);
    logo(X, Y, 180, paper);
  } else if (n === 4) {
    solid(ink);
    for (const [j, name] of PAGES.entries()) {
      const d = j - 2,
        w = 440;
      scoped(() => {
        c.translate(X + d * 486, Y + Math.sin(u * 2 + j) * 38);
        c.rotate(d * 0.095);
        c.clip(rounded(-w / 2, -w * 0.5, w, w, 55));
        const cx = required([945, 1026, 848, 1026, 800][j]);
        c.drawImage(p[name], 2 * cx - 577, 230, 1150, 1150, -w / 2, -w / 2, w, w);
      });
    }
    box(X - 228, Y - 261, 456, 522, 42, red);
    logo(X, Y, 189, paper);
  } else if (n === 6) {
    current(0.3 * u, "raster");
    logo(X, Y, 192, paper);
  } else {
    solid(paper);
    const speed = flip ? -1 : 1;
    for (const [j, word] of ["Mods", "Search", "Fonts", "Archive", "Languages"].entries())
      for (const i of [-1, 1]) line(word, X + speed * i * (u - 0.5) * 630 + 1250 * (j - 2), Y + i * 527, 274, red, 600);
    logo(X, Y, 192);
  }
}

export function opening(p: Photos) {
  if (T < 2) return iris(p, T, "open");
  solid(paper);
  const s = move(3.45, 0.55);
  scoped(() => {
    c.translate(X, Y);
    const k = 1 - 0.09 * ramp(3.32, 0.22) + s * 3;
    c.scale(k, k);
    c.translate(-X, -Y);
    lockup((T - 2.04) / 0.64, "Bay " + VERSION, 186, ink, "sun");
  });
  if (s <= 0) return;
  const gap = (1 - s) * 22;
  for (const [j, tone] of [0xfb7549, 0xf74a25, 0xe64324, red].entries()) {
    const q = swing((T - 3.47 - 0.032 * j) / 0.41);
    box(j * 640, lerp(j % 2 === 0 ? -H : H, 0, q), 641 - gap, H, 0, tone);
  }
}

/** The four whole-window looks, side by side. */
export function cutaway(p: Photos) {
  const t = T - 16.75;
  solid(ink);
  for (const [j, name] of LOOKS.entries()) {
    const k = move(16.75 + 0.098 * j, 0.58),
      shut = move(18.46 + 0.055 * j, 0.42);
    const gap = 8;
    const y = lerp(j % 2 ? H : -H, 0, k) + (j % 2 ? -H : H) * shut;
    scoped(() => {
      c.clip(rounded(j * 640 + gap / 2, y, 640 - gap, H, 20));
      const z = ((1.05 + 0.06 * t) * H) / 768;
      c.drawImage(p[name], j * 640 - 8 * z, y - 14 * z, 1344 * z, 806 * z);
    });
  }
  const a = move(17.03, 0.52) * (1 - move(18.49, 0.45));
  scoped(() => {
    c.translate(X, Y);
    c.scale(a, a);
    box(-850, -134, 1700, 268, 140, paper);
    line("Eight mods come with Bay", 0, -4, 133, ink);
  });
}

/** Settings in seven languages, passing by. */
export function languages(p: Photos) {
  solid(red);
  const k = 2.05,
    gap = 44;
  const h = 372 * k;
  let x = lerp(2700, 190, move(34, 0.75)) - 2130 * swing((T - 34.7) / 3);
  const cards = LANGUAGES.map(([code, wide], j) => {
    const card = { code, x, y: 420 + (1 - move(34.02 + 0.05 * j, 0.6)) * 500, w: wide * k };
    x += card.w + gap;
    return card;
  });
  // Every shadow first, so none falls on the card before it.
  for (const { x, y, w } of cards) shadow(x, y, w, h, 17 * k);
  for (const { code, x, y, w } of cards)
    scoped(() => {
      c.clip(rounded(x, y, w, h, 17 * k));
      c.drawImage(p[`lang-${code}`], 0, 0, (w / k) * 2, 744, x, y, w, h);
    });
  title("Menus in seven languages", X, 205, 118, paper, 34.05, 38);
}

export function end(p: Photos) {
  if (T < 40) {
    const beat = Math.floor((T - 38) * 4),
      t = (T - 38) * 4 - beat;
    if (beat % 2 === 1) return iris(p, T - 38, "close");
    solid(ink);
    const k = 1.924 + 0.085 * t;
    c.drawImage(p[required((["whirl", "earth", "deep", "sun"] as const)[beat / 2])], X - 672 * k, Y - 405 * k, 1344 * k, 806 * k);
    box(X - 137, Y - 137, 274, 274, 73, ink, 0.94);
    logo(X, Y, 182, paper);
    return;
  }
  solid(ink);
  const k = move(40, 0.47);
  lockup((T - 40.05) / 0.53, "Bay", 142, paper, "sun", Y - 54 * k);
  title("baybrowser.in", X, Y + 116, 66, paper, 40.26, 43);
}
