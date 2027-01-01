// Exercise the packaged app on a dedicated Xvfb display. A release has no dev
// harness, and BAY_BACKGROUND would consume menu requests without showing them.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { searchFieldY, waitFor, waitForClipboard, windowSize, xdotool } from "./smoke-harness.mjs";

const [, , app, pictures] = process.argv;
const data = mkdtempSync(join(tmpdir(), "bay-menus-"));
mkdirSync(join(data, "BayDocuments"));
writeFileSync(join(data, "BayDocuments/onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
mkdirSync(pictures, { recursive: true });

// Chromium resolves every host to this fixture. An unfiltered control must
// reach us while the same script on a tracker host must never get this far.
const scripts = [];
let lastClick = "";
const server = createServer((req, res) => {
  res.setHeader("Cache-Control", "no-store");
  if (req.url === "/ads.js") {
    scripts.push(req.headers.host.split(":")[0]);
    res.setHeader("Content-Type", "application/javascript");
    res.end("");
    return;
  }
  if (req.url.startsWith("/button/")) lastClick = req.url;
  res.setHeader("Content-Type", "text/html");
  // Chromium drops clicks on a new site until its first frame is on screen, which the paint entry for the text reports.
  // Animation frames run before that.
  res.end(`<title>Menu test</title>
    <script src="http://control.test:${server.address().port}/ads.js"></script>
    <script src="http://doubleclick.net:${server.address().port}/ads.js"></script>
    <script>
    document.onmousedown = e => fetch("/button/" + e.button);
    new PerformanceObserver((_, observer) => {
      observer.disconnect();
      fetch("/button/ready");
    }).observe({ type: "paint", buffered: true });
  </script>
  <p>Menu test</p>`);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const url = `http://page.example:${server.address().port}/`;
const compositor = spawn("picom", ["--backend", "xrender", "--config", "/dev/null"], { stdio: "ignore" });
const env = { ...process.env, BAY_DATA_DIR: data };
delete env.BAY_BACKGROUND;
const bay = spawn(app, ["--user-data-dir=" + data, "--no-first-run", "--no-proxy-server", "--host-resolver-rules=MAP * 127.0.0.1"], {
  env,
  stdio: "inherit",
  detached: true,
});

// Xvfb has no window manager. A Views popup is a new child of the root
// window. Track its XID so a different window can't stand in for it.
function children() {
  return execFileSync("xwininfo", ["-root", "-children"], { encoding: "utf8" }).match(/^ +0x\w+/gm) ?? [];
}

try {
  const window = execFileSync("xdotool", ["search", "--sync", "--onlyvisible", "--class", "^Bay$"], { encoding: "utf8", timeout: 60000 }).trim();
  await waitFor("the blocker to start", () => existsSync(join(data, "Content Blocker/engine.dat")));
  // The blocker can finish before the app creates and saves the fresh session.
  await waitFor("the initial session", () => existsSync(join(data, "BayDocuments/session.json")));
  const { width, height } = windowSize(window);
  const click = (x, y, button) => xdotool("mousemove", "--window", window, String(Math.round(x)), String(Math.round(y)), "click", String(button));
  const key = (...keys) => xdotool("key", "--delay", "80", ...keys);

  // Only the copied URL can reach the local server after clearing the field.
  xdotool("windowfocus", "--sync", window);
  key("ctrl+l");
  await delay(500);
  xdotool("type", "--delay", "80", url);
  key("ctrl+a", "ctrl+c");
  await waitForClipboard(url);
  key("BackSpace");
  await delay(300);
  key("ctrl+v");
  await delay(500);
  key("Return");
  await waitFor("paste and navigation", () => lastClick === "/button/ready");
  assert.deepEqual(scripts, ["control.test"], "Expected only the control script to reach the server");

  async function menu(name, x, y, select) {
    const before = children();
    click(x, y, 3);
    const popup = await waitFor(name + " menu", () => children().find((id) => !before.includes(id)));
    key(select);
    await delay(500);
    execFileSync("import", ["-window", "root", join(pictures, name + "-menu.png")]);
    key("Escape");
    await waitFor(name + " menu to close on Escape", () => !children().includes(popup));
  }

  // The fresh profile has the default left sidebar.
  const x = width / 2;
  const y = searchFieldY(height);
  await menu("page", x, height * 0.5, "Down");
  await waitFor("the page to receive a right click", () => lastClick === "/button/2");
  await menu("sidebar", width / 9, height * 0.4, "End");
  click(x, y, 1);
  await waitFor("the page to receive a left click", () => lastClick === "/button/0");
  key("ctrl+l");
  await delay(600);
  click(x, y, 3);
  await delay(500);
  assert.equal(lastClick, "/button/0", "A right click in search reached the page underneath");
} catch (error) {
  execFileSync("import", ["-window", "root", join(pictures, "failure.png")]);
  throw error;
} finally {
  server.close();
  // The AppImage runtime and its browser share this private process group.
  if (bay.pid && bay.exitCode === null) process.kill(-bay.pid, "SIGTERM");
  compositor.kill();
}
