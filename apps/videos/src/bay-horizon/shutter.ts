import { H, W } from "./pen";

// Motion blur: a frame is exposed over half its duration, as the average of several passes.

/** Held stills and film from a camera need one pass. */
const STILL = [
  [0, 9.3],
  [18.2, 18.95],
  [52, 99],
] as const;
/** The quickest moves need the most, or their passes show as copies. */
const FAST = [
  [9.4, 10.7],
  [11.5, 12.9],
  [13, 13.6],
  [14.7, 15.6],
  [18.95, 20],
  [22.4, 23],
  [23.5, 24.1],
  [24.8, 26],
  [26.8, 27.9],
  [28.3, 29.3],
  [33.6, 34.3],
  [34.7, 35.4],
  [35.5, 36.1],
  [37, 37.6],
  [39.1, 39.6],
  [40.6, 41.5],
  [42.3, 43],
  [46.2, 47],
  [47.4, 49.2],
  [50.3, 51.2],
] as const;
const SHUTTER = 0.5 / 60;

const during = (spans: readonly (readonly [number, number])[], t: number) => spans.some(([from, to]) => from <= t && t < to);
function passesAt(t: number) {
  if (during(STILL, t)) return 1;
  return during(FAST, t) ? 18 : 8;
}

function surface(settings: CanvasRenderingContext2DSettings & { colorType?: "float16" }) {
  const context = Object.assign(document.createElement("canvas"), { width: W, height: H }).getContext("2d", settings)!;
  context.imageSmoothingQuality = "high";
  return context;
}
// The mean is kept in half floats: 8 bits would band.
let layers: { pass: CanvasRenderingContext2D; sum: CanvasRenderingContext2D } | undefined;

type Pass = (context: CanvasRenderingContext2D, seconds: number) => void;

/** Draws the frame at `t`. Without `blur`, for previews, it is a single sharp pass. */
export function expose(context: CanvasRenderingContext2D, t: number, blur: boolean, pass: Pass) {
  const count = blur ? passesAt(t) : 1;
  context.imageSmoothingQuality = "high";
  if (count === 1) {
    pass(context, t);
    return;
  }
  layers ??= { pass: surface({ alpha: false }), sum: surface({ alpha: false, colorType: "float16" }) };
  const { sum } = layers;
  for (let i = 0; i < count; i++) {
    pass(layers.pass, t + (i / count) * SHUTTER);
    // A running mean: opacity may be rounded to 8 bits, and shares that must add up to 1 would darken the frame.
    sum.globalAlpha = 1 / (i + 1);
    sum.drawImage(layers.pass.canvas, 0, 0);
  }
  context.drawImage(sum.canvas, 0, 0);
}
