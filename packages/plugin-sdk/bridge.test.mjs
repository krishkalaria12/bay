// Run the actual bootstrap in a fresh global, replacing only the parent pipe.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("../../crates/app/bay-script-engine/src/host.js", import.meta.url), "utf8");
const catalog = JSON.parse(readFileSync(new URL("./host-methods.json", import.meta.url), "utf8"));

function host(exchange) {
  const context = {};
  const dispatch = runInNewContext(source, context)(exchange, () => {});
  return {
    bay: context.bay,
    context,
    turn: (input) => dispatch(JSON.stringify(input)),
    emit: (name, data) => dispatch(JSON.stringify({ kind: "event", event: { name, data } })),
  };
}

test("the resource bridge forwards arguments to each advertised wire method", async () => {
  const { bay } = host((method, args) => JSON.stringify({ ok: { method, args: JSON.parse(args) } }));
  const groups = ["files", "clipboard", "secrets", "network", "process", "workers", "timers", "integrations"];
  const advertised = new Set(catalog.filter((entry) => entry.available && groups.includes(entry.method.split(".")[0])).map((entry) => entry.method));
  for (const group of groups) {
    assert.ok(Object.isFrozen(bay[group]));
    for (const verb of Object.keys(bay[group])) {
      if (verb === "on" || verb === "onPicked") continue;
      const method = `${group}.${verb}`;
      assert.ok(advertised.delete(method), method);
      const { args, method: received } = await bay[group][verb]({ value: 12 });
      assert.equal(args.value, 12);
      assert.equal(received, method);
    }
  }
  assert.equal(advertised.size, 0);
  assert.equal((await bay.storage.version()).method, "storage.version");
});

test("timer and folder events use separate listeners and need no browser subscription", async () => {
  const { bay, emit } = host(() => assert.fail("unexpected host request"));
  const calls = [];
  const off = bay.timers.on(({ name, id }) => calls.push([name, id]));
  bay.files.onPicked(({ name, granted }) => calls.push([name, granted]));
  await emit("timer", { name: "check", id: 3 });
  off();
  await emit("timer", { name: "check", id: 4 });
  await emit("files.picked", { name: "work", granted: false });
  assert.deepEqual(calls, [
    ["check", 3],
    ["work", false],
  ]);
});

test("denied requests reject with the broker's error", async () => {
  const { bay } = host(() => JSON.stringify({ error: "Permission denied" }));
  await assert.rejects(bay.secrets.get({ name: "example" }), /Permission denied/);
});

test("mounts retain only accepted actions for the resolved window and slot", async () => {
  let denied = false;
  const calls = [];
  const { bay, turn, emit } = host((method, input) => {
    const args = JSON.parse(input);
    calls.push({ method, ...args });
    return JSON.stringify(denied ? { error: "denied" } : { ok: { windowId: args.windowId ?? "a" } });
  });
  const received = [];
  const h = bay.ui.element;
  const view = h(
    bay.ui.Fragment,
    null,
    null,
    false,
    [h("text", { children: ["count ", 1] })],
    h("toggle", { label: "task", action: (value) => received.push(value) }),
  );
  const mount = async (windowId, slot = "right") => {
    await bay.ui.mount({ windowId, slot, mode: "append", view });
    const call = calls.at(-1);
    assert.equal(call.method, "ui.mount");
    assert.equal(call.version, 1);
    assert.deepEqual(call.view.children[0], { type: "text", text: "count 1" });
    return call.view.children[1].action;
  };
  const click = (id, windowId = "a", slot = "right", version = 1) => turn({ kind: "view", id, args: { windowId, slot, version, value: true } });
  const first = await mount();
  assert.equal(typeof first, "string");
  const other = await mount("b");
  const left = await mount("a", "left");
  await click(first, "b");
  await click(first, "a", "left");
  await click(first, "a", "right", 2);
  assert.deepEqual(received, []);
  denied = true;
  await assert.rejects(mount("a"), /denied/);
  await assert.rejects(bay.ui.unmount({ slot: "right" }), /denied/);
  await click(first);
  assert.deepEqual(received, [true]);
  denied = false;
  const next = await mount("a");
  await click(first);
  await click(next);
  await bay.ui.unmount({ slot: "right" });
  assert.equal(calls.at(-1).method, "ui.unmount");
  await click(next);
  await click(other, "b");
  const disposed = [];
  const off = bay.ui.onDisposed(({ windowId, slot }) => disposed.push([windowId, slot]));
  await emit("ui.disposed", { windowId: "b", slot: "right" });
  off();
  await emit("ui.disposed", { windowId: "b", slot: "left" });
  assert.deepEqual(disposed, [["b", "right"]]);
  await click(other, "b");
  await click(left, "a", "left");
  assert.deepEqual(received, [true, true, true, true]);
});

