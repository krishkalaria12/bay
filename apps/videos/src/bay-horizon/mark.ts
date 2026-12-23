import { T, box, c, dusk1, dusk2, even, fill, headline, measure, mix, orange, paper, rgba, rounded, scoped, text, vertical, type Color } from "./pen";
import { lerp, spring, swing } from "./time";

/** The icon's reflections, in the icon's own units: distance below the waterline, width, opacity. */
export const BARS = [
  { below: 88, width: 612, a: 1 },
  { below: 180, width: 412, a: 0.7 },
  { below: 272, width: 212, a: 0.4 },
];
/** The icon's sun, and the thickness of a reflection. */
export const SUN = 240;
export const BAR = 52;
/** The mark's middle, below its waterline. */
export const MIDDLE = 29;

/** Draws only what is above `y`. */
export function above(y: number, draw: () => void) {
  scoped(() => {
    c.beginPath();
    c.rect(-4000, -4000, 9000, y + 4000);
    c.clip();
    draw();
  });
}

export type Tone = "sun" | Color;

/** The mark at `z` pixels per icon unit, its waterline at `y`. */
export function mark(x: number, y: number, z: number, tone: Tone = "sun") {
  const sun = tone === "sun";
  const shape = new Path2D();
  shape.arc(x, y, SUN * z, Math.PI, 0);
  shape.closePath();
  fill(shape, sun ? vertical(y - SUN * z, y + 300 * z, even(dusk1, dusk2)) : rgba(tone));
  for (const { below, width, a } of BARS) box(x - (width * z) / 2, y + (below - BAR / 2) * z, width * z, BAR * z, 99, sun ? dusk2 : tone, a);
}

/** The app icon, `size` pixels wide. A mark of another size than its own is only seen inside it. */
export function appIcon(tile: Path2D, x: number, y: number, size: number, own = size / 928) {
  const z = size / 928;
  scoped(() => {
    c.translate(x, y);
    c.scale(z, z);
    c.translate(-512, -512);
    fill(tile, vertical(48, 976, even(0xfbf7f0, 0xf1eadf)));
    c.clip(tile);
    c.translate(512, 512);
    c.scale(1 / z, 1 / z);
    mark(0, 48 * own, own);
  });
}

// MARK: Banner

export const CENTER = { x: 1280, y: 720 };
export const HEAD_TEXT = 146;
export const LINE = 238;
const HEAD = 0.25;
const GAP = 46;
const CAPITAL = 0.357;
const KEYS = { zoom: 0.62, width: 694, height: 252, right: 122 };

export type Line = { msg: string; from: number; to: number };
type BannerStyle = {
  color: Color;
  tone: Color;
  /** How far ⌘T has come out of the mark, 0 to 1, and how far down each key is. */
  open?: number;
  down?: readonly [number, number];
  /** Off its place, in pixels. */
  dy?: number;
};

/** Where a line has the mark: its middle and its size. */
function place(lines: readonly Line[], open: number) {
  let width = 0;
  for (const [i, { msg, from }] of lines.entries()) width = lerp(width, measure(msg, HEAD_TEXT), i ? swing((T - from + 0.12) / 0.5) : 1);
  const half = 306 * HEAD;
  const lead = lerp(half, (KEYS.width - KEYS.right) * KEYS.zoom, open);
  const left = CENTER.x - (lead + half + GAP + width) / 2;
  return { x: left + lead, y: LINE - HEAD_TEXT * CAPITAL, text: left + lead + half + GAP };
}

/** One line at the top of the picture for the whole tour. The mark stays; the words after it roll over. */
export function banner(lines: readonly Line[], { color, tone, open = 0, down = [0, 0], dy = 0 }: BannerStyle) {
  const { x, y, text: start } = place(lines, open);
  const come = spring(T - lines[0]!.from + 0.06, 0.5, 0.8);
  if (come <= 0) return;
  scoped(() => {
    c.translate(0, dy);
    if (open > 0) keys(x, y, KEYS.zoom, down, open);
    const z = lerp(HEAD, 0.25 * KEYS.zoom, open) * come;
    mark(x, y - MIDDLE * z, z, mix(tone, paper, open * 3));
    for (const { msg, from, to } of lines) headline(msg, start, LINE, HEAD_TEXT, from, to, { color, anchor: 0 });
  });
}

/** The banner's mark on its own way to the middle of the picture. */
export function leaving(lines: readonly Line[], e: number, z: number, tone: Color) {
  const at = place(lines, 0);
  const size = lerp(HEAD, z, e);
  mark(lerp(at.x, CENTER.x, e), lerp(at.y, CENTER.y, e) - MIDDLE * size, size, tone);
}

/** ⌘ and T come out from behind the tile at their right end. In Center Cut's units, about the tile's middle. */
function keys(x: number, y: number, z: number, down: readonly [number, number], open: number) {
  scoped(() => {
    c.translate(x, y);
    c.scale(z, z);
    const left = lerp(-99, KEYS.right - KEYS.width, open);
    const [right, half] = [lerp(99, KEYS.right, open), lerp(99, KEYS.height / 2, open)];
    const slab = rounded(left, -half, right - left, 2 * half, lerp(31, 52, open));
    fill(slab, rgba(0x151419), open * 4);
    scoped(() => {
      c.clip(slab);
      for (const [j, label] of ["⌘", "T"].entries()) {
        const at = j ? -227 : -448;
        const drop = down[j]! * 10;
        box(at - 98, -95, 197, 196, 29, 0x080809);
        box(at - 96, -100 + drop, 193, 184, 28, down[j]! < 0.45 ? 0x37363b : 0x232227);
        text(label, at, -8 + drop + (j ? 35 : 40), j ? 97 : 134, { color: 0xffffff, anchor: 0.5, face: j ? "medium" : "keys" });
      }
    });
    box(-99, -99, 198, 198, 31, orange, open * 4);
  });
}

export const pressed = (t: number) => spring(t, 0.09, 0.4) * (1 - spring(t - 0.13, 0.16, 0.4));
