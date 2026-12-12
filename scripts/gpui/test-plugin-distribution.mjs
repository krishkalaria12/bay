// Run from the repo root with a development app and CLI built from this checkout.
// Terminal control owns the browser port, so no remote-debugging port is set.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, openSync, closeSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const binary = resolve(process.argv[2] ?? "target/gpui/Bay GPUI.app/Contents/MacOS/bay");
const cli = resolve(process.argv[3] ?? "target/debug/bay");
assert(binary.startsWith(resolve("target") + "/") && existsSync(binary), "Use a local development app under target");
const scratch = mkdtempSync(resolve("target/plugin-release-"));
const data = join(scratch, "profile");
mkdirSync(data);
const env = { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1" };
delete env.BAY_REMOTE_DEBUGGING_PORT;
const file = (name) => join(data, name);
const save = (name, value) => writeFileSync(file(name), JSON.stringify(value));
const read = (path) => JSON.parse(readFileSync(path, "utf8"));
save("onboarding.json", { version: 1, completedAt: 1 });
save("session.json", {
  version: 2,
  settings: { cliControl: true, warnBeforeQuitting: false },
  spaces: { default: { id: "default", name: "Personal", color: "plum", createdAt: 0 } },
  spaceOrder: ["default"],
  windowOrder: ["w1"],
  focusedWindowId: "w1",
  windows: [{ id: "w1", incognito: false, sidebarOpen: true, frame: [80, 80, 1200, 800], createdAt: 1, spaceId: "default", tabIds: [], activeTabIds: {} }],
  tabs: [],
  groups: [],
  splits: [],
  closedTabs: [],
  closedWindows: [],
  closedGroups: [],
  cleanedTabs: [],
});
let child;
let seq = 0;
const launch = () => {
  const log = openSync(file("app.log"), "a");
  child = spawn(binary, [], { env, stdio: ["ignore", log, log] });
  closeSync(log);
};
async function until(description, probe, timeout = 20000) {
  for (const end = Date.now() + timeout; Date.now() < end; await delay(80)) {
    if (child.exitCode !== null || child.signalCode) throw Error("App stopped during " + description);
    const result = await probe();
    if (result) return result;
  }
  throw Error("Timed out waiting for " + description);
}
async function ask(command) {
  const id = "plugin-" + process.pid + "-" + ++seq;
  writeFileSync(file("request.tmp"), "// " + id + "\n" + JSON.stringify(command) + "\n");
  renameSync(file("request.tmp"), file("dev-eval.js"));
  const answer = await until("desktop response", () => {
    if (!existsSync(file("dev-eval-result.json"))) return;
    const value = read(file("dev-eval-result.json"));
    if (value.id === id) return value;
  });
  if (answer.error) throw Error(answer.error);
  return answer.result;
}
const plugins = (args = {}) => ask({ app: "plugins", ...args });
const find = async (id) => (await plugins()).plugins.find((p) => p.id === id);
async function review(accept, title) {
  const prompt = await until("consent dialog", async () => (await ask({ app: "prompts" }))?.dialogs?.[0]);
  assert.match(prompt.title, title);
  await ask({ app: "prompts", dev: { answer: "dialog", accept } });
  await until("consent completion", async () => !(await ask({ app: "prompts" }))?.dialogs?.length);
}
async function quit() {
  if (!child || child.exitCode !== null || child.signalCode) return;
  await ask({ app: "menu", id: "quit" }).catch(() => {});
  for (let n = 0; n < 60 && child.exitCode === null && !child.signalCode; n++) await delay(100);
  if (child.exitCode === null && !child.signalCode) {
    child.kill();
    throw Error("Scratch browser did not quit cleanly");
  }
}
const run = (...args) => execFileSync(cli, ["plugins", ...args], { env, encoding: "utf8", timeout: 45000 });
const request = (...args) => JSON.parse(run(...args));
const author = join(scratch, "sample");
const dist = join(author, "dist");
const installed = file("Plugins/sample");
let passed = false;
try {
  run("init", author);
  run("check", dist);
  assert.match(run("test", dist, "--command", "hello"), /Hello/);
  launch();
  await until("terminal control", () => existsSync(file("Chromium/BayControl.json")));
  await until("desktop plugin service", async () => (await plugins()).loaded);
  console.log("Desktop ready", (await ask({ app: "cli" })).server?.state);
  await plugins({ do: "add", path: dist });
  await review(false, /Add/);
  assert(!existsSync(installed));
  await plugins({ do: "add", path: dist });
  await review(true, /Add/);
  await until("approved installation", async () => (await find("sample"))?.status === "running");
  assert.deepEqual(readFileSync(join(installed, "main.js")), readFileSync(join(dist, "main.js")));
  await plugins({ do: "catalogInstall", id: "dashboard" });
  await review(true, /Add/);
  await until("offline catalog", async () => (await find("dashboard"))?.status === "running");
  console.log("Folder consent and offline catalog passed");
  assert(request("catalog").some((item) => item.id === "dashboard"));
  const dashboard = file("Plugins/dashboard/main.js");
  const approved = readFileSync(dashboard);
  const metadata = join(scratch, "dashboard.json");
  writeFileSync(metadata, readFileSync("packages/plugin-catalog/dashboard.json"));
  const payload = readFileSync("packages/plugin-catalog/dashboard.bayplugin");
  payload[0] ^= 1;
  writeFileSync(join(scratch, "dashboard.bayplugin"), payload);
  request("update", "--catalog", "dashboard", metadata);
  await review(true, /couldn.t change/);
  assert.deepEqual(readFileSync(dashboard), approved);
  request("update", "--catalog", "dashboard");
  await review(true, /couldn.t change/);
  assert.equal((await find("dashboard")).status, "running");
  assert.deepEqual(readFileSync(dashboard), approved);
  request("install", "--catalog", "tiling");
  await review(false, /Add/);
  assert(!existsSync(file("Plugins/tiling")));
  const catalogEntry = (id) => request("catalog").find((item) => item.id === id);
  assert.equal(catalogEntry("dashboard").installed, catalogEntry("dashboard").version);
  assert.equal(catalogEntry("tiling").idInUse, false);
  request("install", resolve("docs/plugins/tiling"));
  await review(true, /Add/);
  await until("local catalog ID", async () => await find("tiling"));
  assert.equal(catalogEntry("tiling").installed, null);
  assert.equal(catalogEntry("tiling").idInUse, true);
  request("update", "--catalog", "tiling");
  await review(true, /couldn.t change/);
  request("remove", "tiling");
  await review(true, /Remove/);
  await until("local removal", async () => !(await find("tiling")));
  assert.equal(catalogEntry("tiling").idInUse, false);
  request("update", dist);
  await review(false, /Update/);
  assert(request("list").some((item) => item.id === "sample"));
  const input = "literal $(not-a-shell) ; *";
  const invoke = () => request("run", "sample:hello", "--input", JSON.stringify(input));
  assert.deepEqual(invoke(), { message: "Hello, " + input + "!", count: 1 });
  request("remove", "sample");
  await review(true, /Remove/);
  await until("removal", async () => !(await find("sample")));
  request("dev", dist);
  await review(true, /Add/);
  await until("watcher", async () => (await find("sample"))?.development?.startsWith("Watching"));
  const script = join(dist, "main.js");
  const manifest = join(dist, "manifest.json");
  const original = read(manifest);
  writeFileSync(manifest, "{");
  await until("invalid save", async () => {
    const p = await find("sample");
    return p?.development && !p.development.startsWith("Watching");
  });
  assert.equal(invoke().count, 1);
  writeFileSync(script, readFileSync(script, "utf8").replace("Hello, ", "Updated, "));
  writeFileSync(manifest, JSON.stringify(original));
  await until(
    "changed code",
    async () => readFileSync(join(installed, "main.js"), "utf8").includes("Updated, ") && (await find("sample"))?.status === "running",
  );
  assert.deepEqual(invoke(), { message: "Updated, " + input + "!", count: 2 });
  original.capabilities.push({ kind: "ui.append", scope: { type: "named", name: "right" } });
  writeFileSync(manifest, JSON.stringify(original));
  await until("access review", async () => (await find("sample"))?.development?.includes("review"));
  assert.equal(read(join(installed, "manifest.json")).capabilities.length, 1);
  request("dev", dist);
  await review(false, /Update/);
  assert.equal(invoke().count, 3);
  await quit();
  launch();
  await until("terminal control", () => existsSync(file("Chromium/BayControl.json")));
  await until("offline restart", async () => (await find("dashboard"))?.status === "running" && (await find("sample"))?.status === "running");
  assert.equal(invoke().count, 4);

  // A rejected change stays pending across restart. Approve it with a timer
  // and a view, then prove each subsequent save replaces the previous host.
  original.capabilities.push({ kind: "timers", scope: { type: "named", name: "refresh" } });
  writeFileSync(manifest, JSON.stringify(original));
  const source =
    readFileSync(script, "utf8") +
    `
    bay.timers.set({name:"refresh",ms:60000});
    bay.ui.mount({slot:"right",mode:"append",view:{type:"text",text:"Reload test"}});
  `;
  writeFileSync(script, source);
  request("dev", dist);
  await review(true, /Update/);
  const host = async (id) => {
    const plugin = await find(id);
    return Number(plugin?.diagnostics.find((line) => line.startsWith("Host PID"))?.split(" ")[2]);
  };
  const ready = async (previous) =>
    until("single live timer and view", async () => {
      const pid = await host("sample");
      if (!pid || pid === previous) return false;
      const state = await plugins();
      const sample = state.plugins.find((item) => item.id === "sample");
      return (
        sample?.status === "running" &&
        sample.diagnostics[0].startsWith("1 timers ") &&
        state.nativeViews.filter((view) => view.plugin === "sample").length === 1 &&
        pid
      );
    });
  const unaffected = await host("dashboard");
  assert(unaffected > 0);
  let pid = await ready();
  for (let n = 0; n < 2; n++) {
    const previous = pid;
    writeFileSync(script, source + "// save " + n);
    pid = await ready(previous);
    await until("previous host exit", () => {
      try {
        process.kill(previous, 0);
        return false;
      } catch (error) {
        if (error.code !== "ESRCH") throw error;
        return true;
      }
    });
    assert.equal(await host("dashboard"), unaffected);
    assert.equal(invoke().count, 5 + n);
  }
  console.log("Repeated reloads replaced the host, timer and view without restarting dashboard");
  await quit();
  passed = true;
  console.log("Authenticated plugin commands, reload and offline restart passed");
} finally {
  if (passed) rmSync(scratch, { recursive: true, force: true });
  else {
    console.error("Inspect scratch profile", data);
    await quit();
  }
}
