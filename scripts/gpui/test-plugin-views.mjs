// Run from the repository root with a freshly built GPUI app. All grants and
// session data are specific to a temporary profile. No user plugins are read.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { launch, sleep } from "../lib/instance.mjs";

const bundle = process.argv[2] ?? "target/gpui/Bay GPUI.app";
const cli = process.argv[3] ?? "target/debug/bay";
const data = mkdtempSync(resolve("target/plugin-window-"));
const save = (file, value) => writeFileSync(join(data, file), JSON.stringify(value));
const observations = [];
const server = createServer((req, res) => {
  if (req.url.startsWith("/observed/")) {
    observations.push(req.url);
    res.writeHead(204).end();
    return;
  }
  res.writeHead(200, { "Content-Type": "text/html", "Cache-Control": "no-store" });
  res.end(`<h1>Test</h1><script>
    const el = document.querySelector("h1");
    const timer = setInterval(() => {
      if (!el.className || getComputedStyle(el).textDecorationLine !== "underline") return;
      clearInterval(timer);
      fetch("/observed/" + el.className);
    }, 100);
    setTimeout(() => {
      clearInterval(timer);
      if (location.pathname === "/after-disable") fetch("/observed/disabled/" + (el.className || "clear"));
    }, 2000);
  </script>`);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = "http://127.0.0.1:" + server.address().port;
const examples = ["dashboard", "tiling", "page-integration"];
const canonical = (value) => {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && typeof value === "object")
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map((key) => [key, canonical(value[key])]),
    );
  return value;
};

function prepare() {
  const ids = ["one", "two"];
  save("session.json", {
    version: 2,
    spaces: { default: { id: "default", name: "Personal", color: "plum", icon: null, createdAt: 0 } },
    spaceOrder: ["default"],
    windowOrder: ["w1"],
    focusedWindowId: "w1",
    windows: [
      {
        id: "w1",
        incognito: false,
        sidebarOpen: true,
        frame: [80, 80, 1280, 800],
        createdAt: 1,
        spaceId: "default",
        tabIds: ids,
        activeTabIds: { default: "one" },
      },
    ],
    tabs: ids.map((id) => ({
      id,
      windowId: "w1",
      spaceId: "default",
      url: origin,
      title: id,
      favicon: null,
      pinned: false,
      muted: false,
      zoom: 1,
      customTitle: null,
      customIcon: null,
      pinnedUrl: null,
      openerId: null,
      createdAt: 1,
      lastActiveAt: 1,
    })),
    groups: [],
    splits: [],
    closedTabs: [],
    closedWindows: [],
    closedGroups: [],
    cleanedTabs: [],
  });
  mkdirSync(join(data, "PluginApprovals"));
  for (const id of examples) cpSync(join("docs/plugins", id), join(data, "Plugins", id), { recursive: true });
  for (const file of ["main.js", "manifest.json", "extension/manifest.json"]) {
    const path = join(data, "Plugins/page-integration", file);
    writeFileSync(path, readFileSync(path, "utf8").replaceAll("https://example.com", file.startsWith("extension/") ? "http://127.0.0.1" : origin));
  }
  const fixture = "Plugins/alternate";
  mkdirSync(join(data, fixture));
  save(fixture + "/manifest.json", {
    id: "alternate",
    name: "Recovery test",
    version: "1.0",
    manifestVersion: 2,
    apiVersion: 1,
    capabilities: [
      { kind: "ui.replace", scope: { type: "named", name: "root" } },
      { kind: "shortcuts", scope: { type: "named", name: "ctrl-alt-shift-j" } },
    ],
    contributes: {
      commands: [
        { id: "show", title: "Show" },
        { id: "fail", title: "Fail" },
      ],
    },
  });
  writeFileSync(
    join(data, fixture, "main.js"),
    `
    bay.commands.on("show",()=>bay.ui.mount({slot:"root",mode:"replace",view:{type:"text",text:"Ready"}}));
    bay.commands.on("fail",()=>{throw new Error("restore")});
    await bay.ui.shortcut({name:"ctrl-alt-shift-j",command:"show"});
  `,
  );
  const plugins = [...examples, "alternate"];
  save("plugins.json", { enabled: Object.fromEntries(plugins.map((id) => [id, true])) });
  for (const id of plugins) {
    const source = join(data, "Plugins", id);
    const { sha256 } = JSON.parse(execFileSync(cli, ["plugins", "check", source, "--json"]));
    const { capabilities } = JSON.parse(readFileSync(join(source, "manifest.json")));
    save("PluginApprovals/" + id + ".json", {
      format: 1,
      id,
      pending: null,
      active: {
        id,
        source,
        author: null,
        manifest_version: 2,
        api_version: 1,
        package_sha256: sha256,
        access: capabilities.map((c) => JSON.stringify(canonical(c))),
      },
    });
  }
}

