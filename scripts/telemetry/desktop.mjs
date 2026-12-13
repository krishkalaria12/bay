// Optional smoke test for a local GPUI bundle using the app's isolated file harness.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { readFile, writeFile, mkdir, realpath } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { gpuiRequest, inside } from "../gpui/desktop-platform.mjs";
import { session } from "../lib/instance.mjs";

function verifyFreezeStack(app, frames) {
  const uuid = execFileSync("xcrun", ["dwarfdump", "--uuid", app], { encoding: "utf8" }).match(/UUID: ([\da-f-]+)/i)?.[1];
  assert(uuid);
  const offsets = frames.filter((frame) => frame.image_uuid.toUpperCase() === uuid.toUpperCase()).map((frame) => frame.offset);
  assert(offsets.length, "The sampled stack must include the development binary");
  const base = 0x100000000;
  const addresses = offsets.map((offset) => "0x" + (base + offset).toString(16));
  const symbols = execFileSync("xcrun", ["atos", "-o", app, "-l", "0x100000000", ...addresses], { encoding: "utf8" });
  assert.match(symbols, /force_freeze/);
}

export async function desktop(root, state, dev, d1, binary) {
  const app = await realpath(binary);
  assert(inside(await realpath(join(root, "target")), app), "Use a development binary in target");
  const data = join(state, "profile");
  await mkdir(data);
  const docs = process.platform === "darwin" ? data : join(data, "BayDocuments");
  await mkdir(docs, { recursive: true });
  const save = (file, value) => writeFile(join(docs, file), JSON.stringify(value));
  const load = async (file) => JSON.parse(await readFile(join(docs, file), "utf8"));
  const id = randomUUID();
  await save("onboarding.json", { version: 1, completedAt: 1 });
  await save("session.json", session({ settings: { warnBeforeQuitting: false } }));
  await save("telemetry.json", { version: 1, sharing: true, installId: id });
  await save("telemetry-queue.json", { version: 1, events: [{ event: "usage_counts", properties: { profiles: 99 } }] });
  await save("dev-harness", {});
  const query = () => JSON.parse(d1("execute", "bay-telemetry", "--json", "--command", `SELECT event,props FROM events WHERE install_id='${id}'`))[0].results;
  for (const mode of ["first", "restart", "dry"]) {
    const env = { ...process.env, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1", BAY_DATA_DIR: data };
    if (mode !== "dry") env.BAY_TEST_TELEMETRY_ENDPOINT = `http://127.0.0.1:${dev.port}/otel/v1/logs`;
    else delete env.BAY_TEST_TELEMETRY_ENDPOINT;
    const child = spawn(app, [], { env, stdio: ["ignore", "ignore", "inherit"] });
    const alive = () => child.exitCode === null && !child.signalCode;
    const ask = (command) => gpuiRequest(data, command, { alive, timeout: 30000 });
    const action = (verb, on) => ask({ app: "telemetry", do: verb, on });
    try {
      // The harness ignores any command already on disk when it starts.
      // Retry only the read-only readiness probe with a fresh request ID.
      let initial;
      for (let i = 0; i < 30; i++) {
        try {
          initial = await gpuiRequest(data, { app: "telemetry", do: "state" }, { alive, timeout: 1000 });
          break;
        } catch (error) {
          if (error.message !== "GPUI harness timed out" || i === 29) throw error;
        }
      }
      assert.equal(initial.sharing, true);
      if (mode === "first") {
        await action("freeze");
        // A later run-loop tick moves the completed stall into the queue.
        for (let i = 0; i < 60; i++) {
          const history = await load("last-freezes.json").catch((error) => {
            if (error.code !== "ENOENT") throw error;
            return [];
          });
          if (history.some((entry) => entry.activity === "forced")) break;
          await delay(100);
        }
      }
      await action("flush");
      let result;
      for (let i = 0; i < 60; i++) {
        result = await action("state");
        if (!result.queued && result.requests + result.dry_runs > 0) break;
        // Launch and hardware probes can finish after the initial flush.
        if (i === 10 && result.queued) await action("flush");
        await delay(100);
      }
      assert.equal(result.queued, 0, JSON.stringify(result));
      if (mode === "dry") {
        assert.equal(result.requests, 0);
        assert(result.dry_runs > 0);
        await action("share", false);
        assert.equal((await action("state")).sharing, false);
        assert.deepEqual((await load("telemetry-queue.json")).events, []);
      } else {
        assert(result.requests > 0);
        const rows = query();
        const expected = mode === "first" ? ["app_launched", "usage_counts", "app_freeze"] : ["app_session_ended"];
        for (const name of expected)
          assert(
            rows.some((row) => row.event === name),
            JSON.stringify(rows),
          );
        assert(!rows.some((r) => JSON.parse(r.props).profiles));
        if (mode === "first") {
          const forced = rows
            .filter((r) => r.event === "app_freeze")
            .map((r) => JSON.parse(r.props))
            .filter((p) => p.activity === "forced");
          assert.equal(forced.length, 1);
          assert(forced[0].freeze_ms >= 600);
          if (process.platform === "darwin") verifyFreezeStack(app, JSON.parse(forced[0].frames));
        }
      }
      await ask({ app: "menu", id: "quit" }).catch(() => {});
      for (let i = 0; alive() && i < 100; i++) await delay(100);
      assert(!alive(), "Normal quit failed");
      assert.equal((await load("telemetry.json")).sessionOpen, false);
    } finally {
      if (alive()) child.kill();
    }
  }
  console.log("Desktop migration, forced freeze, quit delivery, dry-run and opt-out passed");
}
