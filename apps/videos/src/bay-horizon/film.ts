import { between, cameraAt, fit, type Move } from "./camera";
import { arrow, bayWindow, colorAt, folded, lifted } from "./footage";
import { CENTER, HEAD_TEXT, LINE, MIDDLE, banner, leaving, mark, pressed, type Line } from "./mark";
import { DOCKED, docking, opening } from "./opening";
import {
  T,
  TF,
  black,
  blurred,
  box,
  c,
  circle,
  cover,
  fill,
  gradient,
  headline,
  ink,
  measure,
  mix,
  orange,
  paper,
  peach,
  rgba,
  rounded,
  scoped,
  shadow,
  stroke,
  text,
  white,
} from "./pen";
import { sky } from "./sky";
import { current, lerp, smooth, spring, swing, unit } from "./time";

// One clock in seconds at 120 BPM, so a beat is 0.5 s and lands on a whole frame. The film is one shot: nothing here
// cuts. The mark goes from the sunset to the dock, the icon opens the window, the window folds into its own result and
// comes back for the tour, and what starts in one part ends in the next.
export const END = 54;

export type Artwork = { tile: Path2D; apps: ImageBitmap[] };

/** The whole window, under a headline. */
const WHOLE = fit(720, 450, 1.12, 1280, 862);
/** Closer: the foot of the window runs out of the picture. */
const HOME = fit(720, 0, 1.42, 1280, 352);
/** The whole height of it, down to the switcher at the foot of the sidebar. */
const SPACES = fit(720, 450, 1.17, 1280, 880);
/** Just below the picture. */
const BELOW = fit(720, 0, 1.3, 1280, 1520);

/** Film time against take time: between two rows a take plays at whatever speed joins them. */
type Plan = readonly (readonly [at: number, seconds: number])[];
function playing(plan: Plan) {
  const i = current(plan, ([at]) => at, TF);
  const [at, seconds] = plan[i]!;
  const next = plan[i + 1];
  return next ? lerp(seconds, next[1], unit((TF - at) / (next[0] - at))) : seconds;
}

// MARK: 11.5–15.4, the dock, a window as quick as the real one, and the bar it folds into

const PRESS = 13;
/** Cold launch to a painted page, in seconds: the site's published median. */
const LAUNCH = 0.422;
const FOLD = 14.75;
const MOUSE = { from: { x: 1990, y: 1240 }, to: { x: 1322, y: 775 } };

function dock(art: Artwork) {
  const open = T - PRESS;
  const y = DOCKED.y + 960 * swing(open / 0.55);
  if (open < 0.6)
    scoped(() => {
      // The dock opens out from behind the icon.
      const out = spring(T - 11.95, 0.6, 0.55);
      if (out <= 0) return;
      c.translate(DOCKED.x, y - 13);
      c.scale(4 / 3, 4 / 3);
      const half = lerp(100, 825, out);
      const tray = rounded(-half, -137, 2 * half, 274, 66);
      blurred(tray, black, 0.34 * unit(out), 26);
      fill(tray, rgba(0x21191e, 0.86), unit(out * 4));
      stroke(rounded(1 - half, -136, 2 * half - 2, 272, 65), paper, 2, 0.34 * unit(out * 2));
      c.clip(tray);
      for (const [i, app] of art.apps.entries()) {
        const j = i < 4 ? i - 4 : i - 3;
        c.drawImage(app, j * 172 * out + Math.sign(j) * 32 - 95.5, 1 - 95.5, 191, 191);
      }
      fill(circle(0, 119, 5), rgba(white, 0.9 * smooth((open - 0.05) / 0.2)));
    });
  if (open < 0.6) docking(art.tile, y, 928 * DOCKED.z * (1 - 0.1 * pressed(open)));

  if (open > 0.03 && T < FOLD) {
    // Out of the icon, and in place exactly when the real page would be painted.
    const k = swing((open - 0.03) / (LAUNCH - 0.03));
    scoped(() => {
      c.globalAlpha = smooth(open / 0.12);
      bayWindow("tour", 0.6, open > LAUNCH ? opened(T) : between(fit(720, 450, 0.12, 1280, 720), WHOLE, k));
    });
  }
  const e = swing((T - 12.15) / 0.75);
  if (T > 12.15 && open < 0.1)
    arrow(
      lerp(MOUSE.from.x, MOUSE.to.x, e),
      lerp(MOUSE.from.y, MOUSE.to.y, e) - 90 * Math.sin(Math.PI * e),
      3 * smooth((T - 12.15) / 0.2) - 0.4 * pressed(open),
    );

  const lead = "Open in ";
  const full = `${lead}422 ms.`;
  const x = 1280 - measure(full, HEAD_TEXT) / 2;
  const count = x + measure(`${lead}4`, HEAD_TEXT) - measure("4", HEAD_TEXT);
  const out = 14.62;
  headline(lead.trim(), x, LINE, HEAD_TEXT, 12.5, out, { color: white, anchor: 0, gap: 0.008 });
  if (TF >= out) headline("422 ms.", count, LINE, HEAD_TEXT, 0, out, { color: white, anchor: 0 });
  else if (TF >= PRESS) text(`${Math.min(422, Math.round((TF - PRESS) * 1000))} ms.`, count, LINE, HEAD_TEXT, { color: white });
}

