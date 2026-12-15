// Live v1 compatibility check. Only the temporary profile and loopback site are used.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { launch, sleep } from "../lib/instance.mjs";
const bundle = process.argv[2] ?? "target/gpui/Bay GPUI.app";
const cli = process.argv[3] ?? "target/debug/bay";
const scratch = mkdtempSync(resolve("target/plugin-legacy-"));
const data = join(scratch, "profile");
const id = "legacy-lab";
const path = join(scratch, id);
mkdirSync(data);
mkdirSync(path);
const seen = new Set();
const server = createServer((req, res) => {
  seen.add(req.url);
  if (req.url === "/catalog") return res.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify({ title: "Local field notes" }));
  res.writeHead(200, { "Content-Type": "text/html" }).end("<title>Notes</title><h1>Local notes</h1>");
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = "http://127.0.0.1:" + server.address().port;
const colors = ["#172C36", "#267F75", "#F0A851"];
const manifest = {
  manifestVersion: 1,
  id,
  name: "Local notebook",
  version: "1.0.0",
  permissions: { hosts: [origin], tabs: true },
  settings: [{ key: "label", title: "Label", type: "text", default: "Default" }],
  contributes: {
    commands: [{ id: "remember", title: "Save note", needs: "page" }],
    toolbar: [
      { id: "notes", title: "Notebook", view: "notes" },
      { id: "save", title: "Save note", command: "remember" },
    ],
    tabMenu: [{ id: "save", title: "Save note", command: "remember" }],
    sidebarViews: [{ id: "notes", title: "Local notes" }],
    liveSources: [{ id: "recent", name: "Recent notes", kind: "documents", site: origin }],
    themes: [{ id: "estuary", name: "Estuary", colors }],
  },
};
function notebook(base) {
  bay.commands.on("remember", async ({ tab, source }) => {
    const active = await bay.tabs.active();
    await bay.storage.set(source, { url: tab.url, active: active.url, count: ((await bay.storage.get(source))?.count ?? 0) + 1 });
  });
  bay.views.onSelect("notes", async ({ item }) => {
    await bay.storage.set("selected", item);
    await bay.tabs.open(base + "/selected");
  });
  bay.liveSources.on("recent", async () => {
    await bay.storage.set("refreshed", true);
    return [{ id: "field", title: "Field book", url: base + "/field" }];
  });
  bay.settings.onChange(async ({ label }) => bay.toolbar.set("notes", { title: label, badge: "2" }));
  async function start() {
    const { label } = await bay.settings.get();
    const response = await bay.fetch(base + "/catalog");
    const { title } = await response.json();
    await bay.views.set("notes", [
      { id: "first", title },
      { id: "second", title: "Go to note", url: base + "/field" },
    ]);
    await bay.toolbar.set("notes", { title: label, badge: "1" });
    await bay.liveSources.refresh("recent");
    await bay.storage.set("visits", ((await bay.storage.get("visits")) ?? 0) + 1);
  }
  start().catch((err) => bay.storage.set("failure", err.message));
}
let app,
  passed = false;
const ask = (body) => app.eval(JSON.stringify(body), { timeout: 7000 });
const plugins = (step = {}) => ask({ app: "plugins", id, ...step });
const panel = () => ask({ app: "spacePanel" });
async function until(description, check) {
  const end = Date.now() + 8000;
  do {
    const state = await plugins();
    const storage = state.storage[id] ?? {};
    assert(!storage.failure, storage.failure);
    if (await check(state, storage)) return state;
    await sleep(75);
  } while (Date.now() < end);
  throw Error(description + " " + JSON.stringify(await plugins()));
}
async function clickControl(window, name) {
  const [left, top, width, height] = (await panel()).controls[name];
  const x = left + width / 2,
    y = top + height / 2;
  await ask({ app: "mouse", window, steps: ["move", "down", "up"].map((type) => ({ type, x, y })) });
}
try {
  writeFileSync(join(path, "manifest.json"), JSON.stringify(manifest));
  writeFileSync(join(path, "main.js"), "(" + notebook.toString() + ")(" + JSON.stringify(origin) + ");");
  execFileSync(cli, ["plugins", "check", path]);
  app = await launch(bundle, { data, js: "none", ready: false, onboarded: true, env: { BAY_DEV_RENDER_HIDDEN: "1" }, startTimeout: 65000 });
  await until("startup", (s) => s.loaded);
  const [{ id: window }] = await ask({ get: "windows" });
  const tab = await ask({ run: "newTab", args: { window, url: origin + "/first" } });
  await until("initial page", () => seen.has("/first"));
  await plugins({ do: "add", path });
  await until("consent", async () => (await ask({ app: "prompts" })).dialogs?.[0]?.title.includes("Add"));
  await ask({ app: "prompts", dev: { answer: "dialog", accept: true } });
  const state = await until("load", (_, s) => s.visits === 1);
  assert(state.commands.some(([key]) => key === "plugin:" + id + ":remember"));
  assert(state.tabMenu >= 1);
  assert.equal(state.views[id + "/notes"][0].title, "Local field notes");
  assert.equal(state.toolbar[id + "/notes"].badge, "1");
  await plugins({ do: "setting", key: "label", value: "Changed" });
  await until("setting", (s) => s.toolbar[id + "/notes"]?.title === "Changed");
  await ask({ run: "updateSettings", args: { searchSuggestions: false } });
  await ask({ app: "a11y", enabled: true });
  const visible = async (title) =>
    (await ask({ app: "a11y" })).windows.some(({ tree }) => Object.values(tree?.nodes ?? {}).some((n) => n.aria?.label === "Local notebook · " + title));
  async function search(title) {
    await ask({ run: "openPanel", args: { window, text: title.slice(0, -1) } });
    await until("command bar focus", async () =>
      (await ask({ app: "a11y" })).windows.some(({ tree }) => tree?.nodes?.[tree.gpui_focus]?.aria?.role === "TextInput"),
    );
    await ask({ app: "keys", keys: ["right", title.slice(-1)] });
    await until("search result for " + title, () => visible(title));
  }
  await plugins({ do: "button", button: "save" });
  await until("toolbar command", (_, s) => s.toolbar?.active === origin + "/first" && s.toolbar.count === 1);
  await search("Save note");
  await ask({ app: "keys", keys: ["enter"] });
  await until("search uses the toolbar command", (_, s) => s.toolbar?.active === origin + "/first" && s.toolbar.count === 2);
  await search("Changed");
  await ask({ app: "keys", keys: ["enter"] });
  await until("sidebar panel", (s) => s.panels[window]?.[1] === "notes");
  await plugins({ do: "select", view: "notes", item: "first" });
  await until("selection", (_, s) => s.selected === "first" && seen.has("/selected"));
  await plugins({ do: "closePanel" });
  await until("dismiss", (s) => !s.panels[window]);
  await plugins({ do: "command", command: "remember", from: "tabMenu", tab });
  await until("tab command", (_, s) => s.tabMenu?.url === origin + "/first" && s.tabMenu.active === origin + "/selected");
  await plugins({ do: "source", key: "recent" });
  await until("live source", (_, s) => s.refreshed && app.output().includes("Field book"));
  console.log("Passed toolbar, tab menu, view selection, loopback fetch, settings and live folder refresh");
  await ask({ app: "spacePanel", open: "look" });
  await until("space editor", async () => (await panel())?.controls?.["swatch-next"]);
  for (let i = 0; i < 12 && !(await panel()).controls["swatch:Estuary"]; i++) {
    await clickControl(window, "swatch-next");
    await sleep(100);
  }
  await clickControl(window, "swatch:Estuary");
  await until("theme", async () => (await panel()).look.theme?.colors?.join() === colors.join());
  await ask({ app: "spacePanel", do: "close" });
  // Disabling while the panel is visible must clear its owner. A later
  // installation with the same ID must never inherit that open panel.
  await plugins({ do: "button", button: "notes" });
  await until("reopened panel", (s) => s.panels[window]?.[1] === "notes");
  await search("Save note");
  await plugins({ do: "enable", on: false });
  await until("disabled search result disappears", async () => !(await visible("Save note")));
  await ask({ app: "keys", keys: ["escape"] });
  await until("disabled", (s) => !s.running.includes(id) && !s.toolbar[id + "/notes"] && !s.views[id + "/notes"] && !s.tabMenu);
  assert.equal((await plugins()).panels[window], undefined, "Disabled plugin retained its sidebar panel");
  await plugins({ do: "enable", on: true });
  await until("re-enabled", (_, s) => s.visits === 2);
  assert.equal((await plugins()).panels[window], undefined, "Sidebar panel reopened unexpectedly");
  console.log("Passed theme selection, disable cleanup and storage persistence");
  passed = true;
} finally {
  server.close();
  await app?.quit();
  if (passed) rmSync(scratch, { recursive: true, force: true });
  else console.error("Retained scratch profile", scratch);
}
