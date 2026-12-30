// After scripts/gpui/build-app.sh. Exercise the actual virtual list and its Restore buttons.
import assert from "node:assert/strict";
import { screen } from "./desktop-platform.mjs";
import { withScratchApp } from "./scratch.mjs";

const count = 3000;
const now = Date.now();
const cleanedTabs = Array.from({ length: count }, (_, i) => ({
  kind: "tab",
  id: `ct-${i}`,
  tabId: `old-${i}`,
  windowId: "w1",
  index: 0,
  closedAt: now - (count - i) * 1_800_000,
  batch: { version: 1, id: `batch-${i}`, source: "automatic" },
  tab: { spaceId: "default", url: `http://pages.example/article-${i}`, title: `Article ${i}` },
}));
await withScratchApp({ build: process.argv[2], cleanedTabs }, async ({ ask, run }) => {
  const { until, point } = screen(ask);
  await run("newTab", { url: "bay://library?q=archive" });
  await ask({ app: "a11y", enabled: true });
  const rows = async () => {
    const tree = (await ask({ app: "a11y" })).windows[0]?.tree;
    return Object.values(tree?.nodes ?? {}).flatMap((node) => {
      const id = /^Name\("(restore-cleaned:ct-\d+)"\)$/.exec(node.element_id)?.[1];
      return id && node.bounds.width > 0 ? [id] : [];
    });
  };
  const newest = `restore-cleaned:ct-${count - 1}`;
  const start = await until("first archive row", () => point(newest));
  const before = await rows();
  assert.ok(before.length > 0 && before.length < count, "expected only the visible archive rows");
  const scroll = async (dy) => {
    for (const phase of ["began", "ended"]) {
      await ask({ app: "windowParity", do: "targetPointer", event: "wheel", ...start, phase, dx: 0, dy: phase === "began" ? dy : 0 });
    }
  };
  await scroll(-1350);
  await until("different rows after scrolling", async () => (await rows()).some((id) => !before.includes(id)));
  await scroll(1350);
  const at = await until("newest row after scrolling back", () => point(newest));
  await ask({ app: "mouse", steps: ["move", "down", "up"].map((type) => ({ type, ...at })) });
  const restored = await until("restored tab", async () => {
    const state = await ask({ get: "session" });
    return state.tabs.some((tab) => tab.url === cleanedTabs.at(-1).tab.url) && state;
  });
  assert.equal(restored.cleanedTabs.length, count - 1);
  assert.ok(!restored.cleanedTabs.some((tab) => tab.id === cleanedTabs.at(-1).id));
  console.log(`Rendered ${before.length} of ${count} archive rows, scrolled in both directions and restored the newest tab`);
});
