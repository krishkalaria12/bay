import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { gpuiRequest, inside, prepareDesktopDocuments, temporaryFixture } from "./desktop-platform.mjs";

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
