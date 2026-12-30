// After scripts/gpui/build-app.sh. The hidden window survives both panel sessions.
import assert from "node:assert/strict";
import { screen } from "./desktop-platform.mjs";
import { withScratchApp } from "./scratch.mjs";

await withScratchApp({ build: process.argv[2] }, async ({ ask, run, keys }) => {
  const { until } = screen(ask);
  const [window] = Object.keys(await ask({ get: "ui" }));
  const palette = () => until("window snapshot", async () => (await ask({ app: "overlays", do: "snapshot", window })).snapshot?.window?.palette);
  await ask({ app: "changes", do: "bookmarks", count: 2000 });
  for (let session = 0; session < 2; session++) {
    await run("openPanel", { window });
    await until("command bar is open", async () => (await palette()).open);
    await keys("b", "o");
    const rows = await until("large suggestion index", async () => {
      const state = await palette();
      return state.sourceRows >= 2000 && state.rows;
    });
    assert.ok(rows.length > 0);
    await run("closePanel", { window });
    await until("close animation", async () => {
      const state = await palette();
      return !state.open && !state.moving;
    });
    assert.equal((await palette()).sourceRows, null, "closed panel retained its search index");
  }
});
