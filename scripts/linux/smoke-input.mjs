// Exercise the real X11 -> Aura input path. The scratch harness only inspects GPUI and sets up the test page.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { setTimeout as delay } from "node:timers/promises";
import { harness, waitFor, xdotool } from "./smoke-harness.mjs";

const [, , data, window] = process.argv;
const { ask, accessibilityTree, button, centre } = harness(data);

const windows = await ask({ get: "windows" });
assert.equal(windows.length, 1, "Expected one Bay window in the fresh session");
const panelOpen = async () => (await ask({ get: "ui" }))[windows[0].id].panel.open;
assert.equal(await panelOpen(), false, "Search should start closed");
await ask({ app: "a11y", enabled: true });
const isTextField = (node) => node.aria.role === "TextInput";
const textField = async () => Object.values((await accessibilityTree())?.nodes ?? {}).find(isTextField);

// A prior mouse press would focus InputView and mask a broken keyboard-only launch.
xdotool("windowfocus", window);
xdotool("key", "ctrl+l");
await waitFor("the search field after Ctrl+L", textField);
xdotool("type", "--delay", "80", "xqz");
await waitFor("typing into search before the first click", async () => (await textField())?.aria.value === "xqz");
xdotool("key", "ctrl+a", "ctrl+c", "End");
await delay(300);
xdotool("key", "ctrl+v");
await waitFor("copying and pasting in search", async () => (await textField())?.aria.value === "xqzxqz");
xdotool("key", "Escape");
await waitFor("search to close", async () => !(await panelOpen()) && !(await textField()));

const [x, y] = await button("Open search", window);
const click = () => xdotool("mousemove", "--window", window, x, y, "click", "1");
click();
await waitFor("a native click to open search", panelOpen);
await ask({ run: "closePanel" });

// The same point is now inside a mounted Chromium page. Its click must reach the renderer.
const server = createServer((_, res) => {
  res.setHeader("Content-Type", "text/html");
  res.end(`<script>
    document.onclick = () => document.title = "Clicked";
    document.onmousedown = (event) => { if (event.button === 2) document.title = "Right-clicked"; };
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

  // Search covers that page, so a right click in it isn't the page's.
  xdotool("key", "ctrl+l");
  const [fieldX, fieldY] = await centre("the search field over a page", window, isTextField);
  xdotool("mousemove", "--window", window, fieldX, fieldY, "click", "3");
  await delay(500);
  assert.equal(await title(), "Clicked", "A right click in search reached the page under it");
  xdotool("key", "Escape");
} finally {
  server.close();
}
