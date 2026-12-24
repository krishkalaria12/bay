import { plateAt } from "./footage";
import { BAR, BARS, SUN, above, appIcon, mark } from "./mark";
import { T, TF, W, black, box, c, circle, cover, even, fill, gradient, headline, measure, mix, paper, rgba, scoped, text, vertical } from "./pen";
import { sky } from "./sky";
import { lerp, smooth, spring, swing } from "./time";

// 0.5–12: one circle, locked in the middle of the frame, in a new place at every cut: an eye, a ball, a parachute, the
// Sun, the Moon in front of it. The last cut is to the sun over a bay, in the same circle, and it goes down into Bay's mark.

/** The film's clock when the video starts. Scenes and score keep their times when the opening gets longer or shorter. */
export const START = 0.5;
const C = { x: 1280, y: 720 };

/** The opening is film, and scripts/bay-horizon/rounds.py shoots it: 24 frames a second, the last of them at 9.75. */
function film() {
  const plate = plateAt("rounds", TF - START);
  if (plate) c.drawImage(plate, 0, 0);
}
/** Where it leaves the sun and the horizon. */
const REST = { r: 231, y: 330, horizon: 1172.6 };

// MARK: One sentence, up to the name

/** It is said across the circle, "Everything" on its left. What is on its right changes with the picture. */
const SAID = [
  [0.95, 1.5, "you see."],
  [1.5, 2, "you make."],
  [2, 3, "you play."],
  [4, 5, "you explore."],
] as const;
const SIDE = { size: 102, gap: 625 };

function sentence() {
  const said = SAID.find(([from, to]) => from <= TF && TF < to);
  // It comes up with the eye. After that it cuts, as the picture does.
  const a = said ? smooth((T - 0.95) / 0.3) : 0;
  if (said && a > 0) {
    cover(
      gradient(c.createRadialGradient(C.x, C.y, 520, C.x, C.y, 1280), [
        [0, rgba(black, 0)],
        [0.45, rgba(black, 0.42)],
        [1, rgba(black, 0.5)],
      ]),
      a,
    );
    text("Everything", C.x - SIDE.gap, C.y + SIDE.size * 0.35, SIDE.size, { color: paper, anchor: 1, a });
    text(said[2], C.x + SIDE.gap, C.y + SIDE.size * 0.35, SIDE.size, { color: paper, a });
  }
  // In the dark of the Moon, until the first light.
  const dark = smooth((T - 6.8) / 0.3) * (1 - smooth((T - 7.62) / 0.16));
  text("Everything", C.x, C.y - 18, 128, { color: paper, anchor: 0.5, a: dark });
  text("under the sun", C.x, C.y + 122, 128, { color: paper, anchor: 0.5, a: dark });
  headline("opens here.", C.x, 860, 190, 8.4, FLAT - 0.12, { color: paper });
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
  const water = lerp(REST.horizon, WATER, e);
  const x = lerp(C.x, place.sun, e);
  // The horizon draws in to be the first reflection.
  const drawn = swing((T - FLAT - 0.35) / 0.6);
  const [wide, thick] = [lerp(W * 1.3, 612 * Z, drawn), lerp(2.5, BAR * Z, drawn ** 2)];
  if (T < DOCK) {
    const [y, r] = [lerp(REST.y, water, e ** 1.5), lerp(REST.r, SUN * Z, e)];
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

export function opening() {
  if (TF < FLAT) {
    film();
    sentence();
    return;
  }
  sky();
  scoped(() => {
    c.globalAlpha = 1 - smooth((T - FLAT - 0.05) / 0.35);
    film();
  });
  sentence();
  naming();
}
