import { required } from "../required";
import { c, T, W, H, stroke, cover, even, rounded, scoped, vertical, rgba, ink, paper, box, shadow, type Color } from "../bay-horizon/pen";
import { mark } from "../bay-horizon/mark";
import { swing, smooth, unit, lerp } from "../bay-horizon/time";
import { plate } from "../center-cut/plates";
import type { Photos } from "./film";

export const X = W / 2,
  Y = H / 2,
  red = 0xf04a29;
export const move = (at: number, span: number) => swing((T - at) / span);
export const ramp = (at: number, span: number) => smooth((T - at) / span);
export const solid = (tone: Color) => cover(rgba(tone));
export function logo(x = X, y = Y, w = 176, tone: Color | "sun" = "sun") {
  mark(x, y - (29 * w) / 612, w / 612, tone);
}
export function line(str: string, x: number, y: number, sz: number, tone: Color, weight = 500, space = -0.055) {
  c.save();
  c.font = weight + " " + sz + 'px "Helvetica Neue",Arial,sans-serif';
  c.textAlign = "center";
  c.letterSpacing = sz * space + "px";
  c.fillStyle = rgba(tone);
  const m = c.measureText(str);
  c.fillText(str, x + (m.actualBoundingBoxLeft - m.actualBoundingBoxRight) / 2, y + (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
  c.restore();
}
export function title(str: string, x: number, y: number, sz: number, tone: Color, start: number, end: number) {
  const enter = move(start, 0.43),
    out = ramp(end - 0.27, 0.27);
  if (enter <= 0 || out >= 1) return;
  scoped(() => {
    c.beginPath();
    c.rect(0, y - sz * 0.64, W, sz * 1.28);
    c.clip();
    line(str, x, y + sz * 1.34 * (1 - enter - out), sz, tone);
  });
}
export function sky(t = T) {
  const y = -125 + 100 * Math.sin(t * 1.8);
  cover(vertical(y, H + 150 + y, even(0x17112d, 0x612641, 0xdd432e, 0xff6a37, 0xffbc84, 0xffefda)));
}
export function current(t: number, kind: "coast" | "surf" | "raster" | "signature") {
  scoped(() => {
    c.translate(X, Y);
    c.scale(4 / 3, 4 / 3);
    plate(c, kind, t);
  });
}
// These are the actual content rectangles from the four panes of the same window.
const cells = [
  [228, 54],
  [786, 54],
  [228, 451],
  [786, 451],
] as const;
export function pane(p: Pick<Photos, "hero">, id: number, x: number, y: number, w: number, h: number, zoom = 1) {
  const [left, top] = required(cells[id]);
  const k = Math.max(w / 550, h / 346) * zoom;
  scoped(() => {
    c.beginPath();
    c.rect(x, y, w, h);
    c.clip();
    c.drawImage(p.hero, 2 * left, 2 * top, 1100, 692, x + (w - 550 * k) / 2, y + (h - 346 * k) / 2, 550 * k, 346 * k);
  });
}
export function rings(t: number, tone: Color, a: number) {
  scoped(() => {
    c.translate(X, Y);
    c.rotate(-0.26 + t * 0.14);
    for (let i = 0; i < 35; i++) {
      const phase = (i + t * 7) % 35;
      const shape = new Path2D();
      shape.ellipse(0, 0, 220 + phase * 53, 135 + phase * 24, phase * 0.009, 0, 2 * Math.PI);
      stroke(shape, tone, 1.6, a * Math.min(1, phase / 5, (35 - phase) / 6));
    }
  });
}
export function lockup(pct: number, label: string, w: number, tone: Color, accent: Color | "sun", y = Y) {
  const k = swing(pct);
  c.save();
  c.font = "600 " + w + 'px "Helvetica Neue",Arial,sans-serif';
  c.letterSpacing = -0.055 * w + "px";
  const wide = c.measureText(label).width;
  c.restore();
  const logoWidth = w * 1.03,
    gap = w * 0.215,
    left = X - (logoWidth + wide + gap) / 2;
  const center = lerp(X, left + logoWidth / 2, k);
  logo(center, y, logoWidth, accent);
  scoped(() => {
    c.beginPath();
    c.rect(center + logoWidth / 2, y - w, Math.max(0, (wide + gap * 2) * k), 2 * w);
    c.clip();
    line(label, left + logoWidth + gap + wide / 2 - (1 - k) * w * 0.85, y, w, tone, 600);
  });
}
export function iris(p: Photos, t: number, kind: "open" | "close") {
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
      pane(p, (j + (n === 5 ? 2 : 0)) % 4, (j % 2) * (X + gap / 2), Math.floor(j / 2) * (Y + gap / 2), X - gap / 2, Y - gap / 2, 1.0 + u * 0.028);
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
    for (const j of [0, 1, 2, 3, 4] as const) {
      const d = j - 2;
      const w = 440;
      scoped(() => {
        c.translate(X + d * 486, Y + Math.sin(u * 2 + j) * 38);
        c.rotate(d * 0.095);
        c.clip(rounded(-w / 2, -w * 0.5, w, w, 55));
        const names = ["sun", "moon", "stars", "earth", "diamond"] as const;
        const cx = [1026, 1026, 848, 1026, 1010][j]!;
        c.drawImage(p[names[j]], 2 * cx - 577, 230, 1150, 1150, -w / 2, -w / 2, w, w);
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
    for (const j of [-2, -1, 0, 1, 2])
      for (const i of [-1, 1]) {
        line(["Split View", "Easels", "Spaces", "Library", "Glass"][j + 2]!, X + speed * i * (u - 0.5) * 630 + 1250 * j, Y + i * 527, 274, red, 600);
      }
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
    lockup((T - 2.04) / 0.64, "Bay 1.9", 186, ink, "sun");
  });
  if (s > 0) {
    const gap = (1 - s) * 22;
    for (let j = 0; j < 4; j++) {
      const q = swing((T - 3.47 - 0.032 * j) / 0.41);
      const x = j * 640;
      box(x, lerp(j % 2 === 0 ? -H : H, 0, q), 641 - gap, H, 0, [0xfb7549, 0xf74a25, 0xe64324, red][j]!);
    }
  }
}
export function keys(t: number) {
  const u = swing(t / 0.4),
    v = smooth((t - 0.74) / 0.27);
  if (u === 0 || v >= 1) return;
  scoped(() => {
    c.translate(X, Y + (1 - u) * 220);
    const k = 0.7 + 0.3 * u + v * 1.5;
    c.scale(k, k);
    c.globalAlpha = 1 - v;
    shadow(-421, -150, 842, 300, 66);
    box(-421, -150, 842, 300, 66, ink);
    for (const [i, label] of ["⌘", "T", ""].entries()) {
      const x = (i - 1) * 269,
        y = Math.sin(unit((t - 0.25 - 0.14 * i) / 0.22) * Math.PI) * 17;
      box(x - 127, -128, 254, 265, 47, i === 2 ? 0xb43820 : 0x242329);
      box(x - 127, -131 + y, 254, 249, 47, i === 2 ? red : 0x353439);
      if (i === 2) logo(x, y - 7, 139, paper);
      else line(label, x, y - 7, 115, paper, 500, 0);
    }
  });
}
export function end(p: Photos) {
  if (T < 46) {
    const beat = Math.floor((T - 44) * 4),
      t = (T - 44) * 4 - beat;
    if (beat % 2 === 1) return iris(p, T - 44, "close");
    const id = beat / 2;
    const names = ["sun", "moon", "earth", "stars"] as const;
    solid(ink);
    const k = 1.924 + 0.085 * t;
    const cx = 672;
    c.drawImage(p[required(names[id])], X - cx * k, Y - 405 * k, 1344 * k, 806 * k);
    box(X - 137, Y - 137, 274, 274, 73, ink, 0.94);
    logo(X, Y, 182, paper);
    return;
  }
  solid(ink);
  const k = move(46, 0.47);
  lockup((T - 46.05) / 0.53, "Bay", 142, paper, "sun", Y - 54 * k);
  title("baybrowser.in", X, Y + 116, 66, paper, 46.26, 49);
}
