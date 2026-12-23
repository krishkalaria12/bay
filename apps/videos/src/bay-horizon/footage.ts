import { ALL_FORMATS, Input, UrlSource, VideoSampleSink, type VideoSample } from "mediabunny";
import consent from "./takes/consent.json";
import tour from "./takes/tour.json";
import type { Camera } from "./camera";
import { H, W, black, blurred, c, circle, fill, rgba, rounded, scoped, shadow, stroke, white, type Color } from "./pen";
import { lerp, unit } from "./time";

// Recordings of Bay at 2880 × 1800 and 60 fps, made by scripts/bay-horizon/prepare.mjs.
// The sunset is stock footage at 1920 × 1080.
const TAKES = ["sunset", "tour", "consent", "agent"] as const;
export type Take = (typeof TAKES)[number];

/** How long after a take's pointer log its pictures run, from what each click changes. */
const LAG: Partial<Record<Take, number>> = { tour: 0.53, consent: 0.28 };
const TRACKS: Partial<Record<Take, typeof tour.track>> = { consent: consent.track, tour: tour.track };

// A window in points, and the pixels each point has in the recording.
const WIDE = 1440;
const TALL = 900;
const RADIUS = 17;
const DENSITY = 2;

type Plate = HTMLCanvasElement;
/** Decoded frames kept by a page, about 20 MB each. */
const KEPT = 3;
/** Decoding on is cheaper than seeking back to a keyframe for about this many frames. */
const REACH = 30;

class Clip {
  private readonly plates = new Map<number, Plate>();
  private samples?: AsyncGenerator<VideoSample, void, unknown>;
  private next = 0;
  private constructor(
    private readonly sink: VideoSampleSink,
    private readonly fps: number,
    private readonly last: number,
  ) {}

  static async open(url: string, fps: number) {
    const track = await new Input({ formats: ALL_FORMATS, source: new UrlSource(url) }).getPrimaryVideoTrack();
    if (!track) throw new Error(`No video in ${url}`);
    return new Clip(new VideoSampleSink(track), fps, Math.round((await track.computeDuration()) * fps) - 1);
  }

  index(seconds: number) {
    return Math.min(this.last, Math.max(0, Math.floor(seconds * this.fps + 1e-4)));
  }

  plate(n: number) {
    return this.plates.get(n);
  }

  async load(n: number) {
    if (this.plates.has(n)) return;
    if (!this.samples || n < this.next || n > this.next + REACH) {
      await this.samples?.return();
      this.samples = this.sink.samples((n + 0.5) / this.fps);
      this.next = n;
    }
    for (;;) {
      const { value: sample } = await this.samples.next();
      if (!sample) throw new Error(`Frame ${n} is missing`);
      const found = this.next++ === n;
      if (found) this.keep(n, sample);
      sample.close();
      if (found) return;
    }
  }

  private keep(n: number, sample: VideoSample) {
    let plate: Plate | undefined;
    if (this.plates.size >= KEPT) {
      const [oldest] = this.plates.keys();
      plate = this.plates.get(oldest!);
      this.plates.delete(oldest!);
    }
    plate ??= Object.assign(document.createElement("canvas"), { width: sample.displayWidth, height: sample.displayHeight });
    sample.draw(plate.getContext("2d", { alpha: false })!, 0, 0);
    this.plates.set(n, plate);
  }
}

const clips = new Map<Take, Clip>();
const missing = new Map<string, () => Promise<void>>();

export async function openTakes(url: (take: Take) => string, fps: number) {
  await Promise.all(TAKES.map(async (take) => clips.set(take, await Clip.open(url(take), fps))));
}

let loading = Promise.resolve();
/** Decodes the footage the last pass asked for and didn't have. False when it had everything. */
export async function loadMissing() {
  if (!missing.size) return false;
  const wanted = [...missing.values()];
  missing.clear();
  loading = loading.then(async () => {
    for (const load of wanted) await load();
  });
  await loading;
  return true;
}

/** The recorded frame at `seconds`, or nothing until it has been decoded. */
export function plateAt(take: Take, seconds: number) {
  const clip = clips.get(take)!;
  const n = clip.index(seconds);
  const plate = clip.plate(n);
  if (!plate) missing.set(`${take} ${n}`, () => clip.load(n));
  return plate;
}

// MARK: Photos

/** Photos kept by a page, up to 67 MB each. More than one picture ever shows, or it would never have them all. */
const HELD = 6;
const photos = new Map<string, ImageBitmap>();

/** One of the opening's photos, or nothing until it has loaded. */
export function photo(name: string, url: (name: string) => string) {
  const found = photos.get(name);
  if (!found)
    missing.set(name, async () => {
      if (photos.has(name)) return;
      const response = await fetch(url(name));
      if (!response.ok) throw new Error(`Cannot load ${name}: ${response.status}`);
      if (photos.size >= HELD) {
        const [[oldest, bitmap]] = photos as unknown as [[string, ImageBitmap]];
        photos.delete(oldest);
        bitmap.close();
      }
      photos.set(name, await createImageBitmap(await response.blob()));
    });
  return found;
}

// MARK: Window

const LIGHTS: Color[] = [0xff5f57, 0xfebc2e, 0x28c840];

