// Exercise the real X11 -> Aura input path. The scratch harness only inspects GPUI and sets up the test page.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { setTimeout as delay } from "node:timers/promises";
import { gpuiRequest } from "../gpui/desktop-platform.mjs";

const [, , data, window] = process.argv;
const ask = (command) => gpuiRequest(data, command);
const xdotool = (...args) => execFileSync("xdotool", args, { encoding: "utf8" });

async function waitFor(name, check) {
  for (const end = Date.now() + 10000; Date.now() < end; await delay(100)) {
    const value = await check();
    if (value) return value;
  }
  throw new Error("Timed out waiting for " + name);
}

const windows = await ask({ get: "windows" });
assert.equal(windows.length, 1, "Expected one Bay window in the fresh session");
const panelOpen = async () => (await ask({ get: "ui" }))[windows[0].id].panel.open;
assert.equal(await panelOpen(), false, "Search should start closed");
await ask({ app: "a11y", enabled: true });
const accessibilityTree = async () => (await ask({ app: "a11y" })).windows[0].tree;
const textField = async () => Object.values((await accessibilityTree())?.nodes ?? {}).find((n) => n.aria.role === "TextInput");

// A prior mouse press would focus InputView and mask a broken keyboard-only launch.
xdotool("windowfocus", window);
xdotool("key", "ctrl+l");
await waitFor("the search field after Ctrl+L", textField);
xdotool("type", "--delay", "80", "xqz");
await waitFor("typing into search before the first click", async () => (await textField())?.aria.value === "xqz");
xdotool("key", "Escape");
await waitFor("search to close", async () => !(await panelOpen()) && !(await textField()));

const { frame, bounds } = await waitFor("Open search on New Tab", async () => {
  const tree = await accessibilityTree();
  const button = Object.values(tree?.nodes ?? {}).find((n) => n.aria.role === "Button" && n.aria.label === "Open search");
  if (button?.bounds) return { frame: tree.frame, bounds: button.bounds };
});

// AccessKit bounds are physical pixels relative to GPUI. Only the symmetric resize border
// should separate the GPUI viewport from the X window on the test display.
const geometry = Object.fromEntries(
  xdotool("getwindowgeometry", "--shell", window)
    .trim()
    .split("\n")
    .map((line) => line.split("=")),
);
const dx = geometry.WIDTH - frame.viewport_size.width * frame.scale_factor;
const dy = geometry.HEIGHT - frame.viewport_size.height * frame.scale_factor;
assert.ok(Math.abs(dx - dy) <= 2, `Unexpected top bar or frame insets (extra width ${dx}, height ${dy})`);
const x = String(Math.round(bounds.x + (bounds.width + dx) / 2));
const y = String(Math.round(bounds.y + (bounds.height + dy) / 2));
const click = () => xdotool("mousemove", "--window", window, x, y, "click", "1");
click();
await waitFor("a native click to open search", panelOpen);
await ask({ run: "closePanel" });

// The same point is now inside a mounted Chromium page. Its click must reach the renderer.
const server = createServer((_, res) => {
  res.setHeader("Content-Type", "text/html");
  res.end(`<script>
    document.onclick = () => document.title = "Clicked";
    requestAnimationFrame(() => requestAnimationFrame(() => document.title = "Ready"));
  </script>`);
});
try {
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const id = await ask({ run: "newTab", args: { url: `http://127.0.0.1:${server.address().port}/` } });
  const title = async () => (await ask({ get: "tab", id })).title;
  await waitFor("test page to paint", async () => (await title()) === "Ready");
  click();
  await waitFor("a native click to reach the page", async () => (await title()) === "Clicked");
} finally {
  server.close();
}
