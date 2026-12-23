// Drives a filming copy of Bay with a scratch profile. Run from the repository root; see src/bay-horizon/README.md for the setup.
//   node apps/videos/scripts/bay-horizon/live.mjs start | stop | ask '<json>' | shot <file>
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, openSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { session, sleep } from "../../../../scripts/lib/instance.mjs";

export { sleep };
export const rig = join(homedir(), "Movies/bay-horizon-rec");
export const takes = join(rig, "takes");
export const data = join(rig, "profile");
const env = {
  ...process.env,
  BAY_DATA_DIR: data,
  BAY_BACKGROUND: "1",
  BAY_DOWNLOADS_DIR: join(data, "downloads"),
};
delete env.BAY_REMOTE_DEBUGGING_PORT;
delete env.BAY_CDP_URL;
// Off: it swaps the app's Metal frame clock for an older one that stalls while a page animates.
delete env.BAY_DEV_RENDER_HIDDEN;
const file = (name) => join(data, name);
const pid = () => Number(readFileSync(file("film.pid"), "utf8"));

const fav = (id, title, url, spaceId = "default") => ({ id, title, url, spaceId, pinned: true, pinnedUrl: url });
const row = (id, title, url, folderId, spaceId = "default") => ({ id, title, url, spaceId, pinnedRow: true, pinnedUrl: url, folderId });
const tab = (id, title, url, spaceId = "default") => ({ id, title, url, spaceId });
const folder = (id, name, collapsed = false, spaceId = "default") => ({ id, spaceId, name, icon: null, collapsed, createdAt: 1 });
export const tabs = [
  fav("f1", "YouTube", "https://www.youtube.com/"),
  fav("f2", "Bandcamp", "https://bandcamp.com/"),
  fav("f3", "Wikipedia", "https://www.wikipedia.org/"),
  fav("f4", "Letterboxd", "https://letterboxd.com/"),
  fav("f5", "Unsplash", "https://unsplash.com/"),
  fav("f6", "Are.na", "https://www.are.na/"),
  row("b1", "Sailing - Wikipedia", "https://en.wikipedia.org/wiki/Sailing", "fweekend"),
  row("b2", "Sourdough - Wikipedia", "https://en.wikipedia.org/wiki/Sourdough", "fweekend"),
  row("r1", "Kottke", "https://kottke.org/", "fread"),
  tab("guide", "Fast and beautiful · A field guide", "http://fieldguide.example/guide/"),
  tab("bridge", "Golden Gate Bridge - Wikipedia", "https://en.wikipedia.org/wiki/Golden_Gate_Bridge"),
  tab("table", "Harbor & Pine · Book a table", "http://harborandpine.example/harbor/"),
  tab("apod", "Astronomy Picture of the Day", "https://apod.nasa.gov/apod/astropix.html"),
  tab("type", "Typography - Wikipedia", "https://en.wikipedia.org/wiki/Typography"),
  fav("w1", "GitHub", "https://github.com/", "work"),
  fav("w2", "Figma", "https://www.figma.com/", "work"),
  fav("w3", "Linear", "https://linear.app/", "work"),
  fav("w4", "Notion", "https://www.notion.com/", "work"),
  fav("w5", "Raycast", "https://www.raycast.com/", "work"),
  fav("w6", "Vercel", "https://vercel.com/", "work"),
  row("c1", "web.dev", "https://web.dev/", "flaunch", "work"),
  row("c2", "Remotion", "https://www.remotion.dev/", "flaunch", "work"),
  row("d1", "MDN Web Docs", "https://developer.mozilla.org/en-US/", "fdocs", "work"),
  tab("plan", "Spring launch · Plan", "http://launchplan.example/plan/", "work"),
  tab("css", "CSS grid layout - MDN", "https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_grid_layout", "work"),
  tab("wcag", "Color contrast - WebAIM", "https://webaim.org/resources/contrastchecker/", "work"),
];
const spaces = [
  { name: "Personal", color: "orange", icon: "⛵️", theme: { colors: ["#FFB07A", "#F7724A"], intensity: 0.95, grain: 0.1 } },
  { name: "Work", color: "blue", icon: "💼", theme: { colors: ["#9DBDFF", "#5E8BF5"], intensity: 0.95, grain: 0.1 } },
];

