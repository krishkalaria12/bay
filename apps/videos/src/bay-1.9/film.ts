import { required } from "../required";
import { c, T, W, H, ink, paper, box, rounded, scoped, shadow, stroke, circle, vertical, cover, rgba } from "../bay-horizon/pen";
import { arrow } from "../bay-horizon/footage";
import { swing, lerp, unit } from "../bay-horizon/time";
import { X, Y, red, move, ramp, line, title, logo, opening, sky, solid, keys, end, pane, current } from "./design";
import tracks from "./pointer.json";

export type Photos = Record<"sun" | "moon" | "earth" | "stars" | "diamond" | "hero" | "sidebar", ImageBitmap>;
export type Take = "split" | "glass" | "easel" | "media" | "transfer" | "command";
type Key = [number, number];
type Camera = [number, number, number]; // Left, top and pixels per point.
const full = (k: number, dy = 0): Camera => [X - 672 * k, Y - 403 * k + dy, k];
function value(t: number, rows: Key[]) {
  let i = 0;
  while (i < rows.length - 2 && required(rows[i + 1])[0] < t) i++;
  const [a, x] = required(rows[i]),
    [b, y] = required(rows[i + 1]);
  return lerp(x, y, unit((t - a) / (b - a)));
}
// Map the music clock to each recording. Keep every release and its resulting layout together.
export function sourceAt(t: number): [Take, number] | undefined {
  if (t >= 4 && t < 8) return ["glass", t - 4];
  if (t >= 8.84 && t < 16.75)
    return [
      "command",
      value(t, [
        [8.84, 0.72],
        [12.92, 4.8],
        [13.56, 5.35],
        // Cut the empty compositor frame between the two live pages.
        [15.2, 373 / 60],
        [15.2 + 1 / 60, 375 / 60],
        [16.75, 7.78],
      ]),
    ];
  if (t >= 19 && t < 28)
    return [
      "split",
      value(t, [
        [19, 0.82],
        [19.48, 1.16],
        [20.5, 2.13],
        [21.4, 3.78],
        [22.5, 4.86],
        [23.4, 5.8],
        [24.5, 6.91],
        [25.45, 8.13],
        [26.44, 9.08],
        [27.46, 10.97],
        [28, 11.64],
      ]),
    ];
  if (t >= 29 && t < 34)
    return [
      "easel",
      value(t, [
        [29, 0.12],
        [30, 1.08],
        [31.38, 2.49],
        [32.5, 3.86],
        [34, 5.04],
      ]),
    ];
  if (t >= 34 && t < 38)
    return [
      "media",
      value(t, [
        [34, 0],
        [35.14, 0.54],
        [36, 1.61],
        [38, 3.93],
      ]),
    ];
  if (t >= 38.85 && t < 44)
    return [
      "transfer",
      value(t, [
        [38.85, 1.31],
        [39.88, 2.33],
        [41.55, 3.86],
        [42.35, 4.17],
        [44, 4.91],
      ]),
    ];
}
function tween(a: Camera, b: Camera, k: number): Camera {
  return [lerp(a[0], b[0], k), lerp(a[1], b[1], k), lerp(a[2], b[2], k)];
}
function compose(keys: [number, Camera][]) {
  let i = 0;
  while (i < keys.length - 2 && T > required(keys[i + 1])[0]) i++;
  const [start, a] = required(keys[i]),
    [end, b] = required(keys[i + 1]);
  return tween(a, b, swing((T - start) / (end - start)));
}
function pointerSample(row: number[] | undefined): [number, number, number, number] {
  const [time, x, y, pressed] = required(row);
  return [required(time), required(x), required(y), required(pressed)];
}
function cursor(name: keyof typeof tracks, time: number, x: number, y: number, k: number) {
  const tr = tracks[name];
  const offset = name === "split" ? 0.694 : name === "transfer" ? 0.6 : 0.367;
  const t = time - offset;
  const j = Math.max(
    0,
    tr.findLastIndex((q) => required(q[0]) <= t),
  );
  const a = pointerSample(tr[j]),
    b = pointerSample(tr[j + 1] ?? a);
  const q = unit((t - a[0]) / Math.max(0.001, b[0] - a[0]));
  const px = x + lerp(a[1], b[1], q) * k,
    py = y + lerp(a[2], b[2], q) * k;
  const fade = name === "easel" ? 1 - ramp(32.32, 0.22) : name === "transfer" ? 1 - ramp(42.05, 0.32) : 1 - ramp(27.04, 0.42);
  if (fade <= 0) return;
  scoped(() => {
    c.globalAlpha = fade;
    if (a[3]) stroke(circle(px, py, 14 * k), 0xfff8df, 2, 0.51 * fade);
    arrow(px, py, k * (a[3] ? 1.4 : 1.6));
  });
}
function windowShot(pic: CanvasImageSource, cam: Camera, sidebar?: ImageBitmap) {
  const [x, y, k] = cam,
    w = k * 1344,
    h = k * 806,
    r = 17 * k;
  if (x > 0 || y > 0 || x + w < W || y + h < H) shadow(x, y, w, h, r);
  const source = sourceAt(T);
  scoped(() => {
    c.clip(rounded(x, y, w, h, r));
    c.drawImage(pic, x, y, w, h);
    if (!source) return;
    const [name, s] = source;
    if (name === "transfer" || name === "command") return;
    c.translate(x, y);
    c.scale(k, k);
    if (sidebar) {
      // Slide a crop of the settled panel over the moving page, then hand
      // back to the recording once the native glass and controls align.
      const dx = -234 * (1 - ramp(5.24, 0.42));
      if (dx <= -234) return;
      c.translate(dx, 0);
      if (s < 1.95) c.drawImage(sidebar, 0, 0, 234, 806);
      c.translate(6, 6);
    }
    // Restore the traffic lights under the screen recording indicator.
    if (name !== "media" || s < 0.58 || s >= 1.38) {
      c.clip(rounded(12, 13, 71, 27, 9));
      c.drawImage(sidebar ?? pic, 18, 52, 1, 1, 0, 0, 100, 60);
      for (const [i, col] of [0xff5e57, 0xfebc2e, 0x28c840].entries()) {
        box(18.5 + i * 23, 20.5, 13, 13, 7, col);
        stroke(circle(25 + i * 23, 27, 6.3), ink, 0.5, 0.16);
      }
    }
  });
  if (source) {
    const [name, s] = source;
    if (name === "split" || name === "easel" || name === "transfer") cursor(name, s, x, y, k);
  }
}
function cutaway(p: Photos) {
  const t = T - 16.75;
  solid(ink);
  const names = ["sun", "earth", "moon", "stars"] as const;
  for (const [j, name] of names.entries()) {
    const k = move(16.75 + 0.098 * j, 0.58),
      shut = move(18.46 + 0.055 * j, 0.42);
    const gap = 8,
      wide = 640 - gap;
    const y = lerp(j % 2 ? H : -H, 0, k) + (j % 2 ? -H : H) * shut;
    scoped(() => {
      c.clip(rounded(j * 640 + gap / 2, y, wide, H, 20));
      const z = ((1.05 + 0.06 * t) * H) / 768;
      c.drawImage(p[name], (j + 0.5) * 640 - (j === 3 ? 862 : 1017) * z, y + Y - 404 * z, 1344 * z, 806 * z);
    });
  }
  const a = move(17.03, 0.52),
    out = move(18.49, 0.45);
  scoped(() => {
    c.translate(X, Y);
    c.scale(a * (1 - out), a * (1 - out));
    box(-850, -134, 1700, 268, 140, paper);
    line("Split View fits four pages", 0, -4, 133, ink);
  });
}
function split(p: Photos, v: HTMLCanvasElement) {
  sky();
  const cam = compose([
    [19, [184, -233, 3.67]],
    [19.39, [163, -245, 3.68]],
    [20.26, full(1.53, 38)],
    [21.3, full(1.55, 28)],
    [22.42, [67, -125, 1.9]],
    [23.2, [51, -135, 1.91]],
    [24.46, full(1.438, 82)],
    [25.56, full(1.457, 80)],
    [26.17, [-477, -231, 2.29]],
    [26.72, [-478, -242, 2.32]],
    [27.58, full(1.59)],
    [28, full(1.61)],
  ]);
  windowShot(v, cam);
  title("Resize each side independently", X, 99, 88, paper, 24.02, 25.72);
  if (T > 27.56) {
    const gap = lerp(18, 2, move(27.56, 0.4));
    for (let j = 0; j < 4; j++) {
      const k = move(27.56 + (j % 2) * 0.055, 0.36);
      const [x, y, z] = cam;
      const col = j % 2,
        row = Math.floor(j / 2);
      pane(
        p,
        j,
        lerp(x + (228 + 558 * col) * z, col * (X + gap), k),
        lerp(y + (54 + 397 * row) * z, row * (Y + gap), k),
        lerp(550 * z, X - gap, k),
        lerp(346 * z, Y - gap, k),
        1 + 0.016 * k,
      );
    }
  }
}
function easel(v: HTMLCanvasElement) {
  // Travel with the tab, then cross the window to the native success toast.
  solid(red);
  const cam = compose([
    [29, [1580, -498, 3.73]],
    [30.76, [1520, -555, 3.82]],
    [31.55, [1490, -1910, 3.94]],
    [32.39, [1480, -1915, 3.95]],
    [32.94, [-1558, -1980, 3.63]],
    [33.66, [-1585, -2020, 3.67]],
    [34, full(1.45, 85)],
  ]);
  windowShot(v, cam);
  title("Drop tabs onto Easels", 756, 725, 121, paper, 29.02, 32.37);
  title("Stay on your page", X, 1200, 95, paper, 32.58, 33.79);
}
export function draw(p: Photos, v?: HTMLCanvasElement) {
  if (T < 4) return opening(p);
  if (T < 8) {
    solid(red);
    const cam = compose([
      [4, [320, 1560, 1.43]],
      [4.68, full(1.43, 94)],
      [5.94, full(1.47, 85)],
      [6.74, [163, 81, 2.68]],
      [7.47, [129, 58, 2.77]],
      [8, [-375, -458, 3.1]],
    ]);
    windowShot(v!, cam, p.sidebar);
    title("Glass by default", X, 112, 105, paper, 4.02, 5.98);
    if (T > 7.44)
      scoped(() => {
        const r = move(7.44, 0.56);
        c.clip(rounded(X - 1600 * r, Y - 960 * r, 3200 * r, 1920 * r, 480 * (1 - r)));
        sky();
      });
    return;
  }
  if (T < 8.84) {
    sky();
    keys(T - 7.91);
    return;
  }
  if (T < 16.75) {
    sky();
    const cam = compose([
      [8.84, full(1.43, 90)],
      [10.06, full(1.49, 82)],
      [10.98, [-837, -292, 3.15]],
      [12.25, [-884, -313, 3.22]],
      [12.92, [-884, -229, 3.22]],
      [15.14, [-927, -233, 3.285]],
      [16.12, full(1.6)],
      [16.75, full(1.63)],
    ]);
    windowShot(v!, cam);
    title("Glass in the Command Bar", X, 108, 96, paper, 8.78, 10.11);
    const mask = move(12.28, 0.38) * (1 - ramp(15.02, 0.28));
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
    title("Page titles come first", X, 131, 98, paper, 12.35, 15.19);
    return;
  }
  if (T < 19) return cutaway(p);
  if (T < 28) return split(p, v!);
  if (T < 29) {
    current((T - 28) * 0.31, "raster");
    const k = move(28.01, 0.53);
    logo(X - 258 * k, Y, 149, paper);
    title("Easels", X + 115, Y, 163, paper, 28.13, 29);
    return;
  }
  if (T < 34) return easel(v!);
  if (T < 38) {
    solid(red);
    const cam = compose([
      [34, full(1.45, 85)],
      [34.84, full(1.47, 82)],
      [35.8, [205, 219, 2.86]],
      [36.47, [202, 207, 2.86]],
      [37.46, [187, -442, 2.91]],
      [38, [-168, -1019, 4.5]],
    ]);
    windowShot(v!, cam);
    title("Swipe into your Library", X, 104, 93, paper, 33.94, 36.44);
    return;
  }
  if (T < 38.85) {
    solid(paper);
    for (let j = 0; j < 3; j++) box(706 + j * 399, 340 + (1 - move(38 + 0.046 * j, 0.4)) * 680, 350, 760, 64, [0xffb28d, 0xbab5fe, 0xa5ddc7][j]!);
    box(0, 0, W, H, 0, paper, 0.18);
    title("All Spaces", X, Y, 183, ink, 38.01, 38.99);
    return;
  }
  if (T < 44) {
    solid(ink);
    const cam = compose([
      [38.85, [153, 127, 2.69]],
      [40.1, [145, 95, 2.705]],
      [40.77, [93, -232, 4.16]],
      [41.6, [75, -231, 4.19]],
      [42.51, [71, -230, 4.21]],
      [43.53, [155, 53, 2.68]],
      [44, [150, 51, 2.7]],
    ]);
    scoped(() => {
      const [x, y, k] = cam;
      c.clip(rounded(x, y + 61 * k, 1344 * k, 790 * k, 47));
      windowShot(v!, cam);
    });
    title("Move tabs between Spaces", X, 120, 99, paper, 38.77, 40.3);
    if (T > 43.57) box(0, 0, W, H, 0, ink, ramp(43.57, 0.43));
    return;
  }
  end(p);
}
