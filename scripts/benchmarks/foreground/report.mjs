// Process raw JSON arrays or one-record-per-line output from the native and desktop runners.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { checkMotion } from "./motion.mjs";

const positive = (value) => Number.isFinite(value) && value > 0;
const percentile = (values, p) => {
  const sorted = [...values].sort((a, b) => a - b);
  if (p === 0.5 && sorted.length % 2 === 0) return (sorted[sorted.length / 2 - 1] + sorted[sorted.length / 2]) / 2;
  return sorted[Math.ceil(p * sorted.length) - 1];
};
const median = (values) => percentile(values, 0.5);
const metrics = ["p50Ms", "p95Ms", "memoryBytes"];

function groupKey({ platform, device, os, refreshHz, scenario, memoryKind = "app", phase, mode }) {
  return JSON.stringify([platform, device, os, refreshHz, scenario, memoryKind, phase, mode]);
}

function group(records) {
  const groups = new Map();
  const motion = [];
  for (const r of records) {
    const { platform, device, os, build, refreshHz, scenario, mode, phase, run, memoryKind = "app", memoryBytes, framesMs } = r;
    assert(
      [platform, device, os, build, scenario].every((v) => typeof v === "string" && v.trim()) && positive(refreshHz),
      "Missing build, device, OS, refresh rate or scenario",
    );
    const identity = { platform, device, os, build, refreshHz, scenario };
    if (r.frames) {
      motion.push({ ...identity, run, reducedMotion: r.reducedMotion, frameCount: r.frames.length + (r.settle?.length ?? 0), problems: checkMotion(r) });
      continue;
    }
    assert(["minimal", "full"].includes(mode) && ["cold", "warm"].includes(phase) && Number.isSafeInteger(run) && run >= 0, "Invalid mode, phase or run");
    assert(Array.isArray(framesMs) && framesMs.length > 0 && framesMs.every(positive) && positive(memoryBytes), "Invalid frame or memory sample");
    const key = groupKey(r);
    if (!groups.has(key)) groups.set(key, { ...identity, memoryKind, phase, mode, samples: new Map() });
    const g = groups.get(key);
    assert(g.build === build, "Supply a single build per device, comparing the previous build with --baseline");
    assert(!g.samples.has(run), "Duplicate scenario run " + key);
    g.samples.set(run, { p50Ms: median(framesMs), p95Ms: percentile(framesMs, 0.95), memoryBytes });
  }
  for (const g of groups.values()) {
    for (const phase of ["cold", "warm"])
      for (const mode of ["minimal", "full"]) {
        const key = groupKey({ ...g, phase, mode });
        const pair = groups.get(key);
        assert(pair && pair.build === g.build && [...g.samples.keys()].every((id) => pair.samples.has(id)), "Unmatched mode, phase or run for " + key);
      }
  }
  return { groups, motion };
}

// A budget is the reference median plus the larger of 10% and three median absolute deviations.
// Require at least two independent repeats and a strict majority over budget.
export function report(records, baseline) {
  assert(records.length, "No samples");
  const { groups, motion } = group(records);
  const reference = baseline && group(baseline).groups;
  const results = [];
  for (const [key, { samples, ...info }] of groups) {
    const previous = reference?.get(key);
    if (reference) assert(previous, "No matching baseline for " + key);
    const summary = { ...info, runs: samples.size, budgets: {}, regressions: [], deltaFromMinimal: {} };
    if (previous) {
      assert(samples.size >= 2 && previous.samples.size >= 2, "Regression checks need at least two runs of both builds");
      summary.baselineBuild = previous.build;
      summary.baseline = {};
    }
    const minimal = groups.get(groupKey({ ...info, mode: "minimal" }));
    for (const metric of metrics) {
      const values = [...samples.values()].map((r) => r[metric]);
      const base = [...(previous?.samples ?? samples).values()].map((r) => r[metric]);
      const center = median(base);
      const limit = center + Math.max(center * 0.1, 3 * median(base.map((x) => Math.abs(x - center))));
      summary[metric] = median(values);
      summary.deltaFromMinimal[metric] = median([...samples].map(([id, v]) => v[metric] - minimal.samples.get(id)[metric]));
      if (base.length >= 2) summary.budgets[metric] = limit;
      if (previous) {
        summary.baseline[metric] = center;
        const count = values.filter((v) => v > limit).length;
        if (count > values.length / 2) summary.regressions.push({ metric, count });
      }
    }
    results.push(summary);
  }
  if (reference) for (const key of reference.keys()) assert(groups.has(key), "Missing candidate measurement for " + key);
  const ok = results.every((r) => !r.regressions.length) && motion.every((r) => !r.problems.length);
  return { ok, results, motion };
}

function read(file) {
  const content = readFileSync(file, "utf8").trim();
  if (!content) throw new Error("Empty input " + file);
  if (content.startsWith("[") || /^\{\s*\n/.test(content)) return JSON.parse(content);
  return content
    .split(/\r?\n/)
    .filter((line) => line.trim())
    .map((line) => JSON.parse(line));
}
const mib = (bytes) => (bytes / 1048576).toFixed(1);
const describe = (r) => [r.platform, r.device, r.os, r.refreshHz + "Hz", r.build, r.scenario].join(" ");
function show({ results, motion }) {
  for (const r of results) {
    const delta = r.deltaFromMinimal;
    console.log(
      describe(r),
      r.phase,
      r.mode,
      "n=" + r.runs,
      "p50",
      r.p50Ms.toFixed(2),
      "ms",
      "p95",
      r.p95Ms.toFixed(2),
      "ms",
      r.memoryKind,
      mib(r.memoryBytes),
      "MiB",
      r.mode === "full" ? "Δ p95 " + delta.p95Ms.toFixed(2) + " ms, " + mib(delta.memoryBytes) + " MiB" : "",
      r.budgets.p95Ms ? "p95 budget " + r.budgets.p95Ms.toFixed(2) + " ms" : "single pass",
      r.baselineBuild ? "vs " + r.baselineBuild : "",
      ...r.regressions.map((v) => "REGRESSION " + v.metric + " " + v.count + "/" + r.runs),
    );
  }
  for (const r of motion)
    console.log(describe(r), r.reducedMotion ? "reduced" : "normal", r.frameCount, "frames", r.problems.length ? "FAIL " + r.problems.join(", ") : "PASS");
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { positionals, values } = parseArgs({ allowPositionals: true, options: { baseline: { type: "string", multiple: true }, json: { type: "boolean" } } });
  const data = report(positionals.flatMap(read), values.baseline?.flatMap(read));
  if (values.json) console.log(JSON.stringify(data, null, 2));
  else show(data);
  if (!data.ok) process.exitCode = 1;
}
