// A hidden instance of a built app on made-up tabs, for the checks that walk through its screens.
import { spawn } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { session } from "../lib/instance.mjs";
import { checkedBuild, gpuiRequest, launchDesktop } from "./desktop-platform.mjs";

const root = resolve(import.meta.dirname, "../..");

/** The app `scripts/gpui/build-app.sh` makes, unless another build is named. */
export const defaultBuild = join(root, "target/gpui");

/** Where the made-up pages are, as the app sees it: a plain site, since Bay treats 127.0.0.1 as one being built. */
const SITE = "pages.example";

const PAGE = "<!doctype html><title>%</title><body style='font:16px sans-serif;@'><h1>%</h1><p>Made up for a check.</p>";

/** Serves a small page for every address, titled after its path. */
async function servePages(style) {
  const server = createServer((req, res) => {
    const title = decodeURIComponent(req.url.slice(1)).replace(/[^\w ,.]/g, "");
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" }).end(PAGE.replace("@", style).replaceAll("%", title));
  });

  await new Promise((done) => server.listen(0, "127.0.0.1", done));

  return server;
}

// Keep the escalation deadline only while the child is running. A pending
// timer would otherwise hold the Node process open after a clean exit.
export async function stopScratchChild(child, timeout = 8000) {
  if (child.exitCode !== null || child.signalCode !== null) return;

  const exited = new Promise((done) => child.once("exit", done));
  const timer = setTimeout(() => child.kill("SIGKILL"), timeout);

  try {
    child.kill();
    await exited;
  } finally {
    clearTimeout(timer);
  }
}

async function launchMac(build, data, fixture, switches, env) {
  writeFileSync(join(data, "session.json"), JSON.stringify(fixture));
  writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  writeFileSync(join(data, "perf-probe"), "");

  const child = spawn(join(resolve(build), "Bay GPUI.app/Contents/MacOS/bay"), ["--disable-features=MacWebContentsOcclusion", ...switches], {
    env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1", ...env },
    stdio: "ignore",
  });

  const alive = () => child.exitCode === null && child.signalCode === null;
  const ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive });
  const quit = () => stopScratchChild(child);

  for (const end = Date.now() + 30000; ;) {
    try {
      await ask({ get: "windows" }, 1500);

      return { ask, quit, pid: child.pid };
    } catch (error) {
      if (error.message !== "GPUI harness timed out" || Date.now() >= end) {
        await quit();
        throw error;
      }
    }
  }
}

/**
 * Starts the app with one tab for each of `tabs` (their titles), and hands `work` a way to ask it things. Its data is
 * deleted afterwards. `env` adds to the app's environment on macOS, and `pageStyle` to the CSS of every page.
 */
export async function withScratchApp({ build = defaultBuild, tabs = ["Start"], cleanedTabs = [], env = {}, pageStyle = "" }, work) {
  // Not in the checkout: macOS asks before an app may read the Desktop folder.
  const data = realpathSync(mkdtempSync(join(tmpdir(), "bay-gpui-scratch-")));
  const server = await servePages(pageStyle);
  const switches = [`--host-resolver-rules=MAP ${SITE} 127.0.0.1:${server.address().port}`];

  const fixture = session({
    cleanedTabs,
    tabs: tabs.map((title, at) => ({ id: `tab-${at}`, title, url: `http://${SITE}/${encodeURIComponent(title)}` })),
    settings: { restoreSession: true, launchTab: "lastTab", searchSuggestions: false },
  });

  let app;

  try {
    app =
      process.platform === "darwin"
        ? await launchMac(build, data, fixture, switches, env)
        : await launchDesktop(checkedBuild(build, root), { data, background: true, fixture, env: { BAY_CHROMIUM_SWITCHES: switches.join(" ") } });

    return await work({
      ask: app.ask,
      pid: app.pid,
      run: (command, args = {}) => app.ask({ run: command, args }),
      menu: (id) => app.ask({ app: "menu", id }),
      keys: (...keys) => app.ask({ app: "keys", keys }),
    });
  } finally {
    await app?.quit({ graceful: false });
    server.close();
    server.closeAllConnections();
    rmSync(data, { recursive: true, force: true });
  }
}
