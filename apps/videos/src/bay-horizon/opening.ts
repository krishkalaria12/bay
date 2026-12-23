import { photo, plateAt } from "./footage";
import { BAR, BARS, SUN, above, appIcon, mark } from "./mark";
import { T, TF, W, black, box, c, circle, cover, even, fill, gradient, headline, measure, mix, paper, rgba, scoped, vertical, white } from "./pen";
import { sky } from "./sky";
import { lerp, smooth, spring, swing, unit } from "./time";

// 0–12: one move, always backwards. It leaves the sun, the moon slides in front, the black of the eclipse is the pupil
// of an eye, and the eye is the middle of a window, a galaxy, a sky… all of it light, until it is the sun again,
// setting over a bay. The sun goes down into Bay's mark.

type Load = (file: string) => string;
const C = { x: 1280, y: 720 };

/** A photo about its own middle. */
function centred(image: ImageBitmap, x: number, y: number, z: number, angle = 0, a = 1) {
  scoped(() => {
    c.globalAlpha = unit(a);
    c.translate(x, y);
    c.rotate(angle);
    c.scale(z, z);
    c.drawImage(image, -image.width / 2, -image.height / 2);
  });
}

// MARK: 0–4.4, the sun, and the moon in front of it

const MOON = 660;
const TOTAL = 2;
const DIAMOND = 3.5;

function sun(url: Load) {
  const image = photo("sun.jpg", url);
  if (!image) return;
  // Already moving in the first frame.
  const p = unit(T / (TOTAL + 0.1));
  const e = 0.3 * p + 0.7 * smooth(p);
  const [near, far] = [1.32, 0.395];
  const z = near * (far / near) ** e;
  const f = (near - z) / (near - far);
  // From the eruption at the sun's edge to the sun as a whole.
  const x = C.x + (2048 - 1010) * near * (1 - f);
  const y = C.y + (2048 - 2850) * near * (1 - f);
  centred(image, x, y, z, 0.05 * (1 - e));
  const r = 1600 * z;
  cover(
    gradient(c.createRadialGradient(x, y, r * 1.02, x, y, r * 1.26), [
      [0, rgba(black, 0)],
      [1, rgba(black)],
    ]),
    smooth((f - 0.35) / 0.5),
  );
}

function moon() {
  const e = swing((T - 0.75) / (TOTAL - 0.7));
  if (e === 0) return;
  const r = 2700 * (MOON / 2700) ** e;
  const [x, y] = [C.x + 4100 * (1 - e), C.y + 1500 * (1 - e)];
  fill(
    circle(x, y, r),
    gradient(c.createRadialGradient(x, y, r * 0.985, x, y, r), [
      [0, rgba(black)],
      [1, rgba(black, 0)],
    ]),
  );
}

function eclipse(url: Load) {
  const pupil = T < PULL ? 1 : radius(0) / radius(0, PULL);
  const z = (MOON / 672) * pupil * (1 + 0.018 * Math.max(0, PULL - T));
  const total = photo("eclipse.jpg", url);
  const a = smooth((T - TOTAL + 0.22) / 0.3) * (1 - smooth((T - PULL - 0.15) / 0.5));
  if (total) centred(total, C.x, C.y, z, 0.05 * (T - TOTAL), a);
  const flash = smooth((T - DIAMOND + 0.05) / 0.08) * (1 - smooth((T - DIAMOND - 0.12) / 0.85));
  const diamond = flash > 0 && photo("diamond.jpg", url);
  if (diamond) centred(diamond, C.x, C.y, z, 0.05 * (T - DIAMOND) - 0.1, flash);
}

