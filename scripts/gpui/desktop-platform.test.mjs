import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  cpuSample,
  foregroundEvidence,
  gpuiRequest,
  inside,
  linuxStat,
  prepareDesktopDocuments,
  processTree,
  temporaryFixture,
  windowsProcesses,
} from "./desktop-platform.mjs";

test("native launch seeds the host document root and preserves it across runtime relaunches", () => {
  const data = mkdtempSync(join(tmpdir(), "bay-gpui-documents-"));

  try {
    const fixture = { tabs: [{ id: "roundtrip-a" }] };
    const documents = prepareDesktopDocuments(data, fixture);
    assert.equal(documents, join(data, "BayDocuments"));
    assert.deepEqual(JSON.parse(readFileSync(join(documents, "session.json"), "utf8")), fixture);
    assert.equal(existsSync(join(data, "session.json")), false);

    for (const name of ["onboarding.json", "perf-probe", "dev-harness"]) assert.ok(existsSync(join(documents, name)), name);

    const changed = { tabs: [{ id: "roundtrip-b" }] };
    writeFileSync(join(documents, "session.json"), JSON.stringify(changed));
    prepareDesktopDocuments(data);
    assert.deepEqual(JSON.parse(readFileSync(join(documents, "session.json"), "utf8")), changed);
  } finally {
    rmSync(data, { recursive: true });
  }
});

test("Windows CIM counters preserve creation identity and convert 100 ns CPU units", () => {
  assert.deepEqual(
    windowsProcesses(
      [{ ProcessId: 42, ParentProcessId: 41, CreationDate: "/Date(123456)/", KernelModeTime: "10000000", UserModeTime: "5000000", WorkingSetSize: "2097152" }],
      1000,
    ),
    [{ pid: 42, ppid: 41, started: "/Date(123456)/", cpuNs: 1.5e9, rssBytes: 2 ** 21, at: 1000 }],
  );
});

test("Linux stat accounts CPU ticks and resident pages despite parentheses in comm", () => {
  const fields = Array(22).fill("0");
  fields[0] = "S";
  fields[1] = "41";
  fields[11] = "120";
  fields[12] = "30";
  fields[19] = "12345";
  fields[21] = "512";
  assert.deepEqual(linuxStat(`42 (bay renderer (test)) ${fields.join(" ")}`, 100, 4096, 1000), {
    pid: 42,
    ppid: 41,
    started: "12345",
    cpuNs: 1.5e9,
    rssBytes: 2 ** 21,
    at: 1000,
  });
});

test("process tree includes descendants once and excludes unrelated processes", () => {
  const rows = [
    { pid: 3, ppid: 2 },
    { pid: 1, ppid: 0 },
    { pid: 2, ppid: 1 },
    { pid: 9, ppid: 0 },
  ];

  assert.deepEqual(
    processTree(rows, 1).map((row) => row.pid),
    [1, 2, 3],
  );
  assert.throws(() => processTree(rows, 7), /exited/);
});

test("CPU accounting rejects reused PIDs and reports helper churn without inventing wakeups", () => {
  const before = [
    { pid: 1, started: "a", cpuNs: 0, at: 1000 },
    { pid: 2, started: "b", cpuNs: 0, at: 1000 },
  ];

  const after = [
    { pid: 1, started: "a", cpuNs: 1e9, at: 3000 },
    { pid: 2, started: "c", cpuNs: 9e9, at: 3000 },
  ];

  assert.deepEqual(cpuSample(before, after), {
    cpuPercent: 50,
    matchedPids: [1],
    startedOrExited: true,
    idleWakeupsPerSecond: null,
    interruptWakeupsPerSecond: null,
  });
  assert.throws(() => cpuSample(before, [{ ...after[0], cpuNs: -1 }]), /invalid process CPU/);
});

test("scratch containment rejects parent and sibling paths", () => {
  const root = join(tmpdir(), "root");
  assert.equal(inside(root, root), false);
  assert.equal(inside(root, join(root, "..", "root-other")), false);
  assert.equal(inside(root, join(root, "data")), true);
});

test("GPUI harness matches request ids, propagates app errors and checks process ownership", async () => {
  const data = mkdtempSync(join(tmpdir(), "bay-gpui-a11y-"));

  try {
    assert.equal(temporaryFixture(data, "bay-gpui-a11y-"), true);

    const answer = (result) => {
      const id = readFileSync(join(data, "dev-eval.js"), "utf8").split("\n")[0].slice(3);
      writeFileSync(join(data, "dev-eval-result.json"), JSON.stringify({ id, ...result }));
    };

    writeFileSync(join(data, "dev-eval-result.json"), JSON.stringify({ id: "stale", result: "ignored" }));
    const read = gpuiRequest(data, { get: "session" });
    answer({ result: { tabs: [] } });
    assert.deepEqual(await read, { tabs: [] });
    const failed = gpuiRequest(data, { get: "settings" });
    answer({ error: "fixture error" });
    await assert.rejects(failed, /fixture error/);
    await assert.rejects(gpuiRequest(data, { get: "session" }, { alive: () => false }), /GPUI exited/);
  } finally {
    rmSync(data, { recursive: true });
  }
});

test("foreground adapter validates PIDs before running an OS command", () => {
  assert.throws(() => foregroundEvidence(NaN), /invalid measured PID/);
  assert.throws(() => foregroundEvidence(-1), /invalid measured PID/);
});
