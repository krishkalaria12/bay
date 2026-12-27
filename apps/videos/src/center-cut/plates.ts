import { required } from "../required";
// Procedural backdrops. Cache the coastline and wave phases, never prior frames,
// so the same frame renders identically in Studio and parallel workers.
import { randomStream } from "./timeline";

const { min, max, sin, cos, exp, abs, PI } = Math;
export function clamp(v: number) {
  return min(1, max(0, v));
}

function palette(...stops: number[]) {
  return Uint32Array.from({ length: 256 }, (_, i) => {
    const u = (i * (stops.length - 1)) / 255,
      j = min(stops.length - 2, Math.floor(u));
    const channel = (shift: number) => Math.floor(((required(stops[j]) >> shift) & 255) * (1 - u + j) + ((required(stops[j + 1]) >> shift) & 255) * (u - j));
    // ImageData uses RGBA byte order.
    return 0xff000000 | (channel(0) << 16) | (channel(8) << 8) | channel(16);
  });
}
const sky = palette(0x22182e, 0x66314c, 0xd45344, 0xff884b, 0xffce83, 0xfff3c7);
const water = palette(0x130f21, 0x462239, 0x9a4145, 0xf56838, 0xffa660, 0xfff0b1);
const print = palette(0x2c1215, 0x8f201c, 0xf94a21, 0xff9051, 0xfff2cc);
const mesh = palette(0x1b1023, 0x5c1817, 0xf3431d, 0xff9361, 0xffeebd);
const dots = palette(0x100f10, 0x171314, 0x251816, 0x49241b);
const color = (table: Uint32Array, v: number) => required(table[(clamp(v) * 255) | 0]);

function noiseField(width: number, height: number, seed: number) {
  const rng = randomStream(seed),
    field = new Float32Array(width * height);
  for (let level = 1; level <= 8; level++) {
    const h = 2 ** level,
      w = h * 2;
    const grid = Float32Array.from({ length: w * h }, () => Math.sqrt(-2 * Math.log(1 - rng())) * cos(2 * PI * rng()));
    const weight = 0.61 ** level;
    for (let y = 0; y < height; y++) {
      const v = max(0, ((y + 0.5) * h) / height - 0.5),
        row = Math.floor(v),
        next = min(row + 1, h - 1);
      const fy = v - row;
      for (let x = 0; x < width; x++) {
        const u = max(0, ((x + 0.5) * w) / width - 0.5),
          col = Math.floor(u),
          right = min(col + 1, w - 1);
        const fx = u - col;
        const a = required(grid[row * w + col]) * (1 - fx) + required(grid[row * w + right]) * fx;
        const b = required(grid[next * w + col]) * (1 - fx) + required(grid[next * w + right]) * fx;
        const index = y * width + x;
        field[index] = required(field[index]) + weight * (a * (1 - fy) + b * fy);
      }
    }
  }
  return field;
}

const waves = [
  [21, 39, 5],
  [-13, 61, 7],
  [51, 85, 8],
  [-63, 113, 10],
  [93, 146, 13],
  [-121, 178, 14],
  [133, 249, 16],
] as const;
const ridges = [
  [0.54, 1, 206, 91, 59],
  [0.57, -1, 149, 58, 57],
  [0.62, 1, 78, 38, 53],
  [0.64, -1, 39, 27, 46],
] as const;
const horizon = 0.582;
const period = 16384;
const cosine = Float32Array.from({ length: period }, (_, i) => cos((i * 2 * PI) / period));

function coastline(w: number, h: number) {
  const base = new Uint32Array(w * h);
  const field = noiseField(w, h, 320);
  const edges = ridges.map(([ridge, side], i) => {
    const relief = noiseField(w, 1, 54 + i);
    return relief.map((v, col) => {
      const x = col / w - 0.5;
      return (
        ridge -
        (side * x - 0.07) * (0.52 + i * 0.086) +
        Math.sqrt(max(0, side * x + 0.03)) * (v * 0.078 + 0.034 * sin(x * 41 + i)) +
        0.045 * cos(x * 18 + i * 2.3)
      );
    });
  });
  const first = Math.ceil(h * horizon) * w;
  const phases = new Uint16Array((w * h - first) * waves.length);
  const screen = new Float32Array(w * h);
  for (let j = 0; j < h; j++) {
    const y = j / h,
      z = y - horizon;
    for (let i = 0; i < w; i++) {
      const x = i / w - 0.5,
        index = j * w + i;
      screen[index] = 0.103 * (cos(((x * 16) / 9 + y) * 425) + sin(((x * 16) / 9 - y) * 425));
      if (y < horizon) {
        base[index] = color(sky, (y + 0.056 * required(field[index]) + 0.12 * exp(-abs(x) * 6)) * 1.56);
        for (let k = 0; k < edges.length; k++) {
          if (y <= required(edges[k]?.[i])) continue;
          const [, , r, g, b] = required(ridges[k]),
            shade = Math.round(required(field[index]) * 4);
          base[index] = 0xff000000 | ((b + shade) << 16) | ((g + shade) << 8) | (r + shade);
        }
      } else {
        const u = x / (max(0.001, z) + 0.184),
          v = 1 / (max(0.001, z) + 0.2);
        for (let k = 0; k < waves.length; k++) {
          const [a, b] = required(waves[k]);
          const phase = a * u + v * b + sin(u * 8 + v * 8 + k) * 2 + required(field[index]) * k * 0.53;
          phases[(index - first) * waves.length + k] = Math.round((phase * period) / (2 * PI));
        }
      }
    }
  }
  return { base, phases, first, screen };
}