function light() {
  const size = 170;
  const lead = "Light is ";
  const [fast, beautiful] = ["fast.", "beautiful."].map((word) => measure(lead + word, size)) as [number, number];
  const x = C.x - lerp(fast, beautiful, swing((T - DIAMOND + 0.12) / 0.45)) / 2;
  const y = C.y + size * 0.357;
  const word = x + measure(`${lead}f`, size) - measure("f", size);
  headline(lead.trim(), x, y, size, 1.8, 4.5, { color: white, anchor: 0 });
  headline("fast.", word, y, size, 2.05, DIAMOND - 0.14, { color: white, anchor: 0 });
  headline("beautiful.", word, y, size, DIAMOND, 4.5, { color: white, anchor: 0 });
}

// MARK: 4.4–8.7, out of the eye

/** What the camera backs out of: the size of the dark middle that holds the photo before, and where the photo ends. */
const RINGS = [
  { file: "iris.webp", r: 1206, hole: 0.357, end: 1 },
  { file: "rose.webp", r: 1030, hole: 0.15, end: 1.04 },
  { file: "galaxy.webp", r: 1000, hole: 0.2, end: 1 },
  { file: "stars.webp", r: 1100, hole: 0.2, end: 1 },
  { file: "dome.webp", r: 800, hole: 0.3, end: 1.25 },
  { file: "sparks.webp", r: 460, hole: 0.82, end: 1.6 },
] as const;
const LAST = RINGS.length - 1;
const PULL = 4.4;
const PULLED = 4.4;
/** The sun's radius on screen once the camera has come to rest. */
const REST = 231;

/** Each ring's radius when the first one's is 1. */
const nested = RINGS.map((_, i) => RINGS.slice(1, i + 1).reduce((r, ring, j) => (r * RINGS[j]!.end) / ring.hole, 1));
const first = MOON / RINGS[0].hole;
const octaves = Math.log2((first * nested[LAST]!) / REST);
const pulled = (t: number) => octaves * swing((t - PULL) / PULLED);
const radius = (i: number, t = T) => first * nested[i]! * 2 ** -pulled(t);

/** The middle of the picture. It rises as the last circle comes to rest, and the bay comes into view. */
const height = () => lerp(330, C.y, smooth((radius(LAST) - REST) / 330));

const SUNSET = 6.95;

function rings(url: Load) {
  const angle = 0.3 * (pulled(T) - octaves);
  const y = height();
  for (let i = LAST; i >= 0; i--) {
    const { file, r, end } = RINGS[i]!;
    const size = radius(i);
    // Each one lights up as the one before it gets small enough to be seen whole.
    const seen = i ? 1 - smooth((radius(i - 1) - 430) / 430) : smooth((T - PULL - 0.02) / 0.5);
    const a = seen * (1 - (i === LAST ? smooth((T - SUNSET - 0.3) / 0.6) : smooth((T - SUNSET + 0.1) / 0.4)));
    if (a <= 0 || size * end < 12) continue;
    const image = photo(file, url);
    if (!image) continue;
    scoped(() => {
      // The sparks burn into the sunset.
      if (i === LAST) c.globalCompositeOperation = "lighter";
      centred(image, C.x, y, size / r, angle, a);
    });
  }
}

/** Film time to footage time, and where the footage has its sun: it drifts as it sinks. */
const footageAt = (t: number) => t - 5.55;
const SUN_RADIUS = 159.5;
function realSun(t: number) {
  const source = footageAt(t) + 2.8;
  return { x: 983.7 + 6.51 * source, y: 332.8 - 5.9 * source };
}

function sunset() {
  const plate = plateAt("sunset", footageAt(TF));
  const a = smooth((T - SUNSET) / 0.45) * (1 - smooth((T - FLAT - 0.05) / 0.35));
  if (!plate || a <= 0) return;
  const z = radius(LAST) / SUN_RADIUS;
  const now = realSun(TF);
  scoped(() => {
    c.globalAlpha = a;
    c.translate(C.x, height());
    c.scale(z, z);
    c.drawImage(plate, -now.x, -now.y);
  });
}

// MARK: 9.3–12, the sun goes down into the mark

