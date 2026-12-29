import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { compare, serve } from "./engine.mjs";

test("paired comparison alternates, keeps raw rows and reports direction and range", async () => {
  const result = await compare(2, (build, run) => {
    const value = run * (build === "baseline" ? 2 : 1);
    return { newsMs: value, editorMs: value, todoMs: value, speedometer: 100 / value };
  });
  assert.deepEqual(
    result.samples.map((row) => row.build),
    ["baseline", "optimized", "optimized", "baseline"],
  );
  assert.deepEqual(result.metrics.newsMs.baseline, { min: 2, median: 3, max: 4 });
  assert.equal(result.metrics.todoMs.changePercent, -50);
  assert.equal(result.metrics.speedometer.changePercent, 100);
});

test("invalid or missing measurements never produce a report", async () => {
  await assert.rejects(
    compare(1, () => ({})),
    /at least two/,
  );
  await assert.rejects(
    compare(3, () => ({ newsMs: 1, editorMs: 2, todoMs: 3 })),
    /Invalid speedometer/,
  );
  await assert.rejects(
    compare(2, () => {
      throw new Error("app exited");
    }),
    /app exited/,
  );
});

test("local suite server serves modules and directory indexes and confines reads to the fixture", async (t) => {
  const tmp = mkdtempSync(join(tmpdir(), "bay-engine-fixture-"));
  const root = join(tmp, "suite");
  mkdirSync(root);
  writeFileSync(join(root, "index.html"), "index");
  writeFileSync(join(root, "main.mjs"), "export {}");
  writeFileSync(join(tmp, "private"), "unrelated");
  symlinkSync(join(tmp, "private"), join(root, "other"));
  const server = serve(root);
  t.after(() => {
    server.close();
    rmSync(tmp, { recursive: true, force: true });
  });
  await new Promise((resolve, reject) => server.once("error", reject).listen(0, "127.0.0.1", resolve));
  const origin = "http://127.0.0.1:" + server.address().port;
  assert.equal(await (await fetch(origin + "/")).text(), "index");
  const module = await fetch(origin + "/main.mjs?test");
  assert.equal(module.headers.get("content-type"), "text/javascript");
  assert.equal(module.headers.get("cache-control"), "no-store");
  for (const path of ["/other", "/..%2fprivate", "/missing"]) assert.equal((await fetch(origin + path)).status, 404);
});