test("dialogs return IDs and deliver asynchronous results without a browser subscription", async () => {
  const requests = [];
  const { bay, emit } = host((method) => {
    requests.push(method);
    return JSON.stringify({ ok: requests.length });
  });
  const results = [];
  const unsubscribe = bay.ui.onResult(({ id, value }) => results.push([id, value]));
  const dialog = await bay.ui.dialog({ title: "Continue?", message: "Choose" });
  const pick = await bay.ui.quickPick({ title: "Select", items: ["Yes", "No"] });
  await bay.ui.notify({ message: "Ready" });
  await bay.ui.shortcut({ name: "ctrl-alt-shift-k", command: "show" });
  await emit("ui.result", { id: pick, value: "Yes" });
  unsubscribe();
  await emit("ui.result", { id: dialog, value: false });
  assert.deepEqual(results, [[2, "Yes"]]);
  assert.deepEqual(requests, ["ui.dialog", "ui.quickPick", "ui.notify", "ui.shortcut"]);
});

test("the bundled dashboard re-renders after submitting and completing a task", async () => {
  let mount;
  const { context, turn } = host((method, args) => {
    assert.equal(method, "ui.mount");
    mount = JSON.parse(args);
    return JSON.stringify({ ok: { windowId: "A" } });
  });
  runInNewContext(readFileSync(new URL("../../docs/plugins/dashboard/main.js", import.meta.url), "utf8"), context);
  await turn({ kind: "command", id: "show" });
  const submit = (id, value) => turn({ kind: "view", id, args: { windowId: "A", slot: "right", version: 1, value } });
  await submit(mount.view.children[2].action, "New task");
  const task = mount.view.children[3].children.at(-1);
  assert.equal(task.label, "New task");
  await submit(task.action, true);
  assert.equal(mount.view.children[1].text, "1 of 4 complete");
  await submit(mount.view.children[4].children[0].action, null);
  assert.equal(mount.view.children[3].children.length, 3);
});

test("the tiling shell keeps each window's actions and live pages separate", async () => {
  let current = "A";
  const layouts = new Map();
  const { context, turn } = host((method, input) => {
    const args = JSON.parse(input);
    if (method === "browser.snapshot") {
      return JSON.stringify({
        ok: {
          window: { id: current, activeTabId: current + "1", spaceId: "s" },
          profile: { id: "profile" },
          tabs: [1, 2].map((index) => ({ id: current + index, spaceId: "s", url: "https://example.com/" })),
          splits: [],
        },
      });
    }
    assert.equal(args.windowId, current);
    if (method === "browser.mutate") {
      assert.equal(args.action, "split");
      assert.deepEqual(args.tabIds, ["A1", "A2"]);
    } else if (method === "ui.mount") {
      assert.equal(args.slot, "root");
      assert.equal(args.mode, "replace");
      layouts.set(current, args.view.children);
    } else {
      assert.equal(method, "ui.unmount");
      layouts.delete(current);
    }
    return JSON.stringify({ ok: { windowId: current } });
  });
  runInNewContext(readFileSync(new URL("../../docs/plugins/tiling/main.js", import.meta.url), "utf8"), context);
  const click = (index) =>
    turn({ kind: "view", id: layouts.get(current)[0].children[index].action, args: { windowId: current, slot: "root", version: 1, value: null } });
  await turn({ kind: "command", id: "tile" });
  assert.deepEqual(
    layouts.get("A")[1].children.map((p) => p.tabId),
    ["A1", "A2"],
  );
  current = "B";
  await turn({ kind: "command", id: "reference" });
  assert.deepEqual(layouts.get("B")[1].children, [
    { type: "viewport", tabId: "B1" },
    { type: "web", url: "https://example.org/" },
  ]);
  current = "A";
  await click(1);
  assert.equal(layouts.get("A")[1].type, "column");
  assert.equal(layouts.get("B")[1].type, "row");
  await click(2);
  assert.deepEqual([...layouts.keys()], ["B"]);
});