const FLAT = 9.3;
/** Where the dock has the mark. */
export const DOCKED = { x: 1280, y: 733, z: 0.279 };
const DOCK = 11.55;
const NAME = "Bay";
const NAME_SIZE = 440;
const TAGLINE = "A beautiful, fast browser.";
/** The lockup: its waterline, and pixels per icon unit. */
const WATER = 780;
const Z = 0.9;

function lockup() {
  const [bars, gap, name] = [612 * Z, 104, measure(NAME, NAME_SIZE, "bold")];
  const left = C.x - (bars + gap + name) / 2;
  return { sun: left + bars / 2, name: left + bars + gap, width: name };
}

function naming() {
  const place = lockup();
  const seen = smooth((T - FLAT) / 0.25);
  const e = swing((T - FLAT - 0.15) / 1);
  const horizon = 330 + (876 - realSun(FLAT).y) * (REST / SUN_RADIUS);
  const water = lerp(horizon, WATER, e);
  const x = lerp(C.x, place.sun, e);
  // The horizon draws in to be the first reflection.
  const drawn = swing((T - FLAT - 0.35) / 0.6);
  const [wide, thick] = [lerp(W * 1.3, 612 * Z, drawn), lerp(2.5, BAR * Z, drawn ** 2)];
  if (T < DOCK) {
    const [y, r] = [lerp(330, water, e ** 1.5), lerp(REST, SUN * Z, e)];
    above(water, () => fill(circle(x, y, r), vertical(y - r, y + r, even(mix(0xfff3c4, paper, e), mix(0xffb765, paper, e))), seen));
    box(x - wide / 2, lerp(water, WATER + 88 * Z, drawn) - thick / 2, wide, thick, 99, paper, seen * lerp(0.6, 1, drawn));
    for (const [j, { below, width, a }] of BARS.entries()) {
      const w = j ? width * Z * spring(T - FLAT - 1.02 - j * 0.09) : 0;
      if (w > 1) box(place.sun - w / 2, WATER + (below - BAR / 2) * Z, w, BAR * Z, 99, paper, a);
    }
  }
  const out = DOCK - 0.05;
  headline(NAME, place.name, WATER, NAME_SIZE, 0, out, { color: paper, face: "bold", anchor: 0, starts: [10.14, 10.23, 10.32] });
  const small = (76 * place.width) / measure(TAGLINE, 76);
  headline(TAGLINE, place.name + 6, WATER + 258 * Z, small, 10.55, out, { color: 0xffdcc4, anchor: 0, gap: 0.01 });
}

/** The mark on its way to the dock, and the icon that grows round it. */
export function docking(tile: Path2D, y: number, size: number) {
  const e = swing((T - DOCK) / 0.55);
  const place = { x: lerp(lockup().sun, DOCKED.x, e), y: lerp(WATER, y + 48 * DOCKED.z, e), z: lerp(Z, DOCKED.z, e) };
  const grown = spring(T - DOCK - 0.24, 0.45, 0.8);
  if (e < 1) mark(place.x, place.y, place.z, paper);
  if (grown > 0) appIcon(tile, place.x, place.y - 48 * place.z, size * lerp(0.6, 1, grown), e < 1 ? place.z : undefined);
}

export function opening(url: Load) {
  if (TF < FLAT) {
    if (T < SUNSET) cover(rgba(black));
    else sky();
    if (T < TOTAL + 0.15) {
      sun(url);
      moon();
    }
    if (T > TOTAL - 0.25 && T < PULL + 0.75) eclipse(url);
    if (T >= SUNSET) {
      // Black until the sunset has come.
      cover(rgba(black), 1 - smooth((T - SUNSET) / 0.45));
      sunset();
    }
    if (T > PULL && T < SUNSET + 0.9) rings(url);
    light();
  } else {
    sky();
    sunset();
    naming();
  }
  headline("What if a browser were both?", C.x, 850, 150, 7.75, FLAT - 0.08, { color: white });
}