const opened = (t: number) => cameraAt([[PRESS, LAUNCH, WHOLE]], WHOLE, t);

// MARK: 14.75–19.5, a race in real time, then the weigh-in

/** The site's published medians: apps/web/src/benchmarks.ts. */
const RESULTS = [
  { name: "Dia", ms: 779, mb: 465 },
  { name: "Ardia", ms: 587, mb: 261 },
  { name: "Chrome", ms: 518, mb: 243 },
  { name: "Bay", ms: 422, mb: 189 },
];
const GO = 15.75;
const WEIGH = 17.25;
const FLOOD = 18.95;
const LANE = { x: 640, y: 474, step: 186, h: 132, long: 1420 };
const LAST = RESULTS.length - 1;

function race() {
  for (const [j, { name, ms, mb }] of RESULTS.entries()) {
    const bay = j === LAST;
    const y = LANE.y + j * LANE.step;
    // Every bar grows at the same pace, a second a second, and stops when its page is painted.
    const length = (t: number) =>
      LANE.h + (LANE.long - LANE.h) * lerp(Math.min(Math.max(0, t - GO), ms / 1000) / 0.779, mb / 465, spring(t - WEIGH - j * 0.06, 0.6, 0.7));
    const color = bay ? orange : ink;
    const come = bay ? 1 : spring(T - 15.1 - j * 0.05, 0.5, 0.6);
    if (bay && T < FOLD + 0.62) folded("tour", 0.6, opened(FOLD), swing((T - FOLD) / 0.62), { x: LANE.x, y: y - LANE.h / 2, w: LANE.h, h: LANE.h }, orange);
    else {
      const land = bay ? 5 * pressed(T - GO - LAUNCH) : 0;
      const h = LANE.h * come + 2 * land;
      box(LANE.x + (LANE.h - LANE.h * come) / 2, y - h / 2, length(T) * come, h, 99, mix(paper, color, bay ? 1 : 0.13));
    }
    text(name, LANE.x - 56, y + 28, 80, { color, anchor: 1, a: smooth((T - 15.3 - j * 0.05) / 0.25) * (bay ? 1 : 0.62) });
    // Counts latch to the frame, so digits never ghost.
    const value =
      TF < WEIGH + 0.08
        ? `${Math.round(Math.min(Math.max(0, TF - GO) * 1000, ms))} ms`
        : `${Math.round(lerp(mb * 0.6, mb, smooth((TF - WEIGH - 0.08) / 0.5)))} MB`;
    text(value, LANE.x + length(TF) + 36, y + 23, 64, { color, a: smooth((T - GO) / 0.12) * (bay ? 1 : 0.62) });
  }
  headline("Quick to open.", 1280, 292, 190, 15.2, WEIGH - 0.1);
  headline("Light to keep.", 1280, 292, 190, WEIGH, 99);
  for (const [claim, note, from, to] of [
    ["19% faster than Chrome.", "Cold launch to painted page, in real time.", 16.45, WEIGH - 0.1],
    ["22% less memory than Chrome.", "Memory with one tab open.", 17.55, 99],
  ] as const) {
    headline(claim, 1280, 1232, 92, from, to, { color: orange, gap: 0.006 });
    text(`${note} Medians on the same M5 MacBook Air, December 2026.`, 1280, 1330, 34, {
      face: "plain",
      anchor: 0.5,
      a: 0.6 * smooth((T - from) / 0.25) * (1 - smooth((T - to) / 0.12)),
    });
  }
  // Bay's bar becomes the next backdrop.
  const flood = swing((T - FLOOD) / 0.55);
  if (flood > 0) {
    const [y, w, half] = [LANE.y + LAST * LANE.step, LANE.h + ((LANE.long - LANE.h) * RESULTS[LAST]!.mb) / 465, LANE.h / 2];
    const [left, top, right, bottom] = [lerp(LANE.x, -90, flood), lerp(y - half, -90, flood), lerp(LANE.x + w, 2650, flood), lerp(y + half, 1530, flood)];
    box(left, top, right - left, bottom - top, half, orange);
  }
}

