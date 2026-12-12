// Exercise real browser and page capabilities through desktop command turns.
// All pages, manifests, approvals, settings and browsing data are disposable.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { launch, sleep } from "../lib/instance.mjs";

const bundle = process.argv[2] ?? "target/gpui/Bay GPUI.app";
const cli = process.argv[3] ?? "target/debug/bay";
const scratch = mkdtempSync(resolve("target/plugin-browser-"));
const data = join(scratch, "profile");
mkdirSync(data);
const id = "browser-lab";
const seen = new Set();
const server = createServer((req, res) => {
  seen.add(req.url);
  res.writeHead(200, { "Content-Type": "text/html", "Cache-Control": "no-store" });
  res.end(`<!doctype html><title>Loopback lab</title>
    <body style="height:3000px"><h1>Local sample</h1>
    <button id="check" onclick="this.textContent='Selected';fetch('/clicked')">Select</button>
    <button disabled id="disabled">Disabled</button>
    <script>
      addEventListener("scroll", () => { if(scrollY > 0) fetch('/scrolled'); }, {once:true});
      requestAnimationFrame(() => requestAnimationFrame(() => fetch('/ready')));
    </script>`);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = "http://127.0.0.1:" + server.address().port;
const named = (kind, name) => ({ kind, scope: { type: "named", name } });
const browser = (kind) => ({ kind, scope: { type: "browser", window: "current", profile: "current", private: false } });
function prepare(plugin, options, source) {
  const path = join(scratch, plugin);
  mkdirSync(path);
  writeFileSync(join(path, "manifest.json"), JSON.stringify({ manifestVersion: 2, apiVersion: 1, id: plugin, name: plugin, version: "1.0.0", ...options }));
  writeFileSync(join(path, "main.js"), source);
  execFileSync(cli, ["plugins", "check", path]);
  return path;
}

// Stringified and run inside Bay's plugin host, with no Node globals.
function lab(base) {
  const check = (ok, message) => {
    if (!ok) throw new Error(message);
  };
  const snapshot = () => bay.browser.snapshot();
  const act = async (action, fields = {}) => {
    const { window, profile } = await snapshot();
    const result = await bay.browser.mutate({ windowId: window.id, profileId: profile.id, action, ...fields });
    check(result?.id, "No result from " + action);
    return result.id;
  };
  const rejected = async (run) => {
    try {
      await run();
    } catch {
      return;
    }
    throw new Error("Expected rejection");
  };
  const command = (name, run) =>
    bay.commands.on(name, async () => {
      try {
        await run();
        console.log("passed " + name);
      } catch (error) {
        console.log("failed " + name + " " + error.message);
      }
    });
  let cursor;
  let change;
  bay.settings.onChange((settings) => {
    if (settings.label === "new") console.log("setting changed");
  });
  bay.events.on("browser.changed", (event) => {
    change = event.cursor;
    if (cursor) console.log("change received");
  });
  bay.hooks.on("address.suggest", ({ query }) => {
    if (query === "ab") console.log("suggest received");
    return [{ title: "Loopback suggestion", url: base + "/suggest" }];
  });
  bay.links.decide(({ url }) => {
    if (url !== base + "/route") return null;
    console.log("routed link");
    return { space: "Research" };
  });
  command("tools", async () => {
    check((await bay.settings.get()).label === "new", "Setting missing");
    check((await bay.tools.call("calculator", "sum", [2, 3, 4])) === 9, "Tool reply");
    await rejected(() => bay.tools.call("calculator", "unapproved", []));
  });
  command("page", async () => {
    const {
      window: { activeTabId: tabId },
    } = await snapshot();
    const { session } = await bay.page.control({ action: "attach", tabId });
    const call = (action, args = {}) => bay.page.control({ action, tabId, session, ...args });
    try {
      const page = await call("snapshot");
      check(page.title === "Loopback lab" && page.text.includes("Local sample"), "Wrong document");
      const shot = await call("screenshot");
      check(shot.mimeType === "image/jpeg" && shot.data.startsWith("/9j/"), "Missing JPEG");
      await rejected(() => call("click", { selector: "#disabled" }));
      await call("click", { selector: "#check" });
      check((await call("snapshot")).text.includes("Selected"), "Click did not reach document");
      await call("scroll", { deltaY: 450 });
    } finally {
      await call("detach");
    }
    await rejected(() => call("snapshot"));
  });
  command("tabs", async () => {
    const initial = await bay.events.since();
    check(initial.resync, "Missing initial resync");
    cursor = initial.cursor;
    const first = (await snapshot()).window.activeTabId;
    const tabId = await act("open", { url: base + "/second", background: true });
    await act("activate", { tabId });
    check((await snapshot()).window.activeTabId === tabId, "Activate tab");
    await act("navigate", { tabId, url: base + "/next" });
    await act("pin", { tabId, pinned: true });
    check((await snapshot()).tabs.find((t) => t.id === tabId).pinned, "Pin tab");
    await act("pin", { tabId, pinned: false });
    await act("move", { tabId, index: 0 });
    check((await snapshot()).tabs[0].id === tabId, "Move tab");
    const tabIds = [tabId, first];
    const groupId = await act("group", { tabIds, name: "Two pages" });
    check(
      (await snapshot()).groups.some((g) => g.id === groupId && g.name === "Two pages"),
      "Group missing",
    );
    await act("ungroup", { groupId });
    check(!(await snapshot()).groups.some((g) => g.id === groupId), "Group still present");
    await rejected(() => act("split", { tabIds: [first, first], orientation: "vertical" }));
    const splitId = await act("split", { tabIds, orientation: "vertical", sizes: [0.4, 0.6] });
    check(
      (await snapshot()).splits.some((s) => s.id === splitId && s.orientation === "vertical"),
      "Split missing",
    );
    await act("unsplit", { splitId });
    check(!(await snapshot()).splits.some((s) => s.id === splitId), "Split still present");
  });
  command("spaces", async () => {
    const changes = await bay.events.since(cursor);
    check(change && !changes.resync && changes.events.some((e) => e.cursor === change), "Missing change event");
    const initial = await snapshot();
    const tabId = initial.tabs.find((t) => t.url === base + "/next").id;
    const spaceId = await act("createSpace", { name: "Notes" });
    await act("renameSpace", { spaceId, name: "Research" });
    check(
      (await snapshot()).spaces.some((s) => s.id === spaceId && s.name === "Research"),
      "Rename space",
    );
    await act("moveToSpace", { tabId, spaceId });
    check((await snapshot()).tabs.find((t) => t.id === tabId).spaceId === spaceId, "Move to space");
    await act("switchSpace", { spaceId: initial.window.spaceId });
    check((await snapshot()).window.spaceId === initial.window.spaceId, "Switch space");
    await act("close", { tabId });
    const independent = await act("createProfile", { name: "Separate" });
    check(!(await snapshot()).spaces.some((s) => s.id === independent), "Exposed unrelated profile");
    await rejected(() => act("switchSpace", { spaceId: independent }));
  });
  command("route", async () => {
    const state = await snapshot();
    const research = state.spaces.find((s) => s.name === "Research");
    check(
      state.tabs.some((t) => t.spaceId === research.id && t.url === base + "/route"),
      "Link opened in wrong space",
    );
    check(!state.tabs.some((t) => t.url === base + "/next"), "Closed tab still present");
  });
}
let app;
let passed = false;
const ask = (body) => app.eval(JSON.stringify(body), { timeout: 7000 });
const plugins = (step = {}) => ask({ app: "plugins", ...step });
const entry = async (plugin = id) => (await plugins()).plugins.find((p) => p.id === plugin);
async function until(description, probe) {
  const end = Date.now() + 15000;
  do {
    if (await probe()) return;
    await sleep(90);
  } while (Date.now() < end);
  throw Error("Timed out waiting for " + description + " " + JSON.stringify(await entry()));
}
async function install(plugin, path) {
  await plugins({ do: "add", path });
  await until("consent", async () => (await ask({ app: "prompts" })).dialogs?.[0]?.title.includes("Add"));
  await ask({ app: "prompts", dev: { answer: "dialog", accept: true } });
  await until(plugin + " running", async () => (await entry(plugin))?.status === "running");
}
const logged = async (message) => (await entry()).diagnostics.some((line) => line.includes(message));
async function run(command) {
  await plugins({ do: "command", id, command });
  await until(command, async () => {
    const info = await entry();
    const error = info.diagnostics.find((line) => line.includes("failed " + command));
    assert(!error && info.status !== "failed", JSON.stringify(info));
    return info.diagnostics.some((line) => line.includes("passed " + command));
  });
  console.log("Passed", command);
}
try {
  const calculator = prepare(
    "calculator",
    { capabilities: [named("tools.register", "sum")] },
    'bay.tools.register("sum", values=>values.reduce((a,b)=>a+b,0));',
  );
  const path = prepare(
    id,
    {
      settings: [{ key: "label", type: "text", title: "Label", default: "old" }],
      capabilities: [
        browser("browser.read"),
        browser("browser.mutate"),
        browser("page.control"),
        named("hooks.register", "address.suggest"),
        named("hooks.register", "links.decide"),
        named("tools.call", "calculator.sum"),
      ],
      contributes: { commands: ["page", "tools", "tabs", "spaces", "route"].map((id) => ({ id, title: id })) },
    },
    "(" + lab.toString() + ")(" + JSON.stringify(origin) + ");",
  );
  app = await launch(bundle, { data, js: "none", ready: false, onboarded: true, env: { BAY_DEV_RENDER_HIDDEN: "1" }, startTimeout: 65000 });
  await until("browser", async () => (await plugins()).loaded);
  const [win] = await ask({ get: "windows" });
  await ask({ run: "newTab", args: { window: win.id, url: origin + "/first" } });
  await until("first paint", () => seen.has("/ready"));
  await install("calculator", calculator);
  await install(id, path);
  await plugins({ do: "setting", id, key: "label", value: "new" });
  await until("setting update", () => logged("setting changed"));
  await run("tools");
  await run("page");
  assert((await entry()).diagnostics.includes("0 page attachments"));
  await until("page effects", () => seen.has("/clicked") && seen.has("/scrolled"));
  await run("tabs");
  await until("navigation", () => seen.has("/next"));
  await until("journal update", () => logged("change received"));
  await run("spaces");
  await ask({ app: "openUrls", urls: [origin + "/route"], sourceApp: "org.example.lab" });
  await until("routed link", async () => seen.has("/route") && (await logged("routed link")));
  await run("route");
  // The test search engine has no remote suggestion service. Even if the
  // provider fails, every navigation remains inside the loopback fixture.
  await ask({ run: "updateSettings", args: { searchEngine: "custom", customSearchUrl: origin + "/search?q=%s", searchSuggestions: true } });
  await ask({ app: "a11y", enabled: true });
  await ask({ run: "openPanel", args: { window: win.id, text: "!" + id + " a" } });
  await until("command bar focus", async () =>
    (await ask({ app: "a11y" })).windows.some(({ tree }) => tree?.nodes?.[tree.gpui_focus]?.aria?.role === "TextInput"),
  );
  await ask({ app: "keys", keys: ["right", "b"] });
  await until("provider query", () => logged("suggest received"));
  await until("visible suggestion", async () =>
    (await ask({ app: "a11y" })).windows.some(({ tree }) => Object.values(tree?.nodes ?? {}).some((n) => n.aria?.label === "Loopback suggestion")),
  );
  await ask({ app: "keys", keys: ["enter"] });
  await until("suggestion navigation", () => seen.has("/suggest"));
  console.log("Passed suggestions");
  passed = true;
} finally {
  server.close();
  await app?.quit();
  if (passed) rmSync(scratch, { recursive: true, force: true });
  else console.error("Retained scratch profile", scratch);
}
