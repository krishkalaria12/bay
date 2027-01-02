import { required } from "../required";
import { c, T, W, H, ink, paper, box, rounded, scoped, shadow, stroke, circle, vertical, cover, rgba } from "../bay-horizon/pen";
import { arrow } from "../bay-horizon/footage";
import { swing, lerp, unit } from "../bay-horizon/time";
import { X, Y, red, move, ramp, title, sky, solid } from "../bay-1.9/design";
import { opening, cutaway, languages, end } from "./design";
import tracks from "./pointer.json";

export const PHOTOS = [
  ...(["hero", "whirl", "deep", "eclipse", "sun", "earth", "moon", "stars"] as const),
  ...(["nord", "catppuccin", "paper", "terminal"] as const),
  ...(["lang-en", "lang-ja", "lang-es", "lang-hi", "lang-fr", "lang-de", "lang-pt-BR"] as const),
] as const;
export type Photos = Record<(typeof PHOTOS)[number], ImageBitmap>;
export type Take = "looks" | "preview" | "preview-settings" | "type" | "archive" | "search";
export type Frames = Partial<Record<Take, HTMLCanvasElement>>;
type Key = [number, number];
type Camera = [number, number, number]; // Left, top and pixels per point.

// The music clock against each recording's own: [edit, source] in seconds.
const CUTS: { from: number; to: number; takes: Take[]; keys: Key[] }[] = [
  {
    from: 4,
    to: 12,
    takes: ["looks"],
    keys: [
      [4, 1.05],
      [6, 2.38],
      [7.5, 4.25],
      [9, 6.2],
      [10.5, 8.13],
      [12, 9.7],
    ],
  },
  {
    from: 12,
    to: 16.75,
    takes: ["preview", "preview-settings"],
    keys: [
      [12, 1.3],
      [13, 2.2],
      [14.3, 3.9],
      [15.1, 4.98],
      [16, 6.17],
      [16.75, 6.95],
    ],
  },
  // Each change of scale is cut past the frames where the page still has its old size.
  {
    from: 19,
    to: 24.5,
    takes: ["type"],
    keys: [
      [19, 1],
      [20, 1.79],
      [20.75, 2.68],
      [21.5, 3.59],
      [22.25, 4.5],
      [22.74, 5.34],
      [22.75, 5.5],
      [23.49, 6.23],
      [23.5, 6.46],
      [24.5, 7.3],
    ],
  },
  {
    from: 24.5,
    to: 29,
    takes: ["archive"],
    keys: [
      [24.5, 1.1],
      [26, 2.4],
      [27.2, 3.6],
      [28, 4.17],
      [29, 5.1],
    ],
  },
  {
    from: 29,
    to: 34,
    takes: ["search"],
    keys: [
      [29, 0.9],
      [29.35, 1.2],
      [31, 2.72],
      [31.6, 3.12],
      [33, 4.67],
      [34, 5.67],
    ],
  },
];

function value(t: number, rows: Key[]) {
  let i = 0;
  while (i < rows.length - 2 && required(rows[i + 1])[0] < t) i++;
  const [a, x] = required(rows[i]),
    [b, y] = required(rows[i + 1]);
  return lerp(x, y, unit((t - a) / (b - a)));
}
/** The recordings on screen at a time in the edit, and the second each one is at. */
export function sourceAt(t: number) {
  const cut = CUTS.find((cut) => t >= cut.from && t < cut.to);
  return cut && { takes: cut.takes, time: value(t, cut.keys) };
}
// Camera moves, exposed over several passes.
export const TRAVEL: Key[] = [
  [3.47, 3.95],
  [4.03, 4.49],
  [6.05, 6.75],
  [11.45, 11.97],
  [12.03, 12.55],
  [13.25, 13.95],
  [16.2, 16.75],
  [16.77, 17.5],
  [18.49, 18.96],
  [19.03, 19.55],
  [24.53, 25],
  [30.05, 30.75],
  [32.95, 33.6],
  [34.03, 37.9],
];