// MARK: 19.25–47.5, the tour: one recording, one window, one camera

const TOUR: Plan = [
  [19.3, 0.9],
  [20.5, 2.03],
  [20.75, 2.33],
  [21, 2.68],
  [22.4, 4.23],
  [22.75, 4.84],
  [23.4, 5.93],
  [23.75, 6.93],
  [24.55, 7.98],
  [25.2, 9.08],
  [25.5, 9.33],
  [25.8, 9.63],
  [26.12, 10.15],
  [26.48, 10.51],
  [26.98, 11.33],
  [27.15, 11.58],
  [28.4, 12.93],
  [28.75, 13.28],
  [29.75, 14.88],
  [32.1, 17.43],
  [32.75, 18.39],
  [33.7, 19.53],
  [34.5, 20.97],
  [34.8, 21.33],
  [35.5, 22.93],
  [35.51, 22.99],
  [36, 23.2],
  [36.4, 23.8],
  [37, 25.72],
  [37.01, 25.76],
  [37.5, 26],
  [38.3, 26.9],
  [40.95, 28.1],
];
const CONSENT: Plan = [
  [41, 0.85],
  [41.1, 0.95],
  [42.3, 2.92],
  [42.4, 3.06],
  [42.65, 3.3],
];
const ASIDE = 40.65;
const MOVES: readonly Move[] = [
  [18.98, 0.95, HOME],
  [22.4, 0.75, fit(890, 0, 1.55, 1280, 352)],
  [23.5, 0.8, HOME],
  [25.3, 0.9, fit(720, 0, 1.3, 1280, 352)],
  [27.12, 1.2, fit(960, 0, 1.9, 1280, 352)],
  [28.6, 1, fit(890, 0, 1.75, 1280, 352)],
  [33.65, 0.8, HOME],
  [34.7, 0.85, SPACES],
  [ASIDE, 0.95, fit(720, 480, 1.74, 1850, 735)],
  [42.35, 0.75, fit(1150, 442, 1.74, 1850, 735)],
  [46.25, 0.85, WHOLE],
  [47.45, 0.75, fit(720, 0, 0.9, 1280, 1520)],
];
const LINES: readonly Line[] = [
  { msg: "Peek at any link.", from: 19.22, to: 22.6 },
  { msg: "Keep it beside you.", from: 22.8, to: 24.85 },
  { msg: "Three letters.", from: 25.05, to: 26.9 },
  { msg: "You’re there.", from: 27.08, to: 28.4 },
  { msg: "Boost any site.", from: 28.6, to: 31.95 },
  { msg: "Your colors. Your type.", from: 32.15, to: 34.35 },
  { msg: "Work in one space.", from: 34.75, to: 36.9 },
  { msg: "Life in another.", from: 37.08, to: 38.4 },
  { msg: "Agents can use it too.", from: 38.6, to: 41.4 },
  { msg: "All booked.", from: 46.5, to: 47.5 },
];
const LEAVE = 47.6;

/** The boosted page's own colour, deeper; the blue of the work space; or peach. */
function page() {
  if (TF > 35) return mix(peach, 0xbccdfb, swing((T - 35.55) / 0.6) - swing((T - 37.05) / 0.6));
  if (TF < 28.7 || TF > 34.5) return peach;
  const tint = colorAt("tour", playing(TOUR), 250, 860);
  const rgb = [(tint >> 16) & 255, (tint >> 8) & 255, tint & 255] as const;
  const strength = unit((Math.max(...rgb) - Math.min(...rgb)) / 16) * smooth((T - 29.88) / 0.4) * (1 - smooth((T - 33.7) / 0.7));
  const deep = rgb.reduce((color, v) => (color << 8) | Math.max(0, Math.round(255 - (255 - v) * 2.6)), 0);
  return mix(peach, deep, strength);
}