const coasts = new Map<number, ReturnType<typeof coastline>>();
function coast(out: Uint32Array, w: number, h: number, t: number, halftone: boolean) {
  if (!coasts.has(w)) coasts.set(w, coastline(w, h));
  const { base, phases, first, screen } = required(coasts.get(w));
  out.set(base);
  const offsets = waves.map(([, , speed]) => Math.round((t * speed * period) / (2 * PI)));
  for (let index = first, p = 0; index < out.length; index++) {
    const x = (index % w) / w - 0.5,
      z = max(0.001, Math.floor(index / w) / h - horizon);
    let amp = 0;
    for (let k = 0; k < waves.length; k++) amp += required(cosine[(required(phases[p++]) + required(offsets[k])) & (period - 1)]) / (1 + k * 0.14);
    const glint = exp(-abs(x + 0.019 * amp) / (z * 0.29 + 0.027));
    out[index] = color(water, 0.44 - z * 1.03 + glint * 0.46 + amp * 0.09 + clamp((glint * 1.5 + amp * 0.42 - 1.08) * 2));
  }
  if (halftone) {
    for (let i = 0; i < out.length; i++) {
      const c = required(out[i]),
        l = (0.299 * (c & 255) + 0.587 * ((c >> 8) & 255) + 0.114 * ((c >> 16) & 255)) / 255;
      out[i] = color(print, (l + required(screen[i])) * 1.19 - 0.06);
    }
  }
}

function texture(out: Uint32Array, w: number, h: number, t: number, signature: boolean) {
  const xs = Float32Array.from({ length: w }, (_, i) => (i * 1920) / w - 960);
  const us = xs.map((x) => x + 4 * cos(x * 0.027 + t * 6)),
    vs = xs.map((x) => 7 * cos(x * 0.009 - t * 3));
  const sx = xs.map((x) => sin(x * 0.333));
  for (let j = 0; j < h; j++) {
    const y = (j * 1080) / h - 540,
      du = 18 * sin(y * 0.011 + t * 8),
      sy = sin(y * 0.333);
    for (let i = 0; i < w; i++) {
      if (signature) {
        const r = Math.sqrt((required(xs[i]) * 0.8) ** 2 + y * y);
        out[j * w + i] = color(dots, (required(sx[i]) * sy + 0.48 * sin(r * 0.022 - t * 4)) * 0.38 + 0.23);
      } else {
        const u = required(us[i]) + du,
          v = y + required(vs[i]);
        const field = 0.51 + 0.26 * sin((u + v * 0.04) * 0.009 - t * 8) + 0.24 * cos(v * 0.015 + t * 13);
        const grid = 0.55 + 0.19 * cos(u * 0.81) + 0.13 * sin(v * 1.42) + 0.08 * cos(v * 2.97);
        out[j * w + i] = color(mesh, grid * field + (cos(0.041 * u + t * 19) > 0.93 ? 0.2 : 0));
      }
    }
  }
}

export function dusk(c: CanvasRenderingContext2D, t: number) {
  const y = -540 - 1080 * t * 0.053;
  const gradient = c.createLinearGradient(0, y, 0, y + 1080);
  ["#190f21", "#432041", "#a53244", "#f85529", "#ff8550", "#ffc28c", "#ffe6c9", "#fff8ee"].forEach((stop, i) => gradient.addColorStop(i / 7, stop));
  c.fillStyle = gradient;
  c.fillRect(-960, -540, 1920, 1080);
}

let surface: HTMLCanvasElement;
export function plate(c: CanvasRenderingContext2D, kind: "coast" | "surf" | "raster" | "signature", t: number, phone = false) {
  const w = phone ? 960 : kind === "coast" || kind === "surf" ? 1440 : 1920;
  const h = (w * 9) / 16;
  surface ??= document.createElement("canvas");
  if (surface.width !== w) {
    surface.width = w;
    surface.height = h;
  }
  const ctx = surface.getContext("2d");
  if (!ctx) throw new Error("Canvas 2D context unavailable");
  const data = ctx.createImageData(w, h);
  const pixels = new Uint32Array(data.data.buffer);
  if (kind === "coast" || kind === "surf") coast(pixels, w, h, t, kind === "surf");
  else texture(pixels, w, h, t, kind === "signature");
  ctx.putImageData(data, 0, 0);
  const width = 1920 + (kind === "coast" || kind === "surf" ? (52 * t) / 0.38 : 0);
  if (phone) c.drawImage(surface, -135, -530.5, 960, 543);
  else c.drawImage(surface, -width / 2, (-width * 9) / 32, width, (width * 9) / 16);
}
