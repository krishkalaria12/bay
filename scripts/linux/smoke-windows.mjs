// Tabs that outlive their window, then the close button on the last one. Prints the id of the window it closes.
import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
import { harness, waitFor, xdotool } from "./smoke-harness.mjs";

const { ask, button } = harness(process.argv[2]);
const windows = () => ask({ get: "windows" });
const native = () => xdotool("search", "--onlyvisible", "--class", "^Bay$").trim().split("\n");

// The tab DevTools closed may have had a window of its own. Its missing page must not take the window with it.
const opened = await windows();
await delay(2000);
assert.deepEqual(
  (await windows()).map((w) => w.id),
  opened.map((w) => w.id),
  "A window went when a page in it was closed",
);

const tab = await ask({ run: "newTab", args: { url: "data:text/html,<title>Kept</title>" } });
await waitFor("a page to load", async () => (await ask({ get: "tab", id: tab })).title === "Kept");
const last = await ask({ run: "createWindow" });
await waitFor("a second window", async () => (await windows()).some((w) => w.id === last));
for (const { id } of await windows()) {
  if (id !== last) await ask({ run: "closeWindow", args: { id } });
}
await waitFor("the other windows to close", () => native().length === 1);

// Its page went with its window, so it loads again here.
await ask({ run: "activate", args: { id: tab, window: last } });
await delay(3000);
const [kept, ...others] = await windows();
assert.equal(others.length, 0, "Another window opened");
assert.equal(kept?.id, last, "The window went when it showed a closed window's tab");
assert.equal(kept.shown, tab, "The closed window's tab isn't shown");

await ask({ app: "a11y", enabled: true });
const [window] = native();
xdotool("mousemove", "--window", window, ...(await button("Close", window)), "click", "1");
console.log(last);
