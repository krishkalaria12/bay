import assert from "node:assert/strict";
import test from "node:test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { seed, traceTransition } from "./desktop.mjs";
import { report } from "./report.mjs";
import { checkMotion } from "./motion.mjs";

const identity = { platform: "ios", os: "26.1", device: "phone", build: "baseline", refreshHz: 120 };
function runs(values, build = "baseline") {
  const records = [];
  for (const phase of ["cold", "warm"])
    for (const mode of ["minimal", "full"])
      for (const [run, value] of values.entries()) {
        const time = mode === "full" ? value : 8;
        records.push({ ...identity, build, scenario: "scroll", phase, mode, run, framesMs: [time - 1, time, time, time + 1], memoryBytes: 1000 });
      }
  return records;
}

test("repeated seed has identical tab and Space order, except sidebar visibility", () => {
  const generate = (mode) => seed("http://127.0.0.1:8001", mode);
  assert.deepEqual(generate("full"), generate("full"));
  const minimal = generate("minimal");
  assert.deepEqual(minimal.windows[0].activeTabIds, { default: "a", work: "c" });
  assert.deepEqual(minimal.windows[0].tabIds, ["a", "b", "c"]);
  assert.equal(minimal.windows[0].sidebarOpen, false);
  minimal.windows[0].sidebarOpen = true;
  assert.deepEqual(minimal, generate("full"));
});

test("separate device and phase medians, p95 and paired UI costs", () => {
  const records = runs([10, 11, 15]);
  const { results, ok } = report([...records, ...records.map((r) => ({ ...r, device: "tablet" }))]);
  assert(ok);
  assert.equal(results.length, 8);
  const first = results.find((r) => r.mode === "full");
  assert.equal(first.p50Ms, 11);
  assert.equal(first.p95Ms, 12);
  assert.equal(first.deltaFromMinimal.p95Ms, 3);
  assert.equal(first.budgets.p95Ms, 15);
});

test("one outlier cannot trigger a regression, two repeated slow or heavy runs can", () => {
  const baseline = runs([9, 9, 9]);
  assert(report(runs([9, 9, 50], "new"), baseline).ok);
  const slow = runs([11, 10, 11], "new");
  slow.forEach((r) => {
    if (r.mode === "full" && r.run !== 1) r.memoryBytes *= 1.2;
  });
  const { results, ok } = report(slow, baseline);
  assert.equal(ok, false);
  assert.deepEqual(
    results.find((r) => r.mode === "full").regressions.map((r) => r.metric),
    ["p50Ms", "p95Ms", "memoryBytes"],
  );
});

test("reject mismatched builds, missing pairs, mixed memory sources and invalid samples", () => {
  const base = runs([9, 9]);
  assert.throws(() => report(base.slice(1)), /Unmatched/);
  assert.throws(() => report([...base, base[0]]), /Duplicate/);
  assert.throws(() => report([...base, { ...base[0], build: "other" }]), /single build/);
  assert.throws(
    () =>
      report(
        base,
        base.map((r) => ({ ...r, memoryKind: "PSS" })),
      ),
    /No matching baseline/,
  );
  assert.throws(
    () =>
      report(
        base,
        base.map((r) => ({ ...r, refreshHz: 60 })),
      ),
    /No matching baseline/,
  );
  assert.throws(() => report(base, runs([10])), /at least two/);
  assert.throws(() => report(base, [...base, ...base.map((r) => ({ ...r, scenario: "load" }))]), /Missing candidate/);
  assert.throws(() => report([{ ...base[0], framesMs: [0] }]), /Invalid frame/);
});

function close(hz = 60) {
  const count = Math.round(hz / 5);
  return {
    ...identity,
    refreshHz: hz,
    scenario: "close",
    direction: 1,
    reducedMotion: false,
    frames: Array.from({ length: count + 1 }, (_, i) => ({
      ms: (i * 1000) / hz,
      x: 40 + (i / count) * 160,
      y: 100,
      opacity: 1 - i / count,
      barY: 700,
      neighbors: [30, 80],
      clipped: false,
    })),
  };
}

test("correct 60/90/120Hz exits pass, reversing one fails the direction check", () => {
  for (const hz of [60, 90, 120]) {
    const trace = close(hz);
    assert(report([trace]).ok);
    trace.frames.reverse().forEach((f, i) => {
      f.ms = (i * 1000) / hz;
      f.opacity = 1 - f.opacity;
    });
    assert(checkMotion(trace).includes("reversed direction"));
  }
});

