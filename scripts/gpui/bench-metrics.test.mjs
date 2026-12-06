import assert from "node:assert/strict";
import { test } from "node:test";
import { delta, memory, stats } from "./bench-metrics.mjs";

test("median excludes absent samples and averages the middle pair", () => {
  assert.deepEqual(stats([null, 10, 2, NaN, 6, 4, Infinity]), { n: 4, p50: 5, p95: 10, max: 10 });
  assert.deepEqual(stats([]), { n: 0, p50: null, p95: null, max: null });
});

test("memory preserves browser footprint separately from its helpers", () => {
  const rows = [
    { pid: 5, footprint: 20 * 2 ** 20 },
    { pid: 6, footprint: 80 * 2 ** 20 },
  ];

  assert.deepEqual(memory(rows, 5), { browserMb: 20, treeMb: 100, processes: 2, raw: rows });
  assert.throws(() => memory(rows, 7), /incomplete footprint/);
});

test("idle rates use each process's actual sample interval and flag process churn", () => {
  const before = [
    { pid: 1, at: 1000, cpuNs: 1e9, idleWakeups: 5, interruptWakeups: 10 },
    { pid: 2, at: 1000, cpuNs: 0, idleWakeups: 0, interruptWakeups: 0 },
  ];

  const after = [
    { pid: 1, at: 3000, cpuNs: 2e9, idleWakeups: 9, interruptWakeups: 16 },
    { pid: 3, at: 3000, cpuNs: 8e9, idleWakeups: 1000, interruptWakeups: 1000 },
  ];

  assert.deepEqual(delta(before, after, 2.1), {
    cpuPercent: 50,
    idleWakeupsPerSecond: 2,
    interruptWakeupsPerSecond: 3,
    seconds: 2.1,
    matchedPids: [1],
    startedOrExited: true,
  });
  assert.throws(() => delta(before, [{ ...after[0], cpuNs: 0 }], 2), /invalid cpuNs/);
});
