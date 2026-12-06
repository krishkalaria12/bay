// Accounting shared by the GPUI/RN benchmark report and its fixture checks.
export function memory(rows, pid) {
  const browser = rows.find((p) => p.pid === pid);

  if (!browser || rows.some((p) => !Number.isFinite(p.footprint))) throw new Error("incomplete footprint probe");

  return { browserMb: browser.footprint / 2 ** 20, treeMb: rows.reduce((sum, p) => sum + p.footprint / 2 ** 20, 0), processes: rows.length, raw: rows };
}

export function delta(before, after, seconds) {
  if (!Number.isFinite(seconds) || seconds <= 0) throw new Error("idle interval must be positive");
  const previous = new Map(before.map((p) => [p.pid, p]));
  const matched = after.filter((p) => previous.has(p.pid));

  const rate = (key) =>
    matched.reduce((total, p) => {
      const first = previous.get(p.pid);
      const elapsed = (p.at - first.at) / 1000;
      const change = p[key] - first[key];

      if (!(elapsed > 0) || !(change >= 0)) throw new Error(`invalid ${key} interval for pid ${p.pid}`);

      return total + change / elapsed;
    }, 0);

  return {
    cpuPercent: (rate("cpuNs") / 1e9) * 100,
    idleWakeupsPerSecond: rate("idleWakeups"),
    interruptWakeupsPerSecond: rate("interruptWakeups"),
    seconds,
    matchedPids: matched.map((p) => p.pid),
    startedOrExited: before.length !== after.length || matched.length !== after.length,
  };
}

export function stats(values) {
  const sorted = values.filter(Number.isFinite).sort((a, b) => a - b);
  const middle = sorted.length >> 1;

  return {
    n: sorted.length,
    p50: sorted.length ? (sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2) : null,
    p95: sorted.length ? sorted[Math.ceil(sorted.length * 0.95) - 1] : null,
    max: sorted.at(-1) ?? null,
  };
}
