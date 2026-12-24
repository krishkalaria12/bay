// Exercise the Rust serializer, consent/queue reload, Worker router, migrations and D1 together.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const root = fileURLToPath(new URL("../../", import.meta.url));
const worker = join(root, "apps/telemetry");
const { unstable_dev } = createRequire(join(worker, "package.json"))("wrangler");
const { key, body } = JSON.parse(
  execFileSync("cargo", ["run", "--locked", "--quiet", "-p", "bay-telemetry", "--example", "contract", "--", String(Date.now())], {
    cwd: root,
    encoding: "utf8",
  }),
);
const state = await mkdtemp(join(tmpdir(), "bay-telemetry-"));
process.chdir(worker);
const d1 = (...args) =>
  execFileSync(process.execPath, ["node_modules/wrangler/bin/wrangler.js", "d1", ...args, "--local", "--persist-to", state], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
let dev;
try {
  d1("migrations", "apply", "bay-telemetry");
  dev = await unstable_dev("src/index.ts", {
    local: true,
    ip: "127.0.0.1",
    port: 0,
    persistTo: state,
    experimental: { disableExperimentalWarning: true, watch: false, forceLocal: true },
  });
  const post = (token) =>
    dev.fetch("/otel/v1/logs", { method: "POST", headers: { "X-Bay-Key": token, "Content-Type": "application/json" }, body: JSON.stringify(body) });
  assert.equal((await post("")).status, 403);
  for (let i = 0; i < 2; i++) assert.equal((await post(key)).status, 200);
  const rows = JSON.parse(d1("execute", "bay-telemetry", "--json", "--command", "SELECT event,props FROM events ORDER BY event"))[0].results;
  assert.deepEqual(
    rows.map((r) => r.event),
    ["$exception", "app_freeze", "app_launched", "app_session_ended", "perf_summary", "usage_counts"],
  );
  assert.equal(JSON.parse(JSON.parse(rows[0].props).frames)[0].offset, 123);
  assert.deepEqual(JSON.parse(rows.at(-1).props), { tabs_opened: 3 });
  assert.equal(JSON.parse(rows.find((r) => r.event === "app_launched").props).link_only_startup, true);
  assert(!JSON.stringify(body).includes("private.invalid"));
  console.log("Rust → Worker → D1: 6 distinct events, sanitized frames, no duplicate rows");
  if (process.argv[2]) {
    const { desktop } = await import("./desktop.mjs");
    await desktop(root, state, dev, d1, join(root, process.argv[2]));
  }
} finally {
  await dev?.stop();
  await rm(state, { recursive: true, force: true });
}