const full = (k: number, dy = 0): Camera => [X - 672 * k, Y - 403 * k + dy, k];
function compose(keys: [number, Camera][]): Camera {
  let i = 0;
  while (i < keys.length - 2 && T > required(keys[i + 1])[0]) i++;
  const [start, a] = required(keys[i]),
    [stop, b] = required(keys[i + 1]);
  const k = swing((T - start) / (stop - start));
  return [lerp(a[0], b[0], k), lerp(a[1], b[1], k), lerp(a[2], b[2], k)];
}
/** Puts the traffic lights back where a recorded window shows the capture indicator. */
function lights(pic: CanvasImageSource, x: number, y: number, sample: [number, number]) {
  scoped(() => {
    c.clip(rounded(x - 36, y - 13.5, 72, 27, 9));
    c.drawImage(pic, ...sample, 1, 1, x - 40, y - 20, 80, 40);
  });
  for (const [i, tone] of [0xff5e57, 0xfebc2e, 0x28c840].entries()) {
    box(x - 29.5 + i * 23, y - 6.5, 13, 13, 7, tone);
    stroke(circle(x - 23 + i * 23, y, 6.3), ink, 0.5, 0.16);
  }
}
function screen(pic: CanvasImageSource, [x, y, k]: Camera, wide: number, tall: number, over: () => void) {
  const w = k * wide,
    h = k * tall,
    r = 19 * k;
  if (x > 0 || y > 0 || x + w < W || y + h < H) shadow(x, y, w, h, r);
  scoped(() => {
    c.clip(rounded(x, y, w, h, r));
    c.drawImage(pic, x, y, w, h);
    c.translate(x, y);
    c.scale(k, k);
    over();
  });
}
/** The main window; `grown` is how far Interface scale has moved its controls, 0 to 1. */
function windowShot(pic: HTMLCanvasElement | undefined, cam: Camera, grown = 0) {
  const frame = required(pic);
  screen(frame, cam, 1344, 806, () => lights(frame, 48 + 6 * grown, 27 + 7 * grown, [18, 52]));
}
function cursor(name: keyof typeof tracks, [x, y, k]: Camera, out: number) {
  const time = required(sourceAt(T)).time;
  const track = tracks[name];
  const fade = 1 - ramp(out, 0.25);
  if (fade <= 0) return;
  const j = Math.max(
    0,
    track.findLastIndex((row) => required(row[0]) <= time),
  );
  const [t0, x0, y0, down] = required(track[j]) as [number, number, number, number];
  const [t1, x1, y1] = (track[j + 1] ?? [t0, x0, y0]) as [number, number, number];
  const q = unit((time - t0) / Math.max(0.001, t1 - t0));
  const px = x + lerp(x0, x1, q) * k,
    py = y + lerp(y0, y1, q) * k;
  scoped(() => {
    c.globalAlpha = fade;
    if (down) stroke(circle(px, py, 14 * k), 0xfff8df, 2, 0.51 * fade);
    arrow(px, py, k * (down ? 1.4 : 1.6));
  });
}

