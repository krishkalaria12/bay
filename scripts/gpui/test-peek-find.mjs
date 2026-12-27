// Run against a development bundle. Only the local fixture server sees these requests.
import assert from "node:assert/strict";
import { withScratchApp } from "./scratch.mjs";

await withScratchApp({ build: process.argv[2], tabs: ["Harbor Harbo"] }, async ({ ask, run, menu, keys }) => {
  async function until(description, ready) {
    let state;
    for (const deadline = Date.now() + 10000; Date.now() < deadline;) {
      [state] = Object.values(await ask({ get: "ui" }));
      if (await ready(state)) return state;
    }
    assert.fail(`${description} timed out: ${JSON.stringify(state)}`);
  }

  // The extra prefix matches every partial query. Only the complete word can
  // produce the expected counts, even when responses arrive between keys.
  await menu("findInPage");
  await until("parent field", (s) => s.find?.open);
  await keys(..."harbor");
  const parent = (await until("parent match", (s) => s.find?.query === "harbor" && s.find.count === 1 && s.find.active === 1)).find;
  await run("openPeek", { from: "tab-0", url: "http://pages.example/Harbor%20Harbor%20Harbo" });
  const [window] = Object.keys(await ask({ get: "ui" }));
  await until("settled preview", async (s) => {
    const { snapshot } = await ask({ app: "overlays", do: "snapshot", window });
    const card = snapshot?.peek?.[window];
    if (!card || card.tab !== s.shownPeek || card.moving || card.gone) return false;
    const tab = await ask({ get: "tab", id: card.tab });
    return tab.title === "Harbor Harbor Harbo";
  });
  await menu("findInPage");
  await until("preview field", (s) => s.peekFind?.open);
  await keys(..."harbor");
  const preview = await until("preview matches", (s) => s.peekFind?.query === "harbor" && s.peekFind.count === 2 && s.peekFind.active === 1);
  assert.deepEqual(preview.find, parent);
  await menu("findNext");
  const next = await until("next match", (s) => s.peekFind?.active === 2);
  assert.deepEqual(next.find, parent);
  await menu("findPrevious");
  await until("previous match", (s) => s.peekFind?.active === preview.peekFind.active);
  await keys("escape");
  const closed = await until("close preview Find", (s) => s.peekFind?.open === false);
  assert.equal(closed.shownPeek, preview.shownPeek);
  assert.deepEqual(closed.find, parent);
  await menu("closeTab");
  const back = await until("dismiss preview", (s) => !s.shownPeek);
  assert.deepEqual(back.find, parent);
  await keys("escape");
  await until("close restored parent Find", (s) => s.find?.open === false);
});
