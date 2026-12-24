// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-easel-drop.mjs [gpui] [left|right]
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { gpuiRequest } from "./desktop-platform.mjs";
import { session, sleep } from "../lib/instance.mjs";

const root = resolve(import.meta.dirname, "../..");
const binary = join(root, "target", process.argv[2] ?? "gpui", "Bay GPUI.app/Contents/MacOS/bay");
assert.ok(existsSync(binary), "Build the development app first");
const data = mkdtempSync(join(root, "target/easel-drop-"));
const server = createServer((_req, res) => {
  res.setHeader("Content-Type", "text/html");
  if (_req.url === "/research") return res.end("<title>Research</title>");
  res.end(`<!doctype html><title>Loading</title><body style="height:4000px">Notes<script>
    addEventListener("scroll", () => document.title = "Reading at " + scrollY);
    onload = () => setTimeout(() => { scrollTo(0, 500); document.title = "Reading at " + scrollY; }, 150);
  </script></body>`);
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const page = `http://127.0.0.1:${server.address().port}/`;
const tabs = [
  { id: "page", url: page },
  { id: "source", title: "Research", url: page + "research" },
  { id: "library", url: "bay://library?q=media" },
];
const sidebarPosition = process.argv[3] ?? "left";
assert.ok(["left", "right"].includes(sidebarPosition));
const settings = { restoreSession: true, launchTab: "lastTab", sidebarPosition };
const note = { id: "note", kind: "text", text: "Keep me", x: 0, y: 0, width: 100, height: 40 };
const board = { id: "ideas", title: "Ideas", background: "#FFFFFF", items: [note], createdAt: 1, updatedAt: 1, spaceId: "default" };
const other = { ...board, id: "other", title: "Other", items: [], updatedAt: 2 };
const file = join(data, "library.json");
const library = () => JSON.parse(readFileSync(file, "utf8"));
writeFileSync(file, JSON.stringify({ version: 1, easels: { ideas: board, other }, media: {} }));
writeFileSync(join(data, "session.json"), JSON.stringify(session({ tabs, settings })));
writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));

const child = spawn(binary, ["--disable-features=MacWebContentsOcclusion"], {
  env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1" },
  stdio: "ignore",
});
const alive = () => child.exitCode === null && child.signalCode === null;
const ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive });
const current = async () => (await ask({ get: "windows" }))[0];
const mouse = (...steps) => ask({ app: "mouse", steps });
async function until(label, check) {
  for (const end = Date.now() + 10000; Date.now() < end; await sleep(40)) {
    const found = await check();
    if (found) return found;
  }
  throw new Error("Timed out waiting for " + label);
}
async function point(id) {
  const tree = (await ask({ app: "a11y" })).windows[0]?.tree;
  const node = Object.values(tree?.nodes ?? {}).find((n) => n.element_id === `Name("${id}")` && n.bounds?.width > 0);
  if (!node) return;
  const { x, y, width, height } = node.bounds;
  return { x: (x + width / 2) / tree.frame.scale_factor, y: (y + height / 2) / tree.frame.scale_factor };
}

