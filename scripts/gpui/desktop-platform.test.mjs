import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { gpuiRequest } from "./desktop-platform.mjs";

function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), "harness-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));

  return dir;
}

test("a fast reply beats the first 50 ms tick and ignores a stale answer", async (t) => {
  const data = fixture(t);
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  const result = join(data, "dev-eval-result.json");
  writeFileSync(result, JSON.stringify({ id: "old", result: 1 }));
  const pending = gpuiRequest(data, { get: "windows" });
  const id = readFileSync(join(data, "dev-eval.js"), "utf8").split("\n")[0].slice(3);
  const tmp = join(data, "reply.tmp");
  writeFileSync(tmp, JSON.stringify({ id, result: 2 }));
  renameSync(tmp, result);
  t.mock.timers.tick(3);
  assert.equal(await pending, 2);
});

test("stop waiting when the app exits", async (t) => {
  await assert.rejects(gpuiRequest(fixture(t), {}, { alive: () => false }), /GPUI exited/);
});

test("a missing response times out", async (t) => {
  await assert.rejects(gpuiRequest(fixture(t), {}, { timeout: 25 }), /GPUI harness timed out/);
});
