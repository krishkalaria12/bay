// Mods in a scratch copy of the app: preview, apply, order, undo, reset, a refused package and every way back to Bay's own
// sidebar. Run from the repo root with a development app built from this checkout.
import assert from "node:assert/strict";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { spawn, execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";
import { binaryOf } from "../lib/instance.mjs";
import { gpuiRequest } from "./desktop-platform.mjs";

const bundle = resolve(process.argv[2] ?? "target/gpui/Bay GPUI.app");
const binary = binaryOf(bundle);
assert(binary.startsWith(resolve("target") + "/") && existsSync(binary), "Use a local development app under target");
// Not in the checkout: macOS asks before an app may read the Desktop folder.
const scratch = realpathSync(mkdtempSync(join(tmpdir(), "bay-mods-")));
const data = join(scratch, "profile");
mkdirSync(data);
const file = (name) => join(data, name);
const save = (name, value) => writeFileSync(file(name), JSON.stringify(value));
const read = (name) => JSON.parse(readFileSync(file(name), "utf8"));
const fixture = (name) => resolve("packages/plugin-sdk/mod-fixtures", name);

save("onboarding.json", { version: 1, completedAt: 1 });
save("session.json", {
  version: 2,
  settings: { warnBeforeQuitting: false },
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
const alive = () => child.exitCode === null && child.signalCode === null;
const ask = (command) => gpuiRequest(data, command, { timeout: 20000, alive });
const mods = async () => (await ask({ app: "plugins" })).mods;
const step = (name, id, on) => ask({ app: "plugins", do: "mod", step: name, id, on });

async function until(description, probe, timeout = 20000) {
  for (const end = Date.now() + timeout; Date.now() < end; await delay(80)) {
    assert(alive(), "App stopped during " + description);
    const result = await probe();
    if (result) return result;
  }
  throw Error("Timed out waiting for " + description);
}

async function launch(extra = {}) {
  const log = openSync(file("app.log"), "a");
  const env = { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1", ...extra };
  delete env.BAY_REMOTE_DEBUGGING_PORT;
  child = spawn(binary, [], { env, stdio: ["ignore", log, log] });
  closeSync(log);
  await until(
    "the plugin service",
    async () => {
      const state = await gpuiRequest(data, { app: "plugins" }, { timeout: 1500, alive }).catch(() => null);
      return state?.loaded;
    },
    40000,
  );
}

async function quit() {
  if (!child || !alive()) return;
  await ask({ app: "menu", id: "quit" }).catch(() => {});
  for (let n = 0; n < 60 && alive(); n++) await delay(100);
  if (alive()) {
    child.kill();
    throw Error("Scratch browser did not quit cleanly");
  }
}

const PLAIN_WINDOW = { font: null, accent: null, colors: [], intensity: null };
const PLAIN = { radius: null, stripe: false, muted: false, largeEssentials: false, textStep: 0, ...PLAIN_WINDOW };

/** Waits until the window's rows were drawn with `want` over Bay's own look. */
async function drawn(window, want, why) {
  const expected = { ...PLAIN, ...want };
  let last;
  try {
    await until(why, async () => {
      last = (await mods()).windows[window];
      return last && Object.entries(expected).every(([key, value]) => isDeepStrictEqual(last[key], value));
    });
  } catch (error) {
    throw Error(`${error.message}: ${window} has ${JSON.stringify(last)}, not ${JSON.stringify(expected)}`);
  }
}

/** The error Bay shows for a package or a change it refuses. */
async function refused(pattern) {
  await until("the refusal", async () => (await ask({ app: "prompts" }))?.dialogs?.[0]);
  await until(`a reason like ${pattern}`, async () => {
    const { windows } = await ask({ app: "a11y", enabled: true });
    return windows.some(({ tree }) => tree?.texts.some(({ text }) => pattern.test(text)));
  });
  await ask({ app: "prompts", dev: { answer: "dialog", accept: true } });
  await until("the refusal to close", async () => !(await ask({ app: "prompts" }))?.dialogs?.length);
}

const preview = (id) => until(`the preview of ${id}`, async () => (await mods()).preview?.id === id);

async function apply(id) {
  await step("choose", id);
  await preview(id);
  await step("apply");
  await until(`${id} to be added`, async () => (await mods()).on.includes(id));
}

const order = async () => (await mods()).order;

/** A mod has no process: none of the app's children is a plugin host. */
function noHosts() {
  const all = execFileSync("ps", ["-axo", "ppid=,command="], { encoding: "utf8", maxBuffer: 1 << 26 }).split("\n");
  const hosts = all.filter((line) => Number(line.trim().split(/\s+/)[0]) === child.pid && /plugin-(host|network|runtime)/.test(line));
  assert.deepEqual(hosts, []);
}

let passed = false;
try {
  await launch();
  await drawn("w1", {}, "Bay's own sidebar");
  assert.equal(existsSync(file("plugin-mods.json")), false);

  // A preview shows in the window it was opened from, and leaves nothing behind.
  const other = await ask({ run: "createWindow", args: { space: "default" } });
  await until("the second window", async () => (await mods()).windows[other]);
  await step("choose", "square-tabs");
  await preview("square-tabs");
  const shownIn = (await mods()).preview.window;
  const beside = shownIn === "w1" ? other : "w1";
  await drawn(shownIn, { radius: 0 }, "the preview");
  await drawn(beside, {}, "the other window during a preview");
  await step("show", "", false);
  await drawn(shownIn, {}, "the original");
  await step("show", "", true);
  await drawn(shownIn, { radius: 0 }, "the preview again");
  await step("cancel");
  await drawn(shownIn, {}, "a cancelled preview");
  assert.equal(existsSync(file("Plugins/square-tabs")), false);
  assert.equal(existsSync(file("plugin-mods.json")), false);
  console.log("Preview stays in its window and leaves nothing behind");

  // Apply reaches every regular window, and quitting in a preview keeps only what was applied.
  await apply("square-tabs");
  await drawn("w1", { radius: 0 }, "the applied mod");
  await drawn(other, { radius: 0 }, "the applied mod in the other window");
  for (const id of ["active-stripe", "ghost-tabs", "big-essentials"]) await apply(id);
  const all = { radius: 0, stripe: true, muted: true, largeEssentials: true };
  await drawn("w1", all, "four mods together");
  assert.deepEqual(await order(), ["big-essentials", "ghost-tabs", "active-stripe", "square-tabs"]);
  noHosts();
  console.log("Four mods apply together without a process");

  // Private windows and top tabs keep Bay's look.
  const hidden = await ask({ run: "createWindow", args: { incognito: true } });
  await drawn(hidden, {}, "a private window");
  await ask({ run: "updateSettings", args: { tabLayout: "top" } });
  await until("tabs at the top without a sidebar to change", async () => {
    const { windows } = await ask({ app: "a11y", enabled: true });
    const text = JSON.stringify(windows);
    return text.includes("Tab Strip") && !text.includes("sidebar-rows");
  });
  await ask({ run: "updateSettings", args: { tabLayout: "sidebar" } });
  await drawn("w1", all, "the sidebar again");
  await ask({ run: "closeWindow", args: { id: hidden } });
  console.log("Private windows and top tabs are left alone");

  // A mod that overlaps goes first, and the order decides.
  await ask({ app: "plugins", do: "add", path: fixture("soft-focus") });
  await preview("soft-focus");
  const draft = (await mods()).preview.styles;
  assert.deepEqual(draft["sidebar.tab.radius"], { value: 8, source: "soft-focus", overridden: ["square-tabs"] });
  assert.deepEqual(draft["sidebar.tab.active.indicator"].overridden, ["active-stripe"]);
  await step("apply");
  await drawn("w1", { ...all, radius: 8 }, "the overlapping mod");
  for (let n = 0; n < 4; n++) await step("down", "soft-focus");
  await until("the new order", async () => (await order()).at(-1) === "soft-focus");
  await drawn("w1", all, "the order's winner");
  await step("undo");
  await until("the order before", async () => (await order()).at(-2) === "soft-focus");
  await drawn("w1", { ...all, radius: 8 }, "the look before the last move");
  assert.equal((await mods()).undo, false);
  console.log("Conflicts, order and undo passed");

  // A whole look: its font and colors reach a window with tabs at the top too, and never a private one.
  const paper = { font: "serif", accent: "#B5651D", colors: ["#E8D5B0", "#C9A66B"], intensity: 40 };
  await apply("paper");
  await drawn("w1", { ...all, ...paper, radius: 4, textStep: 2 }, "a whole look");
  const secret = await ask({ run: "createWindow", args: { incognito: true } });
  await drawn(secret, {}, "a private window beside a whole look");
  await ask({ run: "closeWindow", args: { id: secret } });
  await step("choose", "terminal");
  await preview("terminal");
  const tried = (await mods()).preview.window;
  await drawn(tried, { ...all, font: "mono", accent: "#3FB950", colors: ["#1F6F3A", "#30363D"], intensity: 35, textStep: -1 }, "another look tried");
  await drawn(tried === "w1" ? other : "w1", { ...all, ...paper, radius: 4, textStep: 2 }, "the other window meanwhile");
  await step("cancel");
  await ask({ app: "plugins", do: "remove", id: "paper" });
  await drawn("w1", { ...all, radius: 8 }, "the look before");
  console.log("Whole looks passed");

  // A refused package, new or an update, leaves what's installed as it was.
  const kept = readFileSync(file("Plugins/soft-focus/manifest.json"), "utf8");
  await ask({ app: "plugins", do: "add", path: fixture("invalid-mod") });
  await refused(/radius/);
  assert.equal(existsSync(file("Plugins/invalid-mod")), false);
  const broken = join(scratch, "broken");
  mkdirSync(broken);
  writeFileSync(join(broken, "manifest.json"), kept.replace('"radius": 8', '"radius": 80'));
  await ask({ app: "plugins", do: "add", path: broken });
  await refused(/radius/);
  writeFileSync(join(broken, "manifest.json"), kept);
  writeFileSync(join(broken, "main.js"), "bay.log('no');");
  await ask({ app: "plugins", do: "add", path: broken });
  await refused(/main\.js/);
  assert.equal(readFileSync(file("Plugins/soft-focus/manifest.json"), "utf8"), kept);
  await drawn("w1", { ...all, radius: 8 }, "the installed mod after a refusal");
  console.log("Refused packages leave the installed ones alone");

  // The mods' kill switch leaves the plugins running.
  await ask({ app: "plugins", do: "add", path: resolve("docs/plugins/tiling") });
  await until("consent for a plugin", async () => (await ask({ app: "prompts" }))?.dialogs?.[0]);
  await ask({ app: "prompts", dev: { answer: "dialog", accept: true } });
  const tiling = async () => (await ask({ app: "plugins" })).plugins.find((p) => p.id === "tiling")?.status;
  await until("the plugin", async () => (await tiling()) === "running");
  await step("halt", "", true);
  await drawn("w1", {}, "mods turned off for the release");
  assert.equal(await tiling(), "running");
  await step("halt", "", false);
  await drawn("w1", { ...all, radius: 8 }, "mods turned on again");
  await ask({ app: "plugins", do: "remove", id: "tiling" });
  await until("the plugin's removal", async () => !(await tiling()));
  console.log("The mods switch leaves plugins running");

  // Restart: a preview is gone, the choices stay. Safe Mode draws Bay's own sidebar from the first frame.
  await step("choose", "square-tabs");
  await delay(300);
  await quit();
  await launch();
  assert.equal((await mods()).preview, null);
  await drawn("w1", { ...all, radius: 8 }, "the choices after a restart");
  await quit();
  await launch({ BAY_PLUGIN_SAFE_MODE: "1" });
  await drawn("w1", {}, "Safe Mode");
  assert.equal((await mods()).on.length, 5);
  await quit();
  console.log("Restart and Safe Mode passed");

  // A damaged order falls back to Bay's sidebar with the approvals kept, until Reset Mods writes a new one.
  writeFileSync(file("plugin-mods.json"), "{");
  await launch();
  await drawn("w1", {}, "a damaged list of mods");
  assert.match((await mods()).damaged, /plugin-mods\.json/);
  assert.equal(readFileSync(file("plugin-mods.json"), "utf8"), "{");
  await step("reset");
  await until("a new list", async () => (await mods()).damaged === null);
  assert.deepEqual(read("plugin-mods.json"), { order: [], enabled: [] });
  assert.equal((await order()).length, 5);
  await ask({ app: "plugins", do: "enable", id: "active-stripe" });
  await drawn("w1", { stripe: true }, "an approved mod turned on again");

  // Reset turns everything off and can be undone.
  await step("reset");
  await drawn("w1", {}, "Reset Mods");
  await step("undo");
  await drawn("w1", { stripe: true }, "the undone reset");

  // An installed copy that was edited isn't what was approved.
  const edited = file("Plugins/active-stripe/manifest.json");
  writeFileSync(edited, readFileSync(edited, "utf8").replace('"1.0.0"', '"1.0.1"'));
  await ask({ app: "plugins", do: "reload" });
  await drawn("w1", {}, "an edited mod");
  await ask({ app: "plugins", do: "remove", id: "active-stripe" });
  await until("the mod's removal", async () => !(await order()).includes("active-stripe"));
  assert(!read("plugin-mods.json").enabled.includes("active-stripe"));
  await quit();
  passed = true;
  console.log("Damaged lists, reset and edited packages passed");
} finally {
  if (passed) rmSync(scratch, { recursive: true, force: true });
  else {
    console.error("Inspect scratch profile", data);
    await quit().catch(() => {});
  }
}