function looks(v: Frames) {
  solid(red);
  const cam = compose([
    [4, [320, 1560, 1.43]],
    [4.68, full(1.43, 94)],
    [6, full(1.47, 85)],
    [6.85, [1350, 120, 3.5]],
    [12, [1326, 52, 3.6]],
  ]);
  windowShot(v.looks, cam);
  title("New looks for Bay", X, 112, 105, paper, 4.02, 6.05);
  for (const [name, from, to] of [
    ["Nord", 6.5, 7.5],
    ["Catppuccin", 7.5, 9],
    ["Paper", 9, 10.5],
    ["Terminal", 10.5, 11.75],
  ] as const)
    title(name, 675, Y, 196, paper, from, to);
  if (T > 11.45)
    scoped(() => {
      const r = move(11.45, 0.55);
      c.clip(rounded(X - 1600 * r, Y - 960 * r, 3200 * r, 1920 * r, 480 * (1 - r)));
      sky();
    });
}
function preview(v: Frames) {
  sky();
  const cam = compose([
    [12, [320, 1560, 1.43]],
    [12.55, full(1.43, 92)],
    [13.25, full(1.46, 86)],
    [14, [52, -262, 2.6]],
    [16.15, [34, -284, 2.66]],
    [16.75, full(1.6)],
  ]);
  windowShot(v.preview, cam);
  // Settings is a window of its own. Both were filmed through the same steps.
  const [x, y, k] = cam;
  const settings: Camera = [x + 262 * k, y + 84 * k, k];
  const pic = required(v["preview-settings"]);
  screen(pic, settings, 820, 640, () => lights(pic, 39, 16.5, [20, 90]));
  cursor("settings", settings, 16.2);
  title("Preview before you apply", X, 108, 100, paper, 12.05, 13.6);
}
function type(v: Frames) {
  sky();
  const cam = compose([
    [19, [250, 1560, 3.1]],
    [19.6, [250, 350, 3.1]],
    [24.5, [236, 334, 3.14]],
  ]);
  const grown = value(required(sourceAt(T)).time, [
    [5.34, 0],
    [5.5, 0.42],
    [6.23, 0.42],
    [6.46, 1],
  ]);
  windowShot(v.type, cam, grown);
  title("Pick the font Bay uses", X, 178, 120, paper, 19.05, 22.7);
  title("Make everything bigger", X, 178, 120, paper, 22.7, 24.6);
  for (const [name, from, to] of [
    ["Rounded", 20, 20.75],
    ["Serif", 20.75, 21.5],
    ["Mono", 21.5, 22.25],
    ["System", 22.25, 22.85],
    ["110%", 22.85, 23.5],
    ["125%", 23.5, 24.7],
  ] as const)
    title(name, 1770, 930, 190, paper, from, to);
}
function archive(v: Frames) {
  solid(red);
  const cam = compose([
    [24.5, [2700, -400, 3.06]],
    [25.05, [1430, -404, 3.06]],
    [29, [1410, -424, 3.12]],
  ]);
  windowShot(v.archive, cam);
  cursor("archive", cam, 26.6);
  title("Archive old tabs", 715, Y, 142, paper, 24.6, 27.45);
  title("Undo brings", 715, Y - 78, 142, paper, 27.9, 29.3);
  title("them back", 715, Y + 78, 142, paper, 27.96, 29.3);
}
function search(v: Frames) {
  sky();
  const cam = compose([
    [29, full(1.43, 92)],
    [30, full(1.47, 84)],
    [30.8, [X - 672 * 2.95, -262, 2.95]],
    [32.9, [X - 672 * 3.03, -276, 3.03]],
    [33.65, full(1.6)],
    [34, full(1.63)],
  ]);
  windowShot(v.search, cam);
  title("Search every Space", X, 108, 100, paper, 28.98, 30.2);
  const mask = move(30.7, 0.38) * (1 - ramp(32.8, 0.28));
  if (mask > 0)
    cover(
      vertical(0, 404, [
        [0, rgba(ink, 0.96)],
        [0.42, rgba(ink, 0.79)],
        [1, rgba(ink, 0)],
      ]),
      mask,
      404,
    );
  title("Jump to any tab", X, 137, 104, paper, 30.75, 32.95);
}
export function draw(p: Photos, v: Frames) {
  if (T < 4) return opening(p);
  if (T < 12) return looks(v);
  if (T < 16.75) return preview(v);
  if (T < 19) return cutaway(p);
  if (T < 24.5) return type(v);
  if (T < 29) return archive(v);
  if (T < 34) return search(v);
  if (T < 38) return languages(p);
  end(p);
}