async function drag(id, outcome = "save") {
  const before = await current();
  const previous = library();
  const from = await until(id, () => point(id));
  await mouse({ type: "move", ...from }, { type: "down", ...from }, { type: "drag", ...from, x: from.x + 12 });
  const to = await until("Easel destinations for " + id, () => point("easel-drop:ideas"));
  assert.ok(await point("easel-drop:other"));
  const sidebar = await point("sidebar");
  assert.ok(Math.abs(to.x - sidebar.x) < 10, "Destinations should appear in the sidebar");
  await mouse({ type: "drag", ...to });
  assert.deepEqual(library(), previous);
  if (outcome === "cancel") await ask({ app: "keys", keys: ["escape"] });
  if (outcome === "fail") {
    // A directory in the scratch document's place makes the atomic rename fail.
    renameSync(file, file + ".backup");
    mkdirSync(file);
  }
  await mouse({ type: "up", ...to });
  await until("destinations to close", async () => !(await point("easel-drop:ideas")));
  if (outcome === "fail") {
    await until("failure toast", async () => (await ask({ app: "capture" })).toasts.w1?.title === "Couldn’t save your Library");
    rmdirSync(file);
    renameSync(file + ".backup", file);
    assert.deepEqual(readdirSync(join(data, "Library Media")), []);
  }
  if (outcome !== "save") {
    assert.deepEqual(library(), previous);
    assert.ok(await point(id));
  } else {
    await until("save to Ideas", async () => (await ask({ app: "capture" })).toasts.w1?.title === "Added to Ideas");
    assert.equal(library().easels.ideas.items.length, previous.easels.ideas.items.length + 1);
    assert.deepEqual(library().easels.other, other);
  }
  const after = await current();
  assert.equal(after.shown, before.shown);
  assert.deepEqual(
    after.tabs.map((t) => t.id),
    before.tabs.map((t) => t.id),
  );
  if (before.shown === "page") assert.equal(after.tabs.find((t) => t.id === "page").title, "Reading at 500");
}

try {
  for (const end = Date.now() + 30000; ;) {
    try {
      await ask({ app: "a11y", enabled: true }, 1500);
      break;
    } catch (error) {
      if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
    }
  }
  await until("scrolled page", async () => (await current()).tabs.find((t) => t.id === "page").title === "Reading at 500");
  const tab = await until("source tab", () => point("t:source"));
  const pane = await until("page pane", () => point("pane:page"));
  assert.equal(tab.x < pane.x, sidebarPosition === "left");
  await drag("t:source", "cancel");
  await drag("t:source");
  const link = library().easels.ideas.items[1];
  assert.equal(link.kind, "link");
  assert.equal(link.text, "Research");
  assert.equal(link.url, tabs[1].url);
  // Seed the completed capture in the scratch profile. Chromium can suspend
  // pixel capture for a hidden window, but the preview and drop use the real UI.
  const path = join(data, "preview.png");
  copyFileSync(join(root, "packaging/macos/Assets.xcassets/AppIcon.appiconset/icon_128x128_1x.png"), path);
  await ask({ app: "capture", dev: { fixture: { tab: "page", image: { path, width: 128, height: 128 } } } });
  await drag("capture-picture", "cancel");
  await drag("capture-picture", "fail");
  assert.equal(Object.keys(library().media).length, 0);
  await drag("capture-picture");
  assert.equal((await ask({ app: "capture" })).sessions.page, undefined);
  const [media] = Object.values(library().media);
  assert.ok(existsSync(media.path));
  assert.equal(media.source.url, page);
  await ask({ run: "activate", args: { id: "library" } });
  await until("Library", async () => (await current()).shown === "library");
  await drag("media-" + media.id, "cancel");
  await drag("media-" + media.id);
  const saved = library();
  assert.equal(Object.keys(saved.media).length, 1);
  const items = saved.easels.ideas.items;
  assert.deepEqual(items[0], note);
  assert.deepEqual(
    items.slice(2).map((i) => [i.kind, i.path]),
    [
      ["image", media.path],
      ["image", media.path],
    ],
  );
  assert.equal(new Set(items.map((i) => i.id)).size, 4);
  await ask({ run: "newTab", args: { url: "bay://easel/ideas" } });
  await until("Easel to open", async () => (await current()).tabs.some((t) => t.url === "bay://easel/ideas"));
  assert.deepEqual((await ask({ app: "easel" })).items, items);
  console.log("Passed background tab, capture and Library drops, cancellation, failed save recovery, scroll retention and reopening");
} finally {
  if (alive()) {
    child.kill();
    await new Promise((resolve) => child.once("exit", resolve));
  }
  server.close();
  rmSync(data, { recursive: true, force: true });
}
