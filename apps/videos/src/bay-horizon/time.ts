// Easing and mixing. Every function takes seconds or a 0–1 progress and clamps it.

export const unit = (x: number) => Math.min(1, Math.max(0, x));
export const lerp = (a: number, b: number, k: number) => a + (b - a) * k;

export function smooth(x: number) {
  const k = unit(x);
  return k * k * k * (10 + k * (-15 + k * 6));
}

/** In and out, leaving quickly and arriving slowly: camera moves. */
export function swing(x: number) {
  const k = unit(x);
  const a = k ** 2.3;
  return a / (a + (1 - k) ** 3.6);
}

/** Settles at 1 by about `d` seconds with a small overshoot. */
export function spring(t: number, d = 0.55, bounce = 1) {
  if (t <= 0) return 0;
  const k = t / d;
  const turn = 5.2 * k * bounce;
  return 1 - Math.exp(-6.2 * k) * (Math.cos(turn) + 1.1 * Math.sin(turn));
}

/** The last row whose start has passed. */
export const current = <Row>(rows: readonly Row[], start: (row: Row) => number, t: number) =>
  Math.max(
    0,
    rows.findLastIndex((row) => t >= start(row) - 1e-6),
  );