function tour() {
  const camera = cameraAt(MOVES, BELOW);
  const seconds = playing(TOUR);
  if (TF < 41) bayWindow("tour", seconds, camera, { mouse: TF < 25 || TF > 28.9 });
  else if (TF < 42.65) bayWindow("consent", playing(CONSENT), camera, { mouse: true });
  if (TF >= 42.4) bayWindow("agent", agentTime(), camera, { a: smooth((T - 42.4) / 0.2) });
  // The command bar comes up to the viewer, then the jump.
  const lift = spring(T - 25.62, 0.5, 0.75) * (1 - swing((T - 26.86) / 0.16));
  if (lift > 0.01 && TF < 27.03) lifted("tour", seconds, [381, 256, 1059, 643], camera, lift, { x: 1280, y: 860, zoom: 2.2, radius: 12.5 });
  // So does the sidebar, as one space slides out and the other in.
  const both = spring(T - 34.95, 0.55, 0.8) * (1 - swing((T - 38.1) / 0.4));
  if (both > 0.01 && TF < 38.6) lifted("tour", seconds, [2, 80, 228, 480], camera, both, { x: 420, y: 838, zoom: 2.3, radius: 13 });
  request();
  const day = swing((T - 28.45) / 0.7);
  const style = { color: mix(paper, ink, day), tone: mix(paper, orange, day) };
  if (T < LEAVE)
    banner(LINES, {
      ...style,
      open: swing((T - 24.8) / 0.5) - swing((T - 28.35) / 0.45),
      down: [pressed(T - 25.3), pressed(T - 25.5)],
      // Out of the way while the camera is close.
      dy: -430 * (swing((T - ASIDE) / 0.5) - swing((T - 46.3) / 0.6)),
    });
}

// MARK: 39–47.5, a sentence goes in, a booked table comes out

const PROMPT =
  "Book me a table at Harbor & Pine: 4 people, Friday the 15th at 19:30, by the window. Name Sam Rivera, sam@example.com. Mention it's a birthday.";
const WORDS = PROMPT.split(" ");
/** Each part of the request, when the film ticks it off, and the take's own time for it. */
const DONE = [
  { phrase: "Sam Rivera,", at: 43, take: 1.47 },
  { phrase: "sam@example.com.", at: 43.375, take: 2.27 },
  { phrase: "birthday.", at: 43.75, take: 3.22 },
  { phrase: "by the window.", at: 44.125, take: 3.64 },
  { phrase: "Friday the 15th", at: 44.5, take: 13.48 },
  { phrase: "4 people,", at: 44.875, take: 14.23 },
  { phrase: "19:30,", at: 45.25, take: 15.1 },
  { phrase: "Book me a table", at: 46, take: 19.88 },
];
/** When each word of the prompt is ticked off; words outside every phrase never are. */
const TICKS = WORDS.map((_, i) => {
  const step = DONE.find(({ phrase }) => {
    const words = phrase.split(" ");
    return words.some((_, n) => words.every((word, m) => WORDS[i - n + m] === word));
  });
  return step?.at ?? Infinity;
});

/** Each action plays for a third of a second, then holds until the next one. The last plays on. */
function agentTime() {
  if (TF < DONE[0]!.at) return 1.2;
  const step = DONE[current(DONE, ({ at }) => at, TF)]!;
  const since = Math.max(0, TF - step.at);
  return step.take + (step === DONE.at(-1) ? since : Math.min(since, 0.3));
}

const PROMPT_SIZE = 68;

/** Where each word of the prompt sits, wrapped to the card. */
function flow() {
  const space = measure("a b", PROMPT_SIZE) - measure("a", PROMPT_SIZE) - measure("b", PROMPT_SIZE);
  let [x, y] = [0, 0];
  return WORDS.map((word) => {
    const w = measure(word, PROMPT_SIZE);
    if (x && x + w > 1000) [x, y] = [0, y + 98];
    const at = { x, y };
    x += w + space;
    return at;
  });
}