function start() {
  rmSync(data, { recursive: true, force: true });
  mkdirSync(join(data, "downloads"), { recursive: true });
  writeFileSync(file("onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  writeFileSync(
    file("session.json"),
    JSON.stringify(
      session({
        spaces,
        tabs,
        windows: [{ frame: [60, 60, 1440, 900], activeTabIds: { default: "guide", work: "plan" } }],
        pinnedFolders: [
          folder("fweekend", "Weekend"),
          folder("fread", "Reading", true),
          folder("flaunch", "Launch", false, "work"),
          folder("fdocs", "Docs", true, "work"),
        ],
        settings: { cliControl: true, appearance: "light", launchTab: "lastTab", searchSuggestions: false, warnBeforeQuitting: false },
      }),
    ),
  );
  const log = openSync(file("app.log"), "a");
  const child = spawn(
    join(rig, "Bay Film.app/Contents/MacOS/Bay"),
    [
      "--host-resolver-rules=" + ["harborandpine", "fieldguide", "launchplan"].map((site) => `MAP ${site}.example 127.0.0.1:8765`).join(", "),
      "-ApplePersistenceIgnoreState",
      "YES",
    ],
    { env: { ...env, DYLD_INSERT_LIBRARIES: join(rig, "offscreen.dylib") }, stdio: ["ignore", log, log], detached: true },
  );
  child.unref();
  writeFileSync(file("film.pid"), String(child.pid));
  return child.pid;
}
function stop() {
  try {
    process.kill(pid());
  } catch {}
}

let seq = Date.now();
export async function ask(cmd) {
  const id = "film-" + ++seq;
  writeFileSync(file("request.tmp"), "// " + id + "\n" + JSON.stringify(cmd) + "\n");
  renameSync(file("request.tmp"), file("dev-eval.js"));
  for (let n = 0; n < 6000; n++) {
    try {
      const v = JSON.parse(readFileSync(file("dev-eval-result.json"), "utf8"));
      if (v.id === id) {
        if (v.error) throw Object.assign(Error(v.error), { answered: true });
        return v.result;
      }
    } catch (e) {
      if (e.answered) throw e;
    }
    await sleep(8);
  }
  throw Error("No response from the filming copy");
}
export const run = (run, args = {}) => ask({ run, args: { window: "w1", ...args } });
export const menu = (id) => ask({ app: "menu", id, window: "w1" });
export const keys = (...k) => ask({ app: "keys", keys: k });
export const mouse = (steps) => ask({ app: "mouse", window: "w1", steps });
export const activate = (id) => run("activate", { id });
export async function type(text, gap = 90) {
  for (const [i, k] of [...text].entries()) {
    await keys(k === " " ? "space" : k);
    // A person's rhythm: a little uneven.
    await sleep(gap * (0.75 + 0.5 * Math.abs(Math.sin(i * 7.3))));
  }
}
function windowId() {
  return Number(execFileSync(join(rig, "winid"), [String(pid())], { encoding: "utf8" }));
}
function shot(path) {
  execFileSync("screencapture", ["-x", "-o", "-l" + windowId(), path]);
}
// Records the window for `seconds` while `action` runs. Marks are seconds since the action began.
export async function movie(name, seconds, action) {
  const out = join(takes, name + ".mov");
  const rec = spawn(join(rig, "window"), [String(windowId()), String(seconds), out], { stdio: "inherit" });
  const done = new Promise((yes, no) => rec.once("exit", (code) => (code ? no(Error("Capture failed")) : yes())));
  await sleep(1000);
  const t0 = Date.now();
  const marks = {};
  const mark = (label) => (marks[label] = +((Date.now() - t0) / 1000).toFixed(3));
  trackFrom(() => (Date.now() - t0) / 1000);
  await action(mark);
  await done;
  writeFileSync(join(takes, name + ".json"), JSON.stringify({ marks, track }, null, 0));
  console.log("movie", name, JSON.stringify(marks));
}

// Pointer input is logged so the edit can draw the cursor where the window got each event.
let track = [];
let at = { x: 760, y: 470 };
let clock = () => 0;
function trackFrom(elapsed) {
  track = [];
  clock = elapsed;
}
async function steps(list) {
  const t0 = clock();
  list.forEach((s, i) => track.push({ t: +(t0 + i * 0.016).toFixed(3), x: s.x, y: s.y, down: s.type === "down" || s.type === "drag" }));
  await mouse(list);
  await sleep(list.length * 16 + 40);
  at = list.at(-1);
}
const ease = (t) => t * t * t * (10 + t * (-15 + 6 * t));
export async function glide(x, y, n = 26) {
  const from = { ...at };
  await steps(
    Array.from({ length: n }, (_, i) => {
      const k = ease((i + 1) / n);
      return { type: "move", x: from.x + (x - from.x) * k, y: from.y + (y - from.y) * k };
    }),
  );
}
export async function tap(x, y, n = 26, extra = {}) {
  await glide(x, y, n);
  await steps([
    { type: "down", x, y, ...extra },
    { type: "up", x, y, ...extra },
  ]);
}
// Presses where the pointer is, drags there and lets go; a held drag goes on with the next one.
let held = false;
export async function drag(x, y, n = 40, hold = false) {
  const from = { ...at };
  if (!held) {
    await sleep(110);
    await steps([{ ...from, type: "down" }]);
    await sleep(60);
  }
  await steps(
    Array.from({ length: n }, (_, i) => {
      const k = ease((i + 1) / n);
      return { type: "drag", x: from.x + (x - from.x) * k, y: from.y + (y - from.y) * k };
    }),
  );
  held = hold;
  if (!hold) await steps([{ type: "up", x, y }]);
}

if (import.meta.url === "file://" + encodeURI(process.argv[1])) {
  const [cmd, arg] = process.argv.slice(2);
  if (cmd === "start") {
    console.log("pid", start());
    await sleep(9000);
    console.log(JSON.stringify((await ask({ get: "windows" })).map((w) => [w.id, w.shown])));
  } else if (cmd === "ask") console.log(JSON.stringify(await ask(JSON.parse(arg)), null, 1));
  else if (cmd === "shot") shot(arg);
  else if (cmd === "stop") stop();
}