/** A recorded window shows a capture pill where its traffic lights are; put them back. */
function lights(context: CanvasRenderingContext2D, plate: Plate, x: number, y: number, k: number) {
  context.save();
  context.clip(rounded(x + 13 * k, y + 15.5 * k, 70 * k, 23 * k, 8 * k));
  context.imageSmoothingEnabled = false;
  context.drawImage(plate, 16, 54, 1, 1, x, y, 100 * k, 50 * k);
  context.restore();
  for (const [i, color] of LIGHTS.entries()) {
    const at = [x + (25 + 23 * i) * k, y + 27 * k] as const;
    context.fillStyle = rgba(color);
    context.fill(circle(...at, 6.6 * k));
    context.strokeStyle = rgba(black, 0.12);
    context.lineWidth = 0.6 * k;
    context.stroke(circle(...at, 6.4 * k));
  }
}

const ARROW = [
  [0, 0],
  [0, 16.6],
  [4.1, 12.7],
  [6.9, 18.8],
  [9.4, 17.7],
  [6.7, 11.8],
  [12.1, 11.8],
] as const;

function pointer(take: Take, seconds: number) {
  const track = TRACKS[take]!;
  const t = seconds - LAG[take]!;
  const i = track.findLastIndex((p) => p.t <= t);
  const a = track[i];
  if (!a) return track[0]!;
  const b = track[i + 1] ?? a;
  const gap = b.t - a.t;
  const k = gap > 0 && gap < 0.05 ? unit((t - a.t) / gap) : 0;
  return { x: lerp(a.x, b.x, k), y: lerp(a.y, b.y, k), down: a.down };
}

export function arrow(x: number, y: number, z: number) {
  const path = new Path2D();
  for (const [a, b] of ARROW) path.lineTo(x + a * z, y + b * z);
  path.closePath();
  blurred(path, black, 0.35, 2.4 * z, { dy: 2.2 * z });
  stroke(path, white, 2.6 * z);
  fill(path, "#111");
}

function cursor(take: Take, seconds: number, [x, y, k]: Camera) {
  const at = pointer(take, seconds);
  arrow(x + at.x * k, y + at.y * k, k * (at.down ? 1.12 : 1.3));
}

/** With `a`, a window comes in over another one in the same place, whose shadow it shares. */
type WindowStyle = { mouse?: boolean; a?: number };

export function bayWindow(take: Take, seconds: number, camera: Camera, { mouse = false, a = 1 }: WindowStyle = {}) {
  const [x, y, k] = camera;
  const [w, h, r] = [WIDE * k, TALL * k, RADIUS * k];
  if (x > W + 80 || x + w < -80 || y > H + 80 || y + h < -80) return;
  const plate = plateAt(take, seconds);
  if (!plate) return;
  if (a === 1) shadow(x, y, w, h, r);
  scoped(() => {
    if (a < 1) c.globalAlpha = a;
    c.clip(rounded(x, y, w, h, r));
    c.drawImage(plate, x, y, w, h);
    lights(c, plate, x, y, k);
    if (mouse) cursor(take, seconds, camera);
  });
  stroke(rounded(x + 0.5, y + 0.5, w - 1, h - 1, r), black, 1.2, 0.16);
}

/** A window folding up into a plain bar: at `k` 1 it is `to`, in `color`. */
export function folded(take: Take, seconds: number, [x, y, z]: Camera, k: number, to: { x: number; y: number; w: number; h: number }, color: Color) {
  const plate = plateAt(take, seconds);
  if (!plate) return;
  const [w, h] = [lerp(WIDE * z, to.w, k), lerp(TALL * z, to.h, k)];
  const at = [lerp(x, to.x, k), lerp(y, to.y, k)] as const;
  const r = lerp(RADIUS * z, Math.min(to.w, to.h) / 2, k ** 0.6);
  shadow(...at, w, h, r, 1 - k);
  scoped(() => {
    c.clip(rounded(...at, w, h, r));
    const cover = Math.max(w / WIDE, h / TALL);
    const [across, down] = [WIDE * cover, TALL * cover];
    c.drawImage(plate, at[0] + (w - across) / 2, at[1] + (h - down) / 2, across, down);
    lights(c, plate, at[0] + (w - across) / 2, at[1] + (h - down) / 2, cover);
    c.fillStyle = rgba(color, unit(k * 1.9 - 0.25));
    c.fillRect(...at, w, h);
  });
}

type Region = readonly [left: number, top: number, right: number, bottom: number];
type Lift = { x: number; y: number; zoom: number; radius: number };

/** Part of a window, floated up to the viewer: at `k` 0 it is in its place in the window, at 1 it is centred on `to`. */
export function lifted(take: Take, seconds: number, [left, top, right, bottom]: Region, [x, y, z]: Camera, k: number, to: Lift) {
  const plate = plateAt(take, seconds);
  if (!plate) return;
  const [wide, tall] = [right - left, bottom - top];
  const scale = lerp(z, to.zoom, k);
  const [w, h] = [wide * scale, tall * scale];
  const at = [lerp(x + ((left + right) / 2) * z, to.x, k) - w / 2, lerp(y + ((top + bottom) / 2) * z, to.y, k) - h / 2] as const;
  shadow(...at, w, h, to.radius * scale, unit(k * 1.2));
  scoped(() => {
    c.clip(rounded(...at, w, h, to.radius * scale));
    c.drawImage(plate, left * DENSITY, top * DENSITY, wide * DENSITY, tall * DENSITY, ...at, w, h);
  });
}

let probe: CanvasRenderingContext2D | undefined;

/** The colour a recording shows at a window point. */
export function colorAt(take: Take, seconds: number, x: number, y: number): Color {
  const plate = plateAt(take, seconds);
  if (!plate) return white;
  probe ??= Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true })!;
  probe.drawImage(plate, x * DENSITY, y * DENSITY, 1, 1, 0, 0, 1, 1);
  const [r, g, b] = probe.getImageData(0, 0, 1, 1).data;
  return (r! << 16) | (g! << 8) | b!;
}
