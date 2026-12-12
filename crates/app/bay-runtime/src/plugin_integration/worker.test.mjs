import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("./worker.js", import.meta.url), "utf8");
const sender = {
  id: "reviewed",
  frameId: 0,
  documentId: "original-document",
  origin: "https://example.com:8443",
  url: "https://example.com:8443/path",
  tab: { id: 12, incognito: false },
};

async function harness(world) {
  const { publicKey, privateKey } = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  const key = Buffer.from(await crypto.subtle.exportKey("raw", publicKey)).toString("base64");
  const calls = [];
  let receive, old;
  let approvals = 0;
  const integration = {
    auth: { key, url: "http://127.0.0.1:12345/lease/test/" },
    origin: sender.origin,
    scripts: ["asset0.js"],
    styles: ["asset1.css"],
    world,
  };
  const chrome = {
    runtime: {
      id: sender.id,
      onMessage: {
        addListener: (fn) => {
          receive = fn;
        },
      },
    },
    scripting: {
      executeScript: (args) => calls.push(args),
      insertCSS: (args) => calls.push(args),
    },
  };
  async function fetch(url, options) {
    assert.equal(options.method, "POST");
    assert.equal(options.redirect, "error");
    assert.equal(options.credentials, "omit");
    const nonce = url.slice(integration.auth.url.length);
    assert.match(nonce, /^[a-f0-9]{32}$/);
    const signature = await crypto.subtle.sign("Ed25519", privateKey, new TextEncoder().encode(nonce));
    if (approvals-- > 0) old = Buffer.from(signature).toString("base64");
    return { ok: true, text: async () => old ?? "" };
  }
  runInNewContext(source, { integration, chrome, fetch, URL, crypto, AbortSignal, TextEncoder, atob });
  const send = (client, message = "activate") =>
    new Promise((resolve) => {
      if (!receive(message, client, resolve)) resolve();
    });
  return {
    send,
    calls,
    approve: (count) => {
      approvals = count;
    },
  };
}

test("no page messages, frames, private tabs, port mismatch or untrusted extension senders", async () => {
  const { approve, send, calls } = await harness("MAIN");
  approve(100);
  for (const fields of [
    { id: "other" },
    { frameId: 1 },
    { tab: { id: 12, incognito: true } },
    { url: "https://example.com" },
    { origin: "https://example.com" },
    { documentId: null },
  ])
    await send({ ...sender, ...fields });
  await send(sender, { action: "activate" });
  assert.equal(calls.length, 0);
});

for (const world of ["ISOLATED", "MAIN"]) {
  test(world + " injection targets the verified document and rejects stale signatures", async () => {
    const { approve, send, calls } = await harness(world);
    await send(sender);
    assert.equal(calls.length, 0);
    approve(2);
    await send(sender);
    const target = { tabId: 12, documentIds: ["original-document"] };
    assert.deepEqual(structuredClone(calls), [
      { target, files: ["asset1.css"] },
      { target, files: ["asset0.js"], world },
    ]);
    await send(sender);
    assert.equal(calls.length, 2);
    approve(1);
    await send(sender);
    assert.equal(calls.length, 3);
    assert.equal(calls[2].files[0], "asset1.css");
  });
}
