import test from "node:test";
import assert from "node:assert/strict";
import { uxSeed, summarize, typeFirstKey } from "./ux.mjs";
import { goals, report } from "./ux-study.mjs";
test("two separate Spaces and a foreground destination at every scale", () => {
  for (const n of [10, 100, 500]) {
    const seed = uxSeed("http://127.0.0.1", n);
    assert.equal(seed.tabs.length, n);
    assert.equal(seed.windows[1].activeTabIds.work, "t" + (n - 1));
    assert.equal(seed.windows[0].activeTabIds.default, "t0");
    assert.equal(new Set(seed.tabs.map((t) => t.url)).size, n);
    assert.equal(seed.settings.searchSuggestions, false);
  }
});
test("nearest-rank p95 and inclusive stall threshold", () => {
  assert.deepEqual(summarize([250, 1, 3, 4, 2]), { n: 5, medianMs: 3, p95Ms: 250, stalls250ms: 1 });
  assert.throws(() => summarize([NaN]));
});
const row = {
  variant: "candidate",
  cohort: "keyboard",
  setup: "skip",
  sharing: false,
  returned: true,
  tasks: Object.fromEntries(
    Object.keys(goals).map((goal) => [goal, { complete: true, help: goal === "recover", seconds: 12, wrong: 0, lost: goal === "compare" }]),
  ),
};
test("missing follow-up stays unknown and assisted tasks are separated", () => {
  const [before, after] = report([row, { ...row, returned: null }, { ...row, returned: false }]);
  assert.equal(before.returned, null);
  assert.equal(after.eligible, 3);
  assert.equal(after.missing, 1);
  assert.equal(after.returned.proportion, 0.5);
  assert(after.returned.lower95 < 0.1 && after.returned.upper95 > 0.9);
  assert.deepEqual(after.returnBounds, [1 / 3, 2 / 3]);
  assert.equal(after.tasks.recover.independent.yes, 0);
  assert.equal(after.tasks.compare.lost, 3);
  assert.equal(after.tasks.import.independent.yes, 3);
});
test("reject extra fields and unbounded text", () => {
  assert.throws(() => report([{ ...row, id: 1 }]));
  assert.throws(() => report([{ ...row, cohort: "free text" }]));
  assert.throws(() => report([{ ...row, tasks: { ...row.tasks, compare: { ...row.tasks.compare, url: "" } } }]));
});

test("the first key follows the queued menu action in the measured window", async () => {
  const sent = [];
  let reads = 0;
  await typeFirstKey(async (command) => {
    if (command.get === "ui") {
      const panel = { open: true, mode: "newTab" };
      return { w2: { panel }, w1: { panel: ++reads === 1 ? { open: false } : panel } };
    }
    sent.push([reads, command]);
  });
  assert.deepEqual(sent, [
    [0, { app: "menu", id: "newTab", window: "w1" }],
    [2, { app: "keys", keys: ["h"] }],
  ]);
});
