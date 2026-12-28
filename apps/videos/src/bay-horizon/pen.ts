import { lerp, spring, unit } from "./time";

// The canvas and clock of the pass being drawn. A frame is exposed over several passes: `T` moves
// with each one, while cuts, footage and counters latch to the frame's own time, `TF`.
export let c: CanvasRenderingContext2D;
export let T = 0;
export let TF = 0;

export function aim(context: CanvasRenderingContext2D, pass: number, frame: number) {
  c = context;
  T = pass;
  TF = frame;
}

export const W = 2560;
export const H = 1440;

/** 0xRRGGBB */
export type Color = number;
// The Center Cut palette.
export const paper: Color = 0xfff9ef;
export const ink: Color = 0x100f10;
export const orange: Color = 0xf65225;
export const peach: Color = 0xffe3c4;
export const dusk1: Color = 0xf47b4c;
export const dusk2: Color = 0xe5582f;
export const white: Color = 0xffffff;
export const black: Color = 0x000000;

const channels = (color: Color) => [(color >> 16) & 255, (color >> 8) & 255, color & 255] as const;
export const rgba = (color: Color, a = 1) => `rgba(${channels(color).join(",")},${unit(a)})`;

export function mix(a: Color, b: Color, k: number): Color {
  const [from, to] = [channels(a), channels(b)];
  return from.reduce((sum, v, i) => (sum << 8) | Math.round(lerp(v, to[i]!, unit(k))), 0);
}

export function scoped(draw: () => void) {
  c.save();
  draw();
  c.restore();
}

// MARK: Shapes

export function rounded(x: number, y: number, w: number, h: number, r: number) {
  const path = new Path2D();
  path.roundRect(x, y, w, h, Math.max(0, Math.min(r, w / 2, h / 2)));
  return path;
}

export function circle(x: number, y: number, r: number) {
  const path = new Path2D();
  path.arc(x, y, Math.max(r, 0), 0, 2 * Math.PI);
  return path;
}

export type Fill = string | CanvasGradient;

export function fill(path: Path2D, style: Fill, a = 1) {
  const alpha = c.globalAlpha;
  c.globalAlpha = alpha * unit(a);
  c.fillStyle = style;
  c.fill(path);
  c.globalAlpha = alpha;
}

export function stroke(path: Path2D, color: Color, width: number, a = 1) {
  c.strokeStyle = rgba(color, a);
  c.lineWidth = width;
  c.lineCap = "round";
  c.lineJoin = "round";
  c.stroke(path);
}

export const box = (x: number, y: number, w: number, h: number, r: number, color: Color, a = 1) => fill(rounded(x, y, w, h, r), rgba(color, a));

export function cover(style: Fill, a = 1, h = H) {
  c.globalAlpha = unit(a);
  c.fillStyle = style;
  c.fillRect(0, 0, W, h);
  c.globalAlpha = 1;
}

/** Only the blur of a shape: the shape itself is drawn far off the canvas. Shadows ignore the transform, so it is applied here. */
export function blurred(path: Path2D, color: Color, a: number, sigma: number, { dy = 0, width = 0 } = {}) {
  const far = 12000;
  const { a: scale } = c.getTransform();
  scoped(() => {
    c.shadowColor = rgba(color, a);
    c.shadowBlur = 2 * sigma * scale;
    c.shadowOffsetX = far * scale;
    c.shadowOffsetY = dy * scale;
    c.translate(-far, 0);
    if (width) stroke(path, black, width);
    else fill(path, "#000");
  });
}

export function shadow(x: number, y: number, w: number, h: number, r: number, a = 1) {
  const path = rounded(x, y, w, h, r);
  blurred(path, 0x1a0f08, 0.24 * a, 52, { dy: 46 });
  blurred(path, 0x1a0f08, 0.16 * a, 10, { dy: 9 });
}

export type Stops = readonly (readonly [number, string])[];
export const even = (...colors: Color[]): Stops => colors.map((color, i) => [i / (colors.length - 1), rgba(color)]);

export function gradient(shape: CanvasGradient, stops: Stops) {
  for (const [at, color] of stops) shape.addColorStop(at, color);
  return shape;
}
export const vertical = (y0: number, y1: number, stops: Stops) => gradient(c.createLinearGradient(0, y0, 0, y1), stops);

// MARK: Type

const FACES = {
  medium: { css: '500 {}px "Helvetica Neue"', track: -0.037 },
  bold: { css: '600 {}px "Helvetica Neue"', track: -0.037 },
  plain: { css: '400 {}px "Helvetica Neue"', track: -0.012 },
  keys: { css: '500 {}px "Apple Symbols"', track: 0 },
};
export type Face = keyof typeof FACES;

function setFont(face: Face, size: number) {
  c.font = FACES[face].css.replace("{}", String(size));
}

const widths = new Map<string, number[]>();

/** Letters are placed one by one, kerned, so a line keeps its spacing while they move. */
function advances(msg: string, size: number, face: Face) {
  const key = `${face} ${size} ${msg}`;
  let found = widths.get(key);
  if (!found) {
    setFont(face, size);
    const letters = Array.from(msg);
    const reach = letters.map((_, i) => c.measureText(letters.slice(0, i + 1).join("")).width);
    found = reach.map((w, i) => w - (reach[i - 1] ?? 0) + size * FACES[face].track);
    widths.set(key, found);
  }
  return found;
}

export const measure = (msg: string, size: number, face: Face = "medium") =>
  advances(msg, size, face).reduce((sum, w) => sum + w, 0) - (msg ? size * FACES[face].track : 0);

type TextStyle = { color?: Color; face?: Face; anchor?: number; a?: number };

export function text(msg: string, x: number, y: number, size: number, { color = ink, face = "medium", anchor = 0, a = 1 }: TextStyle = {}) {
  if (a <= 0 || !msg) return;
  const steps = advances(msg, size, face);
  let pen = x - measure(msg, size, face) * anchor;
  setFont(face, size);
  c.fillStyle = rgba(color, a);
  for (const [i, letter] of Array.from(msg).entries()) {
    c.fillText(letter, pen, y);
    pen += steps[i]!;
  }
}

type HeadlineStyle = {
  color?: Color;
  face?: Face;
  anchor?: number;
  gap?: number;
  /** When each letter rises, in place of one after another from `t0`. */
  starts?: readonly number[];
};

/** Letters come up out of their own baseline one after another between `t0` and `t1`, and leave the same way. */
export function headline(
  msg: string,
  x: number,
  y: number,
  size: number,
  t0: number,
  t1: number,
  { color = ink, face = "medium", anchor = 0.5, gap = 0.014, starts }: HeadlineStyle = {},
) {
  if (T < t0 || T > t1 + 0.5) return;
  const steps = advances(msg, size, face);
  const letters = Array.from(msg);
  let pen = x - measure(msg, size, face) * anchor;
  scoped(() => {
    c.beginPath();
    c.rect(0, y - size * 0.98, W, size * 1.27);
    c.clip();
    setFont(face, size);
    c.fillStyle = rgba(color);
    for (const [i, letter] of letters.entries()) {
      const from = starts?.[i] ?? t0 + i * Math.min(gap, 0.3 / letters.length);
      const up = spring(T - from, 0.5, 0.8);
      const out = unit((T - t1 - i * Math.min(0.006, 0.12 / letters.length)) / 0.2);
      const dy = (1 - up - out * out) * size * 1.15;
      if (letter !== " " && Math.abs(dy) < size * 1.12) c.fillText(letter, pen, y + dy);
      pen += steps[i]!;
    }
  });
}
