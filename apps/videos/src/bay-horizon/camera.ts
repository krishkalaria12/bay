import { T } from "./pen";
import { lerp, swing } from "./time";

/** A window's top left on the canvas, and pixels per window point. */
export type Camera = readonly [x: number, y: number, k: number];

/** Window point `u`, `v` drawn at canvas point `x`, `y`. */
export const fit = (u: number, v: number, k: number, x: number, y: number): Camera => [x - u * k, y - v * k, k];

export function between(a: Camera, b: Camera, e: number): Camera {
  const flat = Math.abs(a[2] - b[2]) < 1e-3;
  const k = flat ? lerp(a[2], b[2], e) : a[2] * (b[2] / a[2]) ** e;
  // Zooming about the one point both framings share.
  const f = flat ? e : (k - a[2]) / (b[2] - a[2]);
  return [lerp(a[0], b[0], f), lerp(a[1], b[1], f), k];
}

/** A held window never quite stands still: a slow push in, about the middle of the screen. */
function push([x, y, k]: Camera, dt: number): Camera {
  const f = 1 + 0.011 * Math.max(0, dt);
  return [1280 + (x - 1280) * f, 830 + (y - 830) * f, k * f];
}

export type Move = readonly [at: number, lasts: number, to: Camera];

export function cameraAt(moves: readonly Move[], first: Camera, t = T): Camera {
  let camera = first;
  let since: number | undefined;
  for (const [at, lasts, to] of moves) {
    if (t < at) break;
    if (since !== undefined) camera = push(camera, at - since);
    camera = between(camera, to, swing((t - at) / lasts));
    since = at + lasts * 0.6;
  }
  return since === undefined ? camera : push(camera, t - since);
}
