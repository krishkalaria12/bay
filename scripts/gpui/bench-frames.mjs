// macOS, after scripts/gpui/build-app.sh --release: node scripts/gpui/bench-frames.mjs [build folder] [--both]
// How soon Bay shows an input and how evenly the page moves with the window, read from the window server's own frames.
// Takes about 45 seconds, twice that with --both, which adds a run that leaves inputs to the display link. Keep the
// screen on and the computer otherwise idle. The window stays off screen but for a sliver, and never takes focus. With
// a checkout in a folder macOS guards (Desktop, Documents), pass a build folder elsewhere.
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { enableAccessibility } from "./desktop-platform.mjs";
import { defaultBuild, withScratchApp } from "./scratch.mjs";

const root = resolve(import.meta.dirname, "../..");
const build = resolve(process.argv.slice(2).find((arg) => !arg.startsWith("--")) ?? defaultBuild);
const temp = mkdtempSync(join(tmpdir(), "bay-frames-"));
const [shim, edges, log] = ["offscreen.dylib", "window-edges", "inputs.log"].map((name) => join(temp, name));

const INPUTS = 40;
/** Even, so that the sidebar ends up open. */
const SLIDES = 20;
/** Two inputs closer than this are one: a press and its release share a frame. */
const INPUT_GAP = 60;
/** How far one colour channel may differ before the page and the window around it count as apart. */
const TOLERANCE = 20;

const quantile = (values, at) => values.toSorted((a, b) => a - b)[Math.floor(values.length * at)];
const ms = (value) => (value === undefined ? "–" : `${value.toFixed(1)} ms`);

/** When each logged input arrived, in the window server's clock. */
function inputs() {
  const lines = readFileSync(log, "utf8").trim().split("\n").filter(Boolean);
  const arrived = lines.map((line) => Number(line.split(" ")[8]) * 1000);
  return arrived.toSorted((a, b) => a - b).filter((at, i, all) => !i || at - all[i - 1] > INPUT_GAP);
}

/** From an input's arrival to the first new picture. */
function reportInputs(name, frames) {
  const changed = frames.filter((frame, i) => i && frame.hash !== frames[i - 1].hash);
  const arrived = inputs();
  const waits = arrived.map((at) => changed.find((frame) => frame.at > at)?.at - at).filter((wait) => wait < 140);
  console.log(
    `  ${name.padEnd(22)} seen after ${ms(quantile(waits, 0.5))}, 90% within ${ms(quantile(waits, 0.9))} (${waits.length} of ${arrived.length} inputs)`,
  );
}

/** The average colour of some pixels: the window's glass is dithered, so single ones differ. */
function tint(pixels) {
  const sums = [0, 0, 0];
  pixels.match(/../g)?.forEach((hex, i) => (sums[i % 3] += parseInt(hex, 16)));
  return sums.map((sum) => (sum * 6) / pixels.length);
}

/** Steps that took more than one refresh, and frames whose page and surroundings had moved differently. */
function reportMotion(name, frames) {
  // The pixels beside the page are the window's only while the sidebar is open.
  const shown = (frame) => frame.page > 60;
  const steps = [];
  for (const [i, frame] of frames.entries()) {
    const last = frames[i - 1];
    if (last && shown(frame) && shown(last) && frame.page !== last.page) steps.push({ took: frame.at - last.at, tint: tint(frame.beside) });
  }

  const refresh = quantile(
    steps.map((step) => step.took),
    0.5,
  );
  // A much longer one is the pause between two motions.
  const late = steps.filter((step) => step.took > refresh * 1.3 && step.took < refresh * 5).length;
  const usual = [0, 1, 2].map((channel) =>
    quantile(
      steps.map((step) => step.tint[channel]),
      0.5,
    ),
  );
  const apart = steps.filter((step) => step.tint.some((value, channel) => Math.abs(value - usual[channel]) > TOLERANCE)).length;
  console.log(`  ${name.padEnd(22)} ${steps.length} steps of ${ms(refresh)}, ${late} late, page and window apart in ${apart}`);
}

/** The mouse steps that drag from one point to another. */
function drag(from, to, count) {
  const steps = [
    { type: "move", ...from },
    { type: "down", ...from },
  ];
  for (let i = 1; i <= count; i++) steps.push({ type: "drag", x: from.x + ((to.x - from.x) * i) / count, y: from.y + ((to.y - from.y) * i) / count });
  steps.push({ type: "up", ...to });
  return steps;
}

