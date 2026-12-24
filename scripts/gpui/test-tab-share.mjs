// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-tab-share.mjs [build folder]
// Share… in a tab's menu: a test instance logs what the system's Share menu would get, and never opens it.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { session, sleep } from "../lib/instance.mjs";
import { gpuiRequest } from "./desktop-platform.mjs";
import { defaultBuild } from "./scratch.mjs";

const binary = join(resolve(process.argv[2] ?? defaultBuild), "Bay GPUI.app/Contents/MacOS/bay");
const data = realpathSync(mkdtempSync(join(tmpdir(), "bay-tab-share-")));
const server = createServer((req, res) => res.setHeader("Content-Type", "text/html").end(`<title>${req.url.slice(1, 8)}</title>`));
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const site = `http://127.0.0.1:${server.address().port}/`;
const tabs = [
  { id: "reading", title: "Reading", url: site + "reading" },
  { id: "asleep", title: "Asleep", customTitle: "My name", url: site + "asleep?id=7&utm_source=news" },
  { id: "own", title: "Library", url: "bay://library" },
];
const settings = { restoreSession: true, launchTab: "lastTab" };
writeFileSync(join(data, "session.json"), JSON.stringify(session({ tabs, settings })));
writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));

let log = "";
const child = spawn(binary, ["--disable-features=MacWebContentsOcclusion"], {
  env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1" },
  stdio: ["ignore", "ignore", "pipe"],
});
child.stderr.on("data", (chunk) => (log += chunk));
const alive = () => child.exitCode === null && child.signalCode === null;
const ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive });
const shares = () => log.split("\n").filter((line) => line.includes("test instance: would share"));
const menus = () =>
  log
    .split("\n")
    .filter((line) => line.startsWith("bay-dev menu: "))
    .map((line) => JSON.parse(line.slice("bay-dev menu: ".length)));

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

/** Right-clicks the tab and answers its menu with `choice` (null cancels), giving back the menu. */
async function choose(tab, choice) {
  const before = menus().length;
  await ask({ app: "menuChoice", id: choice });
  const at = await until(tab, () => point("t:" + tab));
  await ask({
    app: "mouse",
    steps: [
      { type: "move", ...at },
      { type: "rightDown", ...at },
      { type: "rightUp", ...at },
    ],
  });
  await until("the menu of " + tab, () => menus().length > before);
  await sleep(300);
  return menus().at(-1);
}

const state = async () => {
  const [w] = await ask({ get: "windows" });
  return { shown: w.shown, tabs: w.tabs.map((t) => [t.id, t.url]) };
};

try {
  for (const end = Date.now() + 30000; ;) {
    try {
      await ask({ app: "a11y", enabled: true }, 1500);
      break;
    } catch (error) {
      if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
    }
  }
  await until("the first tab", async () => (await state()).shown === "reading");
  const before = await state();

  const menu = await choose("asleep", null);
  assert.equal(menu.find((i) => i.id === "share")?.title, "Share…");
  assert.equal(shares().length, 0, "Cancelling shares nothing");
  assert.deepEqual(await state(), before);

  await choose("asleep", "share");
  await until("the share", () => shares().length === 1);
  assert.ok(shares()[0].endsWith(`share My name (${site}asleep?id=7)`), shares()[0]);
  assert.deepEqual(await state(), before, "The tab being read stays the one shown");

  const own = await choose("own", "share");
  assert.equal(own.find((i) => i.id === "share").enabled, false, "Bay's own pages have no link to share");
  assert.equal(shares().length, 1);
  console.log("Passed a background tab's share, cancelling and Bay's own pages");
} finally {
  if (alive()) {
    const exited = new Promise((done) => child.once("exit", done));
    child.kill();
    await Promise.race([exited, sleep(8000).then(() => child.kill("SIGKILL"))]);
    await exited;
  }
  // A helper that outlives the app holds the log open, which would keep this running.
  child.stderr.destroy();
  server.close();
  server.closeAllConnections();
  rmSync(data, { recursive: true, force: true });
}
