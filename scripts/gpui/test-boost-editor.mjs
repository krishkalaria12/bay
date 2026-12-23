// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-boost-editor.mjs
// The Boost editor closes from its button, and from Esc in one of its fields, without taking Bay with it.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { gpuiRequest } from "./desktop-platform.mjs";
import { session, sleep } from "../lib/instance.mjs";

const root = resolve(import.meta.dirname, "../..");
const binary = join(root, "target", process.argv[2] ?? "gpui", "Bay GPUI.app/Contents/MacOS/bay");
assert.ok(existsSync(binary), "Build the development app first");
const server = createServer((_req, res) => {
  res.setHeader("Content-Type", "text/html");
  res.end("<title>Boosted</title>Test page");
});
await new Promise((listening) => server.listen(0, "127.0.0.1", listening));

/** Runs one check in its own copy of Bay, so a crash in one says nothing about the next. */
async function withEditor(name, close) {
  const data = mkdtempSync(join(tmpdir(), "bay-boost-editor-"));
  const tabs = [{ id: "page", url: `http://127.0.0.1:${server.address().port}/` }];
  writeFileSync(join(data, "session.json"), JSON.stringify(session({ tabs, settings: { restoreSession: true, launchTab: "lastTab" } })));
  writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  const child = spawn(binary, ["--disable-features=MacWebContentsOcclusion"], {
    env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1" },
    stdio: "ignore",
  });
  const running = () => child.exitCode === null && child.signalCode === null;
  const ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive: running });

  /** The first answer from `check`, for up to 5 seconds. */
  async function until(what, check) {
    for (const end = Date.now() + 5000; Date.now() < end; await sleep(50)) {
      const found = await check();
      if (found) return found;
    }
    throw new Error(`Timed out waiting for ${what}`);
  }
  const editors = async () => Object.keys((await ask({ app: "boosts" })).editors).length;

  /** Clicks the topmost element with this id. */
  async function click(id) {
    const at = await until(id, async () => {
      const tree = (await ask({ app: "a11y" })).windows[0]?.tree;
      const [node] = Object.values(tree?.nodes ?? {})
        .filter((n) => n.element_id === `Name("${id}")` && n.bounds?.width > 0)
        .sort((a, b) => a.bounds.y - b.bounds.y);
      if (!node) return undefined;
      const { x, y, width, height } = node.bounds;
      return { x: (x + width / 2) / tree.frame.scale_factor, y: (y + height / 2) / tree.frame.scale_factor };
    });
    await ask({ app: "mouse", steps: ["move", "down", "up"].map((type) => ({ type, ...at })) });
  }

  try {
    for (const end = Date.now() + 30000; ;) {
      try {
        await ask({ app: "a11y", enabled: true }, 1500);
        break;
      } catch (error) {
        if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
      }
    }
    await until("the Boost editor", async () => {
      await ask({ app: "boosts", do: "open" });
      return editors();
    });
    await close({ ask, click });
    await until("the editor to close", async () => (await editors()) === 0);
    console.log(`Passed closing the Boost editor with ${name}`);
  } finally {
    if (running()) {
      child.kill();
      await new Promise((exited) => child.once("exit", exited));
    }
    rmSync(data, { recursive: true, force: true });
  }
}

try {
  await withEditor("its button", ({ click }) => click("boost-close"));
  await withEditor("Esc in the CSS field", async ({ ask, click }) => {
    await ask({ app: "boosts", do: "view", code: true });
    await click("text-input");
    await ask({ app: "keys", keys: ["escape"] });
  });
} finally {
  server.close();
}