async function measure(label, env) {
  console.log(label);
  writeFileSync(log, "");

  const options = {
    build,
    tabs: ["First", "Second", "Third", "Fourth"],
    // Hidden windows skip their Metal frames in other checks; here they are the point.
    env: { ...env, BAY_DEV_RENDER_HIDDEN: undefined, BAY_GPUI_LATENCY_LOG: log, DYLD_INSERT_LIBRARIES: shim },
    pageStyle: "background:#f0f;color:#f0f",
  };

  await withScratchApp(options, async ({ ask, menu, pid }) => {
    const mouse = (...steps) => ask({ app: "mouse", steps });
    await delay(3000);

    /** Where an element is once it appears, by its role and how its label starts. */
    async function place(role, label) {
      for (const end = Date.now() + 8000; Date.now() < end; await delay(100)) {
        const nodes = Object.values((await ask({ app: "a11y" })).windows[0]?.tree?.nodes ?? {});
        const found = nodes.find((node) => node.aria?.role === role && node.aria.label?.startsWith(label) && node.drawn?.width > 0);
        if (found) return found.drawn;
      }
      throw new Error(`No ${role} ${label}`);
    }

    /** The frames shown while `work` runs. */
    async function watch(work) {
      const watcher = spawn(edges, [String(pid), "0.5"], { stdio: ["pipe", "pipe", "inherit"] });
      const frames = [];
      let ready;
      const started = new Promise((resolve, reject) => {
        ready = resolve;
        watcher.once("exit", () => reject(new Error("window-edges stopped")));
      });
      createInterface({ input: watcher.stdout }).on("line", (line) => {
        if (line === "ready") return ready();
        const [at, hash, page, beside = ""] = line.split(" ");
        frames.push({ at: Number(at), hash, page: Number(page), beside });
      });
      await started;
      await delay(300);
      writeFileSync(log, "");
      await work();
      await delay(300);
      watcher.stdin.end();
      return frames;
    }

    // A random wait keeps the inputs from falling at the same point of every refresh.
    const pause = (length) => delay(length + Math.random() * 30);

    const hovers = await watch(async () => {
      for (let i = 0; i < INPUTS; i++) {
        await mouse({ type: "move", x: 110, y: 290 + (i % 2) * 36 });
        await pause(130);
      }
    });
    reportInputs("Hover a row", hovers);

    const slides = await watch(async () => {
      for (let i = 0; i < SLIDES; i++) {
        await mouse({ type: "move", x: 110, y: 290 + (i % 2) * 36 });
        await delay(40);
        await menu("toggleSidebar");
        await pause(450);
      }
    });
    reportMotion("Slide the sidebar", slides);

    await enableAccessibility(ask);
    const [row, page] = [await place("Tab", "Second"), await place("Group", "First")];
    await mouse(...drag({ x: row.x + 60, y: row.y + 18 }, { x: page.x + page.width * 0.2, y: page.y + page.height / 2 }, 20));
    const [left, right] = [await place("Group", "Second"), await place("Group", "First")];
    const gap = { x: (left.x + left.width + right.x) / 2, y: page.y + page.height / 2 };
    const resizes = await watch(async () => {
      for (const way of [-1, 1, 1, -1]) {
        const to = { ...gap, x: gap.x + way * 150 };
        await mouse(...drag(gap, to, 30));
        await delay(700);
        gap.x = to.x;
      }
    });
    reportMotion("Drag a split", resizes);

    await menu("focusCommandBar");
    await delay(600);
    const keys = await watch(async () => {
      for (let i = 0; i < INPUTS; i++) {
        await ask({ app: "nativeKeys", keys: [i % 2 ? "up" : "down"] });
        await pause(130);
      }
    });
    reportInputs("Arrow in command bar", keys);
  });
}

try {
  const compile = (...args) => execFileSync("clang", ["-fobjc-arc", "-framework", "AppKit", ...args], { cwd: root });
  compile("-dynamiclib", "-DBAY_FILMING", "-framework", "Carbon", "scripts/gpui/bench-offscreen.m", "scripts/gpui/no-activate.m", "-o", shim);
  compile("-O2", "-framework", "ScreenCaptureKit", "-framework", "CoreMedia", "-framework", "CoreVideo", "scripts/gpui/window-edges.m", "-o", edges);
  if (process.argv.includes("--both")) await measure("Inputs on the display link", { BAY_GPUI_GESTURE_PRESENT: "scroll" });
  await measure("Bay", {});
} finally {
  rmSync(temp, { recursive: true, force: true });
}
