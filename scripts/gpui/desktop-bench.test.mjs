import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { createContext, runInContext } from "node:vm";
import { webuiBenchDriver } from "./desktop-bench.mjs";

test("native WebUI measurements use rendered window controls rather than the coordinator", async () => {
  let typed = "";
  const controls = new Map();
  const coordinatorControls = new Map();

  const state = {
    ui: { focusedWindowId: "w1" },
    tabs: { a: {}, b: {} },
    windows: { w1: { activeTabIds: { default: "a" } } },
    openPanel: (id) => controls.set(`${id}:palette`, { type: (text) => (typed = text), state: () => ({ typed }) }),
    closePanel: (id) => controls.delete(`${id}:palette`),
  };

  const context = (omnibox) =>
    createContext({
      nn: { store: { getState: () => state }, omnibox, webviews: new Map([["a", {}]]) },
      performance,
      requestAnimationFrame: (callback) => callback(),
      setTimeout,
    });

  const documents = { coordinator: context(coordinatorControls), w1: context(controls) };
  const visited = [];

  const app = {
    eval: (body, { window = "coordinator" } = {}) => {
      visited.push(window);

      return runInContext(`(async () => { ${body} })()`, documents[window]);
    },
  };

  const driver = webuiBenchDriver(app, readFileSync(new URL("./bench-rn.js", import.meta.url), "utf8"));
  await driver.install();
  await driver.call("open");
  assert.equal((await driver.call("type", "example")).typed, "example");
  assert.equal((await driver.call("status")).live, 1);
  await driver.close();
  assert.equal(controls.size, 0);
  assert.equal(coordinatorControls.size, 0);
  assert.ok(visited.every((name) => name === "w1"));
  assert.equal(await app.eval("return Object.keys(nn.store.getState().tabs).length;"), 2);
  assert.equal(visited.at(-1), "coordinator");
});
