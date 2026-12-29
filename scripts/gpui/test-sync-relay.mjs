// After scripts/gpui/build-app.sh, run this on a disposable profile with a loopback-only relay.
// Keep the relay stalled until the local read returns. Never log keys, request paths or bodies.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { screen } from "./desktop-platform.mjs";
import { withScratchApp } from "./scratch.mjs";

let pending = 0;
let peak = 0;
let writes = 0;
let hang = false;
let stalled = false;
const files = new Map();
const relay = createServer((request, reply) => {
  request.resume();
  request.once("end", () => {
    if (hang) {
      stalled = true;
      return;
    }
    const route = request.url.split("/");
    const scope = route.slice(0, 5).join("/");
    if (request.method === "PUT") {
      // Keep replies in flight long enough for the worker to queue the next upload.
      pending++;
      peak = Math.max(peak, pending);
      setTimeout(() => {
        if (!files.has(scope)) files.set(scope, new Set());
        files.get(scope).add(route.at(-1));
        writes++;
        pending--;
        reply.writeHead(204).end();
      }, 100);
    } else if (request.method === "GET") {
      const ids = [...(files.get(scope) ?? [])];
      reply.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ ids, version: writes }));
    } else {
      reply.writeHead(404).end();
    }
  });
});

await new Promise((resolve) => relay.listen(0, "127.0.0.1", resolve));
process.env.BAY_SYNC_RELAY = `http://127.0.0.1:${relay.address().port}`;

try {
  await withScratchApp({ build: process.argv[2], tabs: ["First", "Second", "Third"] }, async ({ ask, run }) => {
    const { until } = screen(ask);
    const sync = (action) => ask({ app: "sync", do: action });
    const step = async (action) => {
      await sync(action);
      return until(action, async () => (await sync()).last?.[action]);
    };

    assert.equal(await step("turnOn"), "ok");
    await step("now");
    // Make real encrypted folder entries before pairing the relay.
    for (let i = 0; i < 12; i++) {
      await run("updateSettings", { warnBeforeQuitting: i % 2 === 1 });
      await step("now");
    }
    const catchUp = performance.now();
    await ask({ app: "sync", do: "relay", on: true });
    await step("now");
    console.log(`Uploaded ${writes} files in ${Math.round(performance.now() - catchUp)} ms with up to ${peak} requests in flight`);
    assert.ok(
      [...files.values()].some((scope) => scope.size > 1),
      "fixture needs multiple files in a single scope",
    );
    assert.ok(peak > 1, "the desktop HTTP adapter serialized mirror uploads");

    hang = true;
    await sync("now");
    await until("relay request in flight", () => stalled);
    const started = performance.now();
    const words = await step("words");
    assert.ok(Array.isArray(words) && words.length > 0, "no local recovery words while the relay is stalled");
    console.log(`Local recovery read completed in ${Math.round(performance.now() - started)} ms while the relay was stalled`);
  });
} finally {
  relay.close();
  relay.closeAllConnections();
}
