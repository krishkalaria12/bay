// Capture only the window of the scratch macOS app. No personal browser data.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { launch, session, sleep } from "../lib/instance.mjs";
const bundle = process.argv[2] ?? "target/gpui/Bay GPUI.app";
const out = resolve("target/plugin-gallery");
mkdirSync(out, { recursive: true });
const data = mkdtempSync(resolve("target/orbit-profile-"));
const html = readFileSync("scripts/gpui/fixtures/atlas.html");
const server = createServer((req, res) => {
  if (!/^\/[012]$/.test(req.url)) return res.writeHead(404).end();
  res.writeHead(200, { "Content-Type": "text/html; charset=UTF-8" }).end(html);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const tabs = ["Saturn", "Mars", "Neptune"].map((name, i) => ({
  id: "planet" + i,
  title: name + " · Atlas",
  url: "http://127.0.0.1:" + server.address().port + "/" + i,
}));
writeFileSync(join(data, "session.json"), JSON.stringify(session({ spaces: ["Observatory"], tabs })));
let app;
const ask = (body) => app.eval(JSON.stringify(body), { timeout: 7000 });
const plugins = (args = {}) => ask({ app: "plugins", ...args });
const keys = (...keys) => ask({ app: "keys", keys });
const current = async () => (await plugins()).nativeViews.find((v) => v.plugin === "orbit" && v.ownsWindow);
async function until(name, probe) {
  for (let end = Date.now() + 12000; Date.now() < end; await sleep(100)) if (await probe()) return;
  throw Error(name + " timed out: " + JSON.stringify((await plugins()).plugins));
}
async function shot(name) {
  await sleep(1250);
  const [win] = app.windows();
  if (!win) throw Error("No scratch window");
  execFileSync("screencapture", ["-x", "-o", "-l" + win, join(out, name + ".png")]);
  console.log(name);
}
async function press(label, input = []) {
  for (let i = 0; i < 32; i++) {
    const { windows } = await ask({ app: "a11y" });
    if (windows.some(({ tree }) => tree?.nodes?.[tree.gpui_focus]?.aria?.label === label)) {
      await keys(...input);
      await sleep(80);
      await keys("enter");
      return;
    }
    await keys("tab");
  }
  throw Error("Cannot focus " + label);
}
const run = (command) => plugins({ do: "command", id: "orbit", command });
try {
  app = await launch(bundle, { data, js: "none", ready: false, onboarded: true, env: { BAY_DEV_RENDER_HIDDEN: "1" } });
  await until("plugins", async () => (await plugins()).loaded);
  await ask({ run: "activate", args: { id: "planet0", window: "w1" } });
  await sleep(900);
  await keys("escape");
  await plugins({ do: "add", path: resolve("docs/plugins/orbit") });
  await until("review", async () => (await ask({ app: "prompts" })).dialogs?.[0]?.title.includes("Add"));
  await ask({ app: "prompts", dev: { answer: "dialog", accept: true } });
  await until("startup", async () => (await plugins()).plugins.some((p) => p.id === "orbit" && p.status === "running"));
  await ask({ app: "a11y", enabled: true });
  await keys("escape");
  await shot("bay");
  await keys("ctrl-alt-shift-o");
  await until("root", current);
  await shot("orbit");
  await press("Overview");
  await shot("overview");
  await press("Resume reading");
  await press("Start timer");
  await press("Compare");
  await until("comparison", async () =>
    (await ask({ app: "a11y" })).windows.some(({ tree }) => Object.values(tree?.nodes ?? {}).some((n) => n.aria?.label === "Unsplit")),
  );
  await shot("compare");
  await press("Stack");
  await shot("stack");
  await press("Columns");
  await press("Day");
  await shot("day");
  await press("Unsplit");
  await sleep(300);
  await press("Neptune · Atlas");
  await until("tab activation", async () => (await ask({ get: "windows" })).some((w) => w.shown === "planet2"));
  await ask({ app: "menuChoice", id: "2" });
  await press("Layout…");
  await until("quick pick", async () =>
    (await ask({ app: "a11y" })).windows.some(({ tree }) =>
      Object.values(tree?.nodes ?? {}).some((n) => n.aria?.label === "Sidebar" && n.aria.role === "Button"),
    ),
  );
  await shot("focus");
  await run("notes");
  await until("dock", async () => (await plugins()).nativeViews.some((v) => v.slot === "right"));

  for (const note of ["blue atmosphere", "ice giants", "compare orbits"]) {
    await press(
      "New note",
      [...note].map((c) => (c === " " ? "space" : c)),
    );
    await until("note saved", async () =>
      (await ask({ app: "a11y" })).windows.some(({ tree }) => Object.values(tree?.nodes ?? {}).some((n) => n.aria?.label === note)),
    );
  }
  await press("ice giants");
  await shot("notes");
  await press("Clear notebook");
  await until("clear prompt", async () => (await ask({ app: "prompts" })).dialogs?.[0]?.title.includes("Clear"));
  await ask({ app: "prompts", dev: { answer: "dialog", accept: false } });
  await run("restore");
  await until("restored", async () => !(await plugins()).nativeViews.length);
} finally {
  server.close();
  await app?.quit();
  rmSync(data, { recursive: true, force: true });
}
