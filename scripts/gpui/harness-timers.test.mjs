import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { test } from "node:test";
import { devtools } from "../lib/instance.mjs";
import { stopScratchChild } from "./scratch.mjs";

function childProcess() {
  const child = new EventEmitter();
  child.signalCode = child.exitCode = null;
  child.signals = [];
  child.kill = (signal = "SIGTERM") => child.signals.push(signal);

  return child;
}

test("cleanup after a signal does not wait for another exit", async () => {
  const child = childProcess();
  child.signalCode = "SIGABRT";
  await stopScratchChild(child);
  assert.deepEqual(child.signals, []);
});

test("normal exit cancels the forced kill", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const child = childProcess();
  const stopped = stopScratchChild(child);
  child.emit("exit");
  await stopped;
  t.mock.timers.tick(8000);
  assert.deepEqual(child.signals, ["SIGTERM"]);
});

test("a hung child gets the full grace period, then SIGKILL", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const child = childProcess();
  const stopped = stopScratchChild(child);
  t.mock.timers.tick(7999);
  assert.deepEqual(child.signals, ["SIGTERM"]);
  t.mock.timers.tick(1);
  assert.deepEqual(child.signals, ["SIGTERM", "SIGKILL"]);
  child.emit("exit");
  await stopped;
});

test("DevTools cancels a successful request's timer and still times out a missing reply", async (t) => {
  const original = globalThis.WebSocket;
  t.after(() => {
    globalThis.WebSocket = original;
  });
  globalThis.WebSocket = class {
    constructor() {
      queueMicrotask(() => this.onopen());
    }
    send(text) {
      const { id, method } = JSON.parse(text);
      if (method === "Page.enable") this.onmessage({ data: JSON.stringify({ id, result: "ok" }) });
    }
  };

  const clear = t.mock.method(globalThis, "clearTimeout");
  const page = await devtools({ url: "fixture" });
  assert.equal(await page.send("Page.enable"), "ok");
  assert.equal(clear.mock.callCount(), 1);
  await assert.rejects(page.send("Page.reload", {}, { timeout: 10 }), /cdp timeout/);
});
