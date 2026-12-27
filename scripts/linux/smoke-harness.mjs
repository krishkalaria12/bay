// What the Linux smoke checks share: Bay's test harness, and real X11 clicks on its controls.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";
import { gpuiRequest } from "../gpui/desktop-platform.mjs";

export const xdotool = (...args) => execFileSync("xdotool", args, { encoding: "utf8" });

export async function waitFor(name, check) {
  for (const end = Date.now() + 10000; Date.now() < end; await delay(100)) {
    const value = await check();
    if (value) return value;
  }
  throw new Error("Timed out waiting for " + name);
}

// X11 clipboard owners answer asynchronously. Wait for the actual selection before editing the field.
export async function waitForClipboard(expected) {
  let last;
  try {
    await waitFor("clipboard text", () => {
      const read = spawnSync("xclip", ["-selection", "clipboard", "-o"], { encoding: "utf8", timeout: 2000 });
      if (read.error) throw read.error;
      last = read.status === 0 ? read.stdout : read.stderr;
      return read.status === 0 && last === expected;
    });
  } catch (error) {
    if (last === undefined) throw error;
    assert.equal(last, expected, "Unexpected X11 clipboard content");
    throw error;
  }
}

export function windowSize(id) {
  const geometry = xdotool("getwindowgeometry", "--shell", id);
  return { width: Number(geometry.match(/WIDTH=(\d+)/)[1]), height: Number(geometry.match(/HEIGHT=(\d+)/)[1]) };
}

// The search field sits above eight 40px suggestions on this Xvfb display (bay-command-bar/src/draw.rs).
export const searchFieldY = (height) => (height - 8 * 40 - 1 - 12) / 2;

/** The Bay running on `data`; it must be the front window the `button` point is read from. */
export function harness(data) {
  const ask = (command) => gpuiRequest(data, command);
  const accessibilityTree = async () => (await ask({ app: "a11y" })).windows[0].tree;

  /** Where the centre of the control `matches` picks is in the native `window`. */
  async function centre(name, window, matches) {
    const { frame, bounds } = await waitFor(name, async () => {
      const tree = await accessibilityTree();
      const node = Object.values(tree?.nodes ?? {}).find(matches);
      if (node?.bounds) return { frame: tree.frame, bounds: node.bounds };
    });

    // AccessKit bounds are physical pixels relative to GPUI. Only the symmetric resize border
    // should separate the GPUI viewport from the X window on the test display.
    const geometry = Object.fromEntries(
      xdotool("getwindowgeometry", "--shell", window)
        .trim()
        .split("\n")
        .map((line) => line.split("=")),
    );
    const dx = geometry.WIDTH - frame.viewport_size.width * frame.scale_factor;
    const dy = geometry.HEIGHT - frame.viewport_size.height * frame.scale_factor;
    assert.ok(Math.abs(dx - dy) <= 2, `Unexpected top bar or frame insets (extra width ${dx}, height ${dy})`);
    return [String(Math.round(bounds.x + (bounds.width + dx) / 2)), String(Math.round(bounds.y + (bounds.height + dy) / 2))];
  }

  const button = (label, window) => centre(`the ${label} button`, window, (n) => n.aria.role === "Button" && n.aria.label === label);

  return { ask, accessibilityTree, button, centre };
}
