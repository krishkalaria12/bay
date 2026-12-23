// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-tab-split.mjs
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { gpuiRequest } from "./desktop-platform.mjs";
import { session } from "../lib/instance.mjs";

const root = resolve(import.meta.dirname, "../..");
const binary = join(root, "target", process.argv[2] ?? "gpui", "Bay GPUI.app/Contents/MacOS/bay");
assert.ok(existsSync(binary), "Build the development app first");
const server = createServer((req, res) => {
  res.setHeader("Content-Type", "text/html");
  res.end(`<title>${req.url.slice(1).replace(/[^a-z]/gi, "")}</title>Test page`);
});

async function checkLayout(layout) {
  const data = mkdtempSync(join(root, "target/tab-split-"));
  let child;
  const ask = (command, timeout) => gpuiRequest(data, command, { timeout, alive: () => child.exitCode === null });

  try {
    const tabs = ["First", "Second", "Third"].map((id) => ({ id, url: `http://127.0.0.1:${server.address().port}/${id}` }));
    const settings = layout === "top" ? { tabLayout: "top" } : { sidebarPosition: layout };
    const fixture = session({ tabs, settings: { ...settings, restoreSession: true, launchTab: "lastTab" } });
    writeFileSync(join(data, "session.json"), JSON.stringify(fixture));
    writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
    child = spawn(binary, ["--disable-features=MacWebContentsOcclusion"], {
      env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1" },
      stdio: "ignore",
    });
    for (const end = Date.now() + 30000; ;) {
      try {
        await ask({ app: "a11y", enabled: true }, 1500);
        break;
      } catch (error) {
        if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
      }
    }

    const getTree = async () => (await ask({ app: "a11y" })).windows[0]?.tree;
    const find = (frame, id) => Object.values(frame?.nodes ?? {}).find((n) => n.element_id === `Name("${id}")`);
    async function drag(tab, anchor, fraction, expected) {
      let from, to;
      for (const end = Date.now() + 5000; Date.now() < end;) {
        const tree = await getTree();
        const row = find(tree, `${layout === "top" ? "strip" : "t"}:${tab}`);
        const pane = find(tree, `pane:${anchor}`);
        if (!row || pane?.aria.label !== anchor) continue;
        const point = ({ x, y, width, height }, f) => ({
          x: (x + width * f) / tree.frame.scale_factor,
          y: (y + height / 2) / tree.frame.scale_factor,
        });
        from = point(row.bounds, 0.5);
        to = point(pane.bounds, fraction);
        break;
      }
      assert.ok(from && to, `Missing tab ${tab} or page ${anchor}`);
      const steps = [
        { type: "move", ...from },
        { type: "down", ...from },
      ];
      for (let i = 1; i <= 20; i++) {
        steps.push({ type: "drag", x: from.x + ((to.x - from.x) * i) / 20, y: from.y + ((to.y - from.y) * i) / 20 });
      }
      steps.push({ type: "up", ...to });
      await ask({ app: "mouse", steps });
      let visible;
      for (const end = Date.now() + 5000; Date.now() < end;) {
        const tree = await getTree();
        visible = expected
          .map((id) => find(tree, `pane:${id}`))
          .filter((pane) => pane?.bounds.width > 0)
          .sort((a, b) => a.bounds.x - b.bounds.x)
          .map((pane) => pane.aria.label);
        if (visible.length === expected.length && visible.includes(tab)) break;
      }
      assert.deepEqual(visible, expected);
    }

    // With the sidebar on the right this is right of the page midpoint but left of the old window-based threshold.
    await drag("Second", "First", 0.6, ["First", "Second"]);
    await drag("Third", "First", 0.25, ["Third", "First", "Second"]);
    console.log(`Passed dragging tabs from the ${layout} to both sides of a Chromium pane`);
  } finally {
    if (child && child.exitCode === null) {
      child.kill();
      await new Promise((resolve) => child.once("exit", resolve));
    }
    rmSync(data, { recursive: true, force: true });
  }
}

try {
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  for (const layout of ["right", "left", "top"]) await checkLayout(layout);
} finally {
  server.close();
}
