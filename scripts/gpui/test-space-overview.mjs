// After scripts/gpui/build-app.sh. Accessibility inspection must still expose every tab.
import assert from "node:assert/strict";
import { screen } from "./desktop-platform.mjs";
import { withScratchApp } from "./scratch.mjs";

const tabs = Array.from({ length: 150 }, (_, index) => `Page ${index}`);
await withScratchApp({ build: process.argv[2], tabs }, async ({ ask }) => {
  const { until } = screen(ask);
  const [window] = Object.keys(await ask({ get: "ui" }));
  const cards = async () => (await ask({ app: "overlays", do: "snapshot", window })).snapshot?.window?.overviewRenderedCards;
  await ask({ app: "menu", id: "showSpaceOverview", window });
  const visible = await until("overview cards", cards);
  assert.ok(visible < tabs.length, "overview built every card before inspection");
  await ask({ app: "a11y", enabled: true });
  await until("all overview keyboard stops", async () => (await cards()) === tabs.length);
  await until("last tab in accessibility tree", async () => {
    const nodes = (await ask({ app: "a11y" })).windows[0]?.tree?.nodes;
    const labels = new Set(
      Object.values(nodes ?? {})
        .filter((node) => node.aria?.role === "Button")
        .map((node) => node.aria.label),
    );
    return tabs.every((title) => labels.has(title));
  });
  console.log(`Rendered ${visible} of ${tabs.length} cards on open and exposed all tabs to accessibility inspection`);
});
