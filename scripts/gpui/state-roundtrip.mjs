// Scratch-only RN -> GPUI distribution -> RN state check. No installed app or real profile is accepted.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { launch, session, sleep } from "../lib/instance.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

if (process.platform !== "darwin") {
  const { desktopRoundtrip } = await import("./desktop-roundtrip.mjs");
  await desktopRoundtrip(
    root,
    process.argv[2] ?? join(root, process.platform === "win32" ? "dist/windows-webui-app" : "dist/linux-webui-app"),
    process.argv[3] ?? join(root, process.platform === "win32" ? "dist/windows-app" : "dist/linux-app"),
  );
  process.exit(0);
}

const rn = resolve(process.argv[2] ?? join(root, "apps/browser/build-ref/Build/Products/Release/Bay.app"));
const gpui = resolve(process.argv[3] ?? join(root, "packages/rust/target/p5-nightly-release/Bay.app"));

for (const app of [rn, gpui]) {
  assert.ok(realpathSync(app).startsWith(`${root}/`), "only a build inside this checkout may be checked");
  assert.ok(existsSync(join(app, "Contents/Info.plist")), `missing app: ${app}`);
}

assert.equal(execFileSync("plutil", ["-extract", "BayUIRuntime", "raw", join(gpui, "Contents/Info.plist")], { encoding: "utf8" }).trim(), "gpui");

const resultRoot = join(root, "packages/rust/target/roundtrip");

mkdirSync(resultRoot, { recursive: true });

const out = mkdtempSync(join(resultRoot, "run-"));
const scratch = mkdtempSync(join(tmpdir(), "bay-gpui-roundtrip-"));
const data = join(scratch, "data");

mkdirSync(data);

const offscreen = join(scratch, "offscreen.dylib");

execFileSync("clang", ["-dynamiclib", "-fobjc-arc", "-framework", "AppKit", join(root, "scripts/gpui/bench-offscreen.m"), "-o", offscreen]);

const env = { DYLD_INSERT_LIBRARIES: offscreen, BAY_DEV_CLIPBOARD: join(scratch, "clipboard.log"), BAY_DOWNLOADS_DIR: join(scratch, "downloads") };

mkdirSync(env.BAY_DOWNLOADS_DIR);

const evidence = {
  data,
  scratch,
  gpuiLog: join(scratch, "gpui.log"),
  rn,
  gpui,
  stages: [],
  limitations: ["Only scratch documents are asserted. A signed Sparkle update and real sign-ins/passkeys still need distribution acceptance."],
};

function frontmost(pid) {
  const front = execFileSync("lsappinfo", ["front"], { encoding: "utf8" }).trim();
  const details = execFileSync("lsappinfo", ["info", "-only", "pid", front], { encoding: "utf8" });
  assert.ok(!new RegExp(`\\bpid\\s*=\\s*${pid}\\b`).test(details), "test instance became frontmost");
}

async function gpuiAsk(command, timeout = 15000) {
  const id = `${Date.now()}-${Math.random()}`;
  writeFileSync(join(data, "dev-eval.js"), `// ${id}\n${JSON.stringify(command)}`);

  for (const until = Date.now() + timeout; Date.now() < until; await sleep(50)) {
    try {
      const answer = JSON.parse(readFileSync(join(data, "dev-eval-result.json"), "utf8"));

      if (answer.id !== id) continue;

      if (answer.error) throw new Error(answer.error);

      return answer.result;
    } catch (error) {
      if (error.code !== "ENOENT" && !(error instanceof SyntaxError)) throw error;
    }
  }

  throw new Error("GPUI harness timed out");
}

function writeEvidence() {
  writeFileSync(join(out, "result.json"), `${JSON.stringify(evidence, null, 2)}\n`);
}

let native = null;
let rust = null;

try {
  native = await launch(rn, {
    data,
    probe: true,
    js: "none",
    onboarded: true,
    env,
    session: session({
      tabs: [
        { id: "roundtrip-a", url: "about:blank", title: "First" },
        { id: "roundtrip-b", url: "about:blank", title: "Second" },
      ],
      settings: { tabLayout: "sidebar", appearance: "light" },
    }),
  });
  frontmost(native.pid);
  await native.eval('nn.store.getState().updateSettings({ appearance: "dark" }); return true;');
  await sleep(1500);
  const first = await native.eval("return { tabs: Object.keys(nn.store.getState().tabs).sort(), appearance: nn.store.getState().settings.appearance };");
  assert.equal(first.appearance, "dark");
  assert.ok(
    ["roundtrip-a", "roundtrip-b"].every((id) => first.tabs.includes(id)),
    "RN must restore both fixture tabs",
  );
  await native.quit({ graceful: false });
  native = null;
  evidence.stages.push({ stage: "rn-write", ...first });

  const log = openSync(join(scratch, "gpui.log"), "a");
  rust = spawn(join(root, "scripts/gpui/test-start.sh"), [gpui, data, offscreen], { env: { ...process.env, ...env }, stdio: ["ignore", log, log] });
  closeSync(log);
  await sleep(4000);
  assert.equal(rust.exitCode, null, "GPUI exited before loading scratch data");
  frontmost(rust.pid);
  // Harness::new ignores an existing request, so a read-only handshake may be repeated during startup.
  let loaded = null;

  for (const until = Date.now() + 60000; !loaded && Date.now() < until;) {
    assert.equal(rust.exitCode, null, "GPUI exited before its store became ready");

    try {
      loaded = await gpuiAsk({ get: "session" }, 1500);
    } catch (error) {
      if (error.message !== "GPUI harness timed out") throw error;
    }
  }

  assert.ok(loaded, "GPUI store must answer the startup handshake");
  assert.equal(loaded.settings.appearance, "dark");
  assert.ok(
    first.tabs.every((id) => loaded.tabs.some((tab) => tab.id === id)),
    "GPUI must keep every tab written by RN",
  );
  await gpuiAsk({ run: "updateSettings", args: { appearance: "light" } });
  await sleep(1500);
  const stopped = new Promise((done) => rust.once("exit", done));
  rust.kill("SIGTERM");
  const stopTimer = setTimeout(() => rust?.kill("SIGKILL"), 5000);
  await stopped;
  clearTimeout(stopTimer);
  rust = null;
  evidence.stages.push({ stage: "gpui-read-write", tabs: loaded.tabs.map((tab) => tab.id).sort(), appearance: "light" });

  native = await launch(rn, { data, probe: true, js: "none", onboarded: true, env });
  frontmost(native.pid);
  const last = await native.eval("return { tabs: Object.keys(nn.store.getState().tabs).sort(), appearance: nn.store.getState().settings.appearance };");
  assert.equal(last.appearance, "light");
  assert.ok(
    loaded.tabs.every((tab) => last.tabs.includes(tab.id)),
    "RN must keep every tab written by GPUI",
  );
  await native.quit({ graceful: false });
  native = null;
  evidence.stages.push({ stage: "rn-read", ...last });
  evidence.passed = true;
  writeEvidence();
  console.log(`PASS RN -> GPUI distribution -> RN: ${join(out, "result.json")}`);
} catch (error) {
  evidence.passed = false;
  evidence.error = String(error);
  writeEvidence();
  throw error;
} finally {
  if (native) await native.quit({ graceful: false });

  if (rust) rust.kill("SIGTERM");
}
