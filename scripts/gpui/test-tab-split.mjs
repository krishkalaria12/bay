// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-tab-split.mjs
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
    const tabs = ["First", "Second", "Third", "Fourth"].map((id) => ({ id, url: `http://127.0.0.1:${server.address().port}/${id}` }));
    const settings = layout === "top" ? { tabLayout: "top" } : { sidebarPosition: layout === "right" ? "right" : "left" };
    const fixture = session({ tabs, settings: { ...settings, restoreSession: true, launchTab: "lastTab" } });
    writeFileSync(join(data, "session.json"), JSON.stringify(fixture));
    writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
    async function start() {
      child = spawn(binary, ["--disable-features=MacWebContentsOcclusion"], {
        env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1" },
        stdio: "ignore",
      });
      for (const end = Date.now() + 30000; ;) {
        try {
          await ask({ app: "a11y", enabled: true }, 1500);
          return;
        } catch (error) {
          if (error.message !== "GPUI harness timed out" || Date.now() >= end) throw error;
        }
      }
    }
    async function stop() {
      if (!child || child.exitCode !== null) return;
      child.kill();
      await new Promise((resolve) => child.once("exit", resolve));
    }
    await start();

    const getTree = async () => (await ask({ app: "a11y" })).windows[0]?.tree;
    const find = (frame, id) => Object.values(frame?.nodes ?? {}).find((n) => n.element_id === `Name("${id}")`);
    const point = (tree, { x, y, width, height }, across, down = 0.5) => ({
      x: (x + width * across) / tree.frame.scale_factor,
      y: (y + height * down) / tree.frame.scale_factor,
    });
    async function dragBetween(from, to) {
      const steps = [
        { type: "move", ...from },
        { type: "down", ...from },
      ];
      for (let i = 1; i <= 20; i++) {
        steps.push({ type: "drag", x: from.x + ((to.x - from.x) * i) / 20, y: from.y + ((to.y - from.y) * i) / 20 });
      }
      steps.push({ type: "up", ...to });
      await ask({ app: "mouse", steps });
    }
    /** The panes shown, from the left and then the top, once `ready` says so. */
    async function shownPanes(ready) {
      let panes;
      for (const end = Date.now() + 5000; Date.now() < end;) {
        const tree = await getTree();
        panes = tabs
          .map(({ id }) => find(tree, `pane:${id}`))
          .filter((pane) => pane?.bounds.width > 0)
          .sort((a, b) => a.bounds.x - b.bounds.x || a.bounds.y - b.bounds.y);
        if (ready(panes)) break;
      }
      return panes;
    }
    const names = (panes) => panes.map((pane) => pane.aria.label);
    async function drag(tab, anchor, fraction, expected, down) {
      let from, to;
      for (const end = Date.now() + 5000; Date.now() < end;) {
        const tree = await getTree();
        const row = find(tree, `${layout === "top" ? "strip" : "t"}:${tab}`);
        const pane = find(tree, `pane:${anchor}`);
        if (!row || pane?.aria.label !== anchor) continue;
        from = point(tree, row.bounds, 0.5);
        to = point(tree, pane.bounds, fraction, down);
        break;
      }
      assert.ok(from && to, `Missing tab ${tab} or page ${anchor}`);
      await dragBetween(from, to);
      const panes = await shownPanes((panes) => panes.length === expected.length && names(panes).includes(tab));
      assert.deepEqual(names(panes), expected);
    }
    /** Two columns of two: made by dragging, resized, and the same after a restart. */
    async function checkFour() {
      await drag("Second", "First", 0.6, ["First", "Second"]);
      await drag("Third", "First", 0.5, ["First", "Third", "Second"], 0.95);
      await drag("Fourth", "Second", 0.5, ["First", "Third", "Second", "Fourth"], 0.95);
      const four = (panes) => panes.length === 4;
      const bounds = (panes) => panes.map((pane) => pane.bounds);
      const even = bounds(await shownPanes(four));
      const tree = await getTree();
      const [, , second, fourth] = even;
      // The gap between the two on the right, and only theirs.
      const gap = { ...second, y: second.y + second.height, height: fourth.y - second.y - second.height };
      const from = point(tree, gap, 0.5);
      await dragBetween(from, { ...from, y: from.y - 60 });
      const moved = 60 * tree.frame.scale_factor;
      const near = (a, b) => Math.abs(a - b) <= 2 * tree.frame.scale_factor;
      const resized = bounds(await shownPanes((panes) => near(panes[2].bounds.height, second.height - moved)));
      assert.ok(near(resized[2].height, second.height - moved) && near(resized[3].height, fourth.height + moved));
      assert.deepEqual(resized.slice(0, 2), even.slice(0, 2));
      const saved = () => JSON.parse(readFileSync(join(data, "session.json"), "utf8")).splits[0]?.stacks?.[1];
      for (const end = Date.now() + 10000; !(saved()?.sizes[0] < 0.5);) {
        assert.ok(Date.now() < end, "The split wasn't saved");
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      await stop();
      await start();
      const again = await shownPanes(four);
      assert.deepEqual(names(again), ["First", "Third", "Second", "Fourth"]);
      assert.deepEqual(bounds(again), resized);
      console.log("Passed opening, resizing and restoring four panes");
    }

    if (layout === "four") {
      await checkFour();
      return;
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
  for (const layout of ["right", "left", "top", "four"]) await checkLayout(layout);
} finally {
  server.close();
}