let app;
const start = () => launch(bundle, { data, js: "none", ready: false, onboarded: true, env: { BAY_DEV_RENDER_HIDDEN: "1" }, startTimeout: 65000 });
const ask = (body) => app.eval(JSON.stringify(body), { timeout: 7000 });
const plugins = (step = {}) => ask({ app: "plugins", ...step });
const command = (id, command) => plugins({ do: "command", id, command });
const keys = (...keys) => ask({ app: "keys", keys });
async function until(description, test) {
  const end = Date.now() + 10000;
  do {
    if (await test()) return;
    await sleep(100);
  } while (Date.now() < end);
  throw new Error(description + " timed out in " + data + " " + JSON.stringify((await plugins()).plugins));
}
const owner = (id) => until("root " + id, async () => (await plugins()).nativeViews.some((v) => v.plugin === id && v.ownsWindow));
async function accessible(...names) {
  await ask({ app: "a11y", enabled: true });
  await until("accessible " + names, async () => {
    const { windows } = await ask({ app: "a11y" });
    const labels = windows.flatMap((w) => Object.values(w.tree?.nodes ?? {}).map((n) => n.aria?.label));
    return names.every((name) => labels.includes(name));
  });
}
let passed = false;
try {
  prepare();
  app = await start();
  await until("active extension", async () => (await plugins()).plugins.some((p) => p.diagnostics.some((line) => line.startsWith("Page integration active"))));
  await command("dashboard", "show");
  await accessible("New task", "Clear the inbox", "Clear completed");
  await plugins({ do: "mute", id: "dashboard", key: "right", on: true });
  assert((await plugins()).nativeViews.some((v) => v.slot === "right" && v.muted));
  await command("dashboard", "hide");
  await ask({ run: "activate", args: { id: "one", window: "w1" } });
  await until("isolated script and stylesheet", () => observations.includes("/observed/bay-example-highlight"));
  await command("tiling", "tile");
  await owner("tiling");
  await accessible("Side by side", "Stack", "Restore browser", "Restore Bay");
  const revision = (await plugins()).nativeViews.find((v) => v.plugin === "tiling").revision;
  await until("keyboard focus on Stack", async () => {
    await keys("tab");
    const { windows } = await ask({ app: "a11y" });
    return windows.some(({ tree }) => tree?.nodes?.[tree.gpui_focus]?.aria?.label === "Stack");
  });
  await keys("enter");
  await until("keyboard layout change", async () => (await plugins()).nativeViews.some((v) => v.plugin === "tiling" && v.revision > revision));
  await keys("ctrl-alt-shift-j");
  await owner("alternate");
  await plugins({ do: "mute", id: "alternate", key: "root", on: true });
  await owner("tiling");
  await plugins({ do: "mute", id: "alternate", key: "root", on: false });
  await owner("alternate");
  await command("alternate", "fail");
  await owner("tiling");
  assert((await plugins()).plugins.some((p) => p.id === "alternate" && p.status === "failed"));
  await plugins({ do: "enable", id: "tiling", on: false });
  await until("stock window", async () => !(await plugins()).nativeViews.length);
  await plugins({ do: "enable", id: "tiling", on: true });
  await until("restart", async () => (await plugins()).plugins.some((p) => p.id === "tiling" && p.status === "running"));
  await command("tiling", "tile");
  await owner("tiling");
  await plugins({ do: "enable", id: "page-integration", on: false });
  const second = await ask({ run: "createWindow", args: { url: origin + "/after-disable", space: "default" } });
  await ask({ run: "newTab", args: { window: second, url: origin + "/peer" } });
  await ask({ app: "menu", window: second, id: "focusSidebar" });
  await until("second window", async () => (await ask({ get: "windows" })).some((w) => w.focused && w.id === second));
  await command("tiling", "tile");
  await until("two live roots", async () => (await plugins()).nativeViews.filter((v) => v.plugin === "tiling" && v.ownsWindow).length === 2);
  await until("revoked page integration", () => observations.includes("/observed/disabled/clear"));
  await keys("ctrl-alt-shift-escape");
  await until("recovery", async () => (await plugins()).safeMode);
  assert.deepEqual((await plugins()).running, []);
  assert.deepEqual((await plugins()).nativeViews, []);
  await app.quit();
  app = await start();
  await until("session restored", async () => (await plugins()).loaded);
  const state = await plugins();
  assert(state.safeMode);
  assert.deepEqual(state.running, []);
  assert.deepEqual(state.nativeViews, []);
  // Simulate the on-disk state after an interrupted first root render.
  await app.quit();
  save("plugin-safe-mode.json", false);
  save("plugin-root-starting.json", true);
  app = await start();
  await until("startup guard", async () => (await plugins()).loaded);
  const recovered = await plugins();
  assert(recovered.safeMode);
  assert.deepEqual(recovered.running, []);
  assert.deepEqual(recovered.nativeViews, []);
  passed = true;
  console.log("Native plugin views, page integration and recovery passed");
} finally {
  server.close();
  await app?.quit();
  if (passed) rmSync(data, { recursive: true, force: true });
  else console.error("Scratch profile retained at", data);
}