test("track preview clipping and instantaneous changes to slots, bar, opacity and card center", () => {
  const trace = close(120);
  Object.assign(trace.frames[3], { y: 250, neighbors: [160, 80], clipped: true, barY: 410, opacity: 0.1 });
  const problems = checkMotion(trace);
  for (const issue of ["preview is clipped", "bar jumped", "neighbor jumped", "fade jumped", "card center jumped"]) assert(problems.includes(issue));
  assert(!report([trace]).ok);
});

test("cancelled swipe, partial dismissal, Undo and reduced motion", () => {
  const trace = close();
  const frames = trace.frames.map((f, i) => ({ ...f, x: 40 + Math.min(i, 12 - i) * 10, opacity: 1 }));
  const cancel = { ...trace, scenario: "interrupt", interruptMs: 100, frames };
  assert.deepEqual(checkMotion(cancel), []);
  frames.at(-1).x = 60;
  assert(checkMotion(cancel).includes("interruption did not restore card"));
  assert.deepEqual(checkMotion({ ...trace, scenario: "interrupt", detached: true, frames: trace.frames.slice(0, 5) }), []);
  const undo = {
    ...trace,
    scenario: "undo",
    direction: 0,
    instant: true,
    frames: [
      { ms: 0, x: 40, y: 100, opacity: 0 },
      { ms: 8, x: 40, y: 100, opacity: 1 },
    ],
  };
  assert.deepEqual(checkMotion(undo), []);
  assert.deepEqual(checkMotion({ ...trace, reducedMotion: true, frames: [trace.frames.at(-1)] }), []);
});

test("one-result sheet checks the keyboard inset on every recorded frame", () => {
  const sheet = {
    ...identity,
    scenario: "sheet",
    frames: [
      { ms: 0, gap: 0.3 },
      { ms: 8, gap: -0.3 },
    ],
  };
  assert(report([sheet]).ok);
  for (const gap of [80, -5, undefined]) {
    sheet.frames[0].gap = gap;
    assert.equal(report([sheet]).ok, false);
  }
});

test("last-row removal tracks neighbors across the boundary into settling", () => {
  const trace = { ...close(), removed: true, settle: [{ ms: 212, barY: 700, neighbors: [30, 80] }] };
  trace.frames.pop();
  assert(report([trace]).ok);
  trace.settle[0].neighbors[1] = 350;
  assert(checkMotion(trace).includes("neighbor jumped"));
  trace.frames.forEach((f) => (f.opacity = 1));
  assert(checkMotion(trace).includes("close did not fade out"));
});

test("the phone collector reconstructs long Android records and rejects a lost chunk", (t) => {
  const directory = mkdtempSync(join(tmpdir(), "bay-log-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const log = join(directory, "logcat-bay.app.ForegroundTest-matchedSessions.txt");
  const lines = [];
  for (const scenario of ["load", "scroll", "tabs", "spaces"]) {
    for (const row of runs([10, 11])) {
      const id = [scenario, row.mode, row.phase, row.run].join("-");
      const raw = JSON.stringify({ ...row, scenario, platform: "android", framesMs: Array(512).fill(16.666666667) });
      raw.match(/.{1,3000}/g).forEach((part, i) => lines.push("I BayBenchmark: BAY_BENCH_CHUNK " + id + " " + i + " " + part));
    }
  }
  const collect = () =>
    execFileSync(process.execPath, [join(import.meta.dirname, "mobile.mjs"), "android", directory, "--binary", import.meta.filename], {
      encoding: "utf8",
      stdio: "pipe",
    });
  writeFileSync(log, lines.join("\n"));
  const rows = JSON.parse(collect());
  assert.equal(rows.length, 32);
  assert.equal(rows[0].framesMs.length, 512);
  lines.splice(1, 1);
  writeFileSync(log, lines.join("\n"));
  assert.throws(collect, /Missing or duplicate log chunk/);
});

test("a delayed GPUI close keeps the entire trace through the terminal render", async () => {
  const retained = { window: "w1", kind: "rows", blocks: [{ key: "t:b", height: 36, alpha: 0.97 }] };
  const settled = { window: "w1", kind: "rows", blocks: [] };
  let polls = 0;
  const ask = async (command) => {
    if (command.do === "trace" || command.run === "closeTab") return;
    assert.equal(command.app, "windowParity");
    return { frames: ++polls === 1 ? [retained] : [retained, settled] };
  };
  assert.deepEqual(await traceTransition(ask, "close", { run: "closeTab" }), [retained, settled]);
  assert.equal(polls, 2);
});
