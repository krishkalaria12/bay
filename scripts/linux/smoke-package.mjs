// A distribution has no dev harness. Use the packaged CLI on the scratch profile for setup and observation.
// All typing, paste, page clicks and the final window close go through X11.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { setTimeout as delay } from "node:timers/promises";
import { searchFieldY, waitFor, waitForClipboard, windowSize, xdotool } from "./smoke-harness.mjs";

const [, , data, step, window] = process.argv;
const call = (method, params = {}) =>
  JSON.parse(
    execFileSync(process.env.BAY_SMOKE_CLI, ["call", method, "--json", "--data-dir", data, "--params", JSON.stringify(params)], {
      encoding: "utf8",
      timeout: 5000,
    }),
  );
const windows = () => call("windows.list").windows;
const native = () => xdotool("search", "--onlyvisible", "--class", "^Bay$").trim().split("\n");
const click = (id, x, y, button) => xdotool("mousemove", "--window", id, String(Math.round(x)), String(Math.round(y)), "click", String(button));
if (step === "first") {
  console.log(windows()[0].id);
} else if (step === "input") {
  assert.equal(windows().length, 1);
  xdotool("windowfocus", window);
  xdotool("key", "ctrl+l");
  await delay(500);
  xdotool("type", "--delay", "80", "xqz");
  xdotool("key", "ctrl+a", "ctrl+c", "End");
  await waitForClipboard("xqz");
  xdotool("key", "ctrl+v");
  await delay(500);
  xdotool("key", "ctrl+a", "ctrl+c");
  await waitForClipboard("xqzxqz");
  xdotool("key", "Escape");
  await delay(500);
  let event = "";
  const server = createServer((req, res) => {
    if (req.url.startsWith("/event/")) event = req.url;
    res.setHeader("Content-Type", "text/html");
    res.end(`<script>document.onmousedown=e=>fetch("/event/"+e.button);
      requestAnimationFrame(()=>requestAnimationFrame(()=>fetch("/event/ready")))</script>`);
  });
  try {
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    call("tabs.open", { url: `http://127.0.0.1:${server.address().port}/` });
    await waitFor("a page to paint", () => event === "/event/ready");
    const { width, height } = windowSize(window);
    const x = width / 2;
    const y = searchFieldY(height);
    click(window, x, y, 1);
    await waitFor("the page to receive a click", () => event === "/event/0");
    xdotool("key", "ctrl+l");
    await delay(600);
    click(window, x, y, 3);
    await delay(500);
    assert.equal(event, "/event/0", "A right click in search reached the page underneath");
    xdotool("key", "Escape");
  } finally {
    server.close();
  }
} else if (step === "windows") {
  const opened = windows().map((w) => w.id);
  await delay(2000);
  assert.deepEqual(
    windows().map((w) => w.id),
    opened,
    "A page took its window with it",
  );
  const { id: tabId } = call("tabs.open", { url: "data:text/html,<title>Kept</title>" });
  await waitFor("a page to load", () => call("tabs.list").tabs.some((t) => t.id === tabId && t.title === "Kept"));
  const { id: windowId } = call("windows.create");
  await waitFor("a second window", () => native().length > opened.length);
  for (const id of opened) call("windows.close", { windowId: id });
  await waitFor("the other windows to close", () => native().length === 1);
  call("tabs.activate", { tabId, windowId });
  await delay(3000);
  const kept = windows();
  assert.equal(kept.length, 1);
  assert.equal(kept[0].id, windowId);
  assert.equal(kept[0].activeTabId, tabId);
  const [last] = native();
  // Xvfb's default rightmost caption button is Close (46 logical pixels wide).
  click(last, windowSize(last).width - 23, 18, 1);
  console.log(windowId);
} else throw new Error("Unknown test step");
