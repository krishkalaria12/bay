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
  return { bay: context.bay, emit: (name, data) => dispatch(JSON.stringify({ kind: "event", event: { name, data } })) };
}

test("the resource bridge forwards arguments to each advertised wire method", async () => {
  const { bay } = host((method, args) => JSON.stringify({ ok: { method, args: JSON.parse(args) } }));
  const groups = ["files", "clipboard", "secrets", "network", "process", "workers", "timers"];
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