/** The words of the request, first as a message, then as a checklist beside the page. */
function request() {
  const from = 39.1;
  const aside = swing((T - ASIDE) / 0.9);
  const gone = swing((T - 46.2) / 0.55);
  if (T < from || gone === 1) return;
  const places = flow();
  const [w, h] = [1160, places.at(-1)!.y + 340];
  const x = lerp(1280 - w / 2, 90, aside) - gone * 1500;
  const y = lerp(880, 740, aside) - h / 2 + (1 - spring(T - from, 0.55, 0.7)) * 1100;
  // The page's own left side steps back behind the message.
  const shade = gradient(c.createLinearGradient(0, 0, 1430, 0), [
    [0, rgba(peach)],
    [0.74, rgba(peach, 0.95)],
    [1, rgba(peach, 0)],
  ]);
  if (aside > 0) cover(shade, aside * (1 - gone));
  shadow(x, y, w, h, 44);
  box(x, y, w, h, 44, 0x1d1a1c);
  stroke(rounded(x + 1, y + 1, w - 2, h - 2, 43), white, 2, 0.12);
  fill(circle(x + 92, y + 88, 11), rgba(orange));
  text("Claude Code", x + 120, y + 100, 36, { color: 0xb9b4ab });

  const shown = Math.max(0, (T - 39.45) / 1.1) * PROMPT.length;
  let before = 0;
  let caret: { x: number; y: number } | undefined;
  for (const [i, word] of WORDS.entries()) {
    const typed = word.slice(0, Math.max(0, Math.floor(shown - before)));
    before += word.length + 1;
    if (!typed) continue;
    const tick = T - TICKS[i]!;
    const lit = smooth(tick / 0.14);
    const at = { x: x + 82 + places[i]!.x, y: y + 206 + places[i]!.y };
    text(typed, at.x, at.y - 9 * Math.sin(Math.PI * unit(tick / 0.28)), PROMPT_SIZE, {
      color: mix(paper, 0xff8a5c, lit),
      a: lerp(1 - 0.62 * smooth((T - 42.5) / 0.4), 1, lit),
    });
    caret = { x: at.x + measure(typed, PROMPT_SIZE), y: at.y };
  }
  if (T < ASIDE && caret) box(caret.x + 8, caret.y - 52, 5, 64, 2, orange);
  text("A real run, sped up", x + 84, y + h - 58, 32, { color: 0x9a958d, face: "plain", a: smooth((T - 43) / 0.4) });
}

// MARK: 47.6–54, everything else, past the mark, and Center Cut's last card

const REST = [
  "Split View",
  "Little Bay",
  "Folders",
  "Easels",
  "Capture",
  "Previews",
  "Library",
  "Extensions",
  "Ad blocking",
  "Passkeys",
  "Import",
  "Sync",
  "And fast.",
];
const NIGHT = 50.35;

function rest() {
  const last = REST.length - 1;
  // Off at once, slowing down all the way to the last row.
  const at = last * (1 - (1 - unit((T - 47.95) / 2)) ** 2.6);
  for (const [i, name] of REST.entries()) {
    const away = i - at + 5 * (1 - swing((T - LEAVE) / 0.7));
    if (Math.abs(away) > 4.4) continue;
    text(name, CENTER.x + 203, CENTER.y + away * 196 + 71, 200, {
      color: paper,
      a: Math.max(0.16, 1 - Math.abs(away) * 1.1) * (i > last - 0.5 ? 1 : 1 - smooth((T - 49.7) / 0.3) * 0.5) * (1 - smooth((T - NIGHT + 0.05) / 0.22)),
    });
  }
  if (T < NIGHT) leaving(LINES, swing((T - LEAVE) / 0.65), 0.46, mix(orange, paper, smooth((T - 47.5) / 0.25)));
}

function end() {
  const k = swing((T - NIGHT) / 0.75);
  const [y, z] = [lerp(CENTER.y - MIDDLE * 0.46, 548, k), lerp(0.46, 0.78, k)];
  const lit = smooth((T - NIGHT - 0.2) / 0.5);
  mark(CENTER.x, y, z, lit === 1 ? "sun" : mix(paper, 0xec6a3e, lit));
  headline("Bay", 1280, 1010, 210, NIGHT + 0.4, 99, { color: paper, face: "bold" });
  headline("A beautiful, fast browser.", 1280, 1132, 76, NIGHT + 0.7, 99, { color: mix(ink, paper, 0.76), gap: 0.008 });
  headline("baybrowser.in", 1280, 1258, 54, NIGHT + 1.1, 99, { color: 0xff8550, gap: 0.01 });
}

/** Everything in the picture, from the back to the front, and from when to when it is there. */
const PARTS: readonly (readonly [from: number, to: number, draw: (art: Artwork) => void])[] = [
  [0, 12.3, opening],
  [12.3, END, () => sky(page())],
  [11.5, 15.2, dock],
  [FOLD, 19.55, race],
  [18.98, 48.3, tour],
  [LEAVE, NIGHT + 0.25, rest],
  [NIGHT, 99, end],
];

export function draw(art: Artwork) {
  for (const [from, to, part] of PARTS) if (from <= T && T < to) part(art);
}
