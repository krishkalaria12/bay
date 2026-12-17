// Positions are points or dp. Scale continuity bounds by elapsed time, including on 90/120 Hz displays.
export function checkMotion(trace) {
  const { scenario, frames, settle = [], direction = 0, reducedMotion, instant, detached, removed, interruptMs } = trace;
  const problems = new Set();
  const fail = (text) => problems.add(text);
  if (!["close", "interrupt", "undo", "sheet", "sidebar"].includes(scenario)) return ["unknown motion scenario"];
  if (![0, 1, -1].includes(direction)) fail("invalid direction");
  if (!Array.isArray(frames) || frames.length < 1 || (frames.length < 2 && !instant && !reducedMotion && scenario !== "sheet"))
    return ["missing motion frames"];
  if (!Array.isArray(settle)) return ["invalid settling frames"];
  const first = frames[0],
    last = frames.at(-1);
  const sidebar = scenario === "sidebar",
    sheet = scenario === "sheet",
    undo = scenario === "undo",
    interrupted = scenario === "interrupt";
  const card = !sidebar && !sheet;
  const moving = !instant && !reducedMotion;
  const minAlpha = Math.min(...frames.map((f) => f.opacity));
  const turn = interruptMs ?? frames.find((f) => f.opacity === minAlpha)?.ms;
  if (interrupted && moving && !detached && !(first.ms < turn && turn < last.ms)) fail("interruption is outside the gesture");
  const samples = frames.concat(settle);
  for (const [i, f] of samples.entries()) {
    const prev = samples[i - 1];
    const settling = i >= frames.length;
    if (!Number.isFinite(f.ms) || f.ms < 0 || (prev && f.ms <= prev.ms)) fail("timestamps must increase");
    if (!settling && !sheet && !Number.isFinite(f.x)) fail("missing horizontal position");
    if (!settling && card && (!Number.isFinite(f.y) || !Number.isFinite(f.opacity) || f.opacity < 0 || f.opacity > 1)) fail("invalid card center or opacity");
    if (f.clipped) fail("preview is clipped");
    if ((sheet || f.gap != null) && (!Number.isFinite(f.gap) || Math.abs(f.gap) > 2)) fail("keyboard gap or overlap");
    if (f.barY != null && !Number.isFinite(f.barY)) fail("invalid bar position");
    if (f.neighbors != null && (!Array.isArray(f.neighbors) || !f.neighbors.every(Number.isFinite))) fail("invalid neighboring slots");
    if (!prev) continue;
    if (prev.barY != null && f.barY == null) fail("missing bar position");
    const dt = f.ms - prev.ms;
    if (!settling) {
      const reversing = interrupted && !detached && prev.ms >= turn;
      const atTurn = interrupted && !detached && prev.ms < turn && f.ms > turn;
      if (!atTurn && direction && (f.x - prev.x) * direction * (undo || reversing ? -1 : 1) < -1) fail("reversed direction");
      if (!atTurn && card && (f.opacity - prev.opacity) * (undo || reversing ? -1 : 1) > 0.035) fail("reversed fade");
      if (!moving) continue;
      if (card && Math.abs(f.opacity - prev.opacity) > 0.1 + dt * 0.027) fail("fade jumped");
      if (!sheet && (Math.abs(f.x - prev.x) > 8 + dt * 8 || Math.abs(f.y - prev.y) > 4 + dt * 3)) fail("card center jumped");
    }
    if (!moving) continue;
    if (Math.abs(f.barY - prev.barY) > 4 + dt * 3) fail("bar jumped");
    if (
      Array.isArray(prev.neighbors) &&
      (prev.neighbors.length !== f.neighbors?.length || prev.neighbors.some((v, j) => Math.abs(v - f.neighbors[j]) > 4 + dt * 3))
    )
      fail("neighbor jumped");
  }
  if ((scenario === "close" || sidebar) && direction && moving && direction * (last.x - first.x) < 1) fail("no exit travel");
  if (scenario === "close" && (removed ? moving && last.opacity >= first.opacity : last.opacity > 0.1)) fail("close did not fade out");
  if (sidebar && last.x > 10) fail("sidebar did not close");
  if (undo && last.opacity < 0.9) fail("Undo did not restore card");
  if (interrupted && !detached && (last.opacity < 0.9 || Math.abs(last.x - first.x) > 3)) fail("interruption did not restore card");
  if (interrupted && detached && moving && !(minAlpha > 0 && minAlpha < 1)) fail("expected interrupted fade");
  return [...problems];
}
