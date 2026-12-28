// The GPUI app, Chromium pages and test harness all share one disposable profile per pass.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { arch, cpus, platform, release, tmpdir, totalmem } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { binaryOf, desktopHost, launch, session, sleep } from "../../lib/instance.mjs";
import { checkedBuild, gpuiRequest, prepareDesktopDocuments } from "../../gpui/desktop-platform.mjs";

import { uxSeed, measureUx } from "./ux.mjs";

const fixture = readFileSync(new URL("./fixture.html", import.meta.url));
export function seed(origin, mode) {
  return session({
    spaces: ["Personal", "Work"],
    windows: [{ sidebarOpen: mode === "full" }],
    settings: { restoreSession: true, launchTab: "lastTab", tabLayout: "sidebar" },
    tabs: [
      { id: "a", url: origin + "/a" },
      { id: "b", url: origin + "/b" },
      { id: "c", spaceId: "work", url: origin + "/c" },
    ],
  });
}

function residentBytes(pid) {
  const bytes =
    process.platform === "win32"
      ? Number(execFileSync("powershell.exe", ["-NoProfile", "-Command", "(Get-Process -Id " + pid + ").WorkingSet64"]))
      : Number(execFileSync("ps", ["-p", String(pid), "-o", "rss="])) * 1024;
  assert(Number.isSafeInteger(bytes) && bytes > 0, "No browser process RSS");
  return bytes;
}

async function frames(app, url, scroll = false, start = Date.now()) {
  const page = await app.page((target) => target.url === url);
  try {
    let sample;
    for (const deadline = Date.now() + 5000; Date.now() < deadline; await sleep(20)) {
      try {
        sample = await page.eval(`document.hidden || !window.capture || location.href !== ${JSON.stringify(url)} ? null : capture(${start},${scroll})`);
        if (sample) break;
      } catch (error) {
        if (!error.message.includes("context was destroyed")) throw error;
      }
    }
    assert(sample, "Expected a visible local fixture at " + url);
    if (scroll) assert.equal(sample.offset, 48 * 32);
    return { first: sample.first, framesMs: sample.times.slice(1).map((t, i) => t - sample.times[i]) };
  } finally {
    page.close();
  }
}

const closingOrRestored = (block) => block.key.startsWith("t:") && block.key !== "t:a";

export async function traceTransition(ask, scenario, action) {
  await ask({ app: "windowParity", do: "trace" });
  await ask(action);
  // The shell can acknowledge the command before GPUI gets its first render.
  // Keep the whole trace and wait for presentation to finish before the next action.
  await sleep(350);
  for (const deadline = Date.now() + 3000; Date.now() < deadline; await sleep(50)) {
    const { frames } = await ask({ app: "windowParity" });
    const rendered = frames.filter((f) => f.window === "w1");
    if (scenario === "sidebar") {
      if (rendered.findLast((f) => Number.isFinite(f.dock))?.dock === 0) return rendered;
    } else {
      const row = rendered.findLast((f) => f.kind === "rows");
      if (!row) continue;
      const target = row.blocks.find(closingOrRestored);
      if (scenario === "close" ? !target || target.height === 0 : target?.alpha === 1) return rendered;
    }
  }
  assert.fail("GPUI did not finish rendering " + scenario);
}

// Measure GPUI's actual rendered slots and retained closing row, independently of page rAF.
async function transitions(ask) {
  const results = [];
  for (const [scenario, action] of [
    ["close", { run: "closeTab", args: { id: "b" } }],
    ["undo", { app: "menu", id: "reopenClosedTab" }],
  ]) {
    const rendered = await traceTransition(ask, scenario, action);
    const view = rendered.find((f) => Number.isFinite(f.dock));
    const rows = rendered.filter((f) => f.kind === "rows");
    const state = (await ask({ get: "windows" }))[0];
    assert.equal(state.tabs.length, scenario === "close" ? 1 : 2);
    assert(view && rows.length, "No GPUI row trace");
    const rowsStart = rows[0].at;
    const frames = rows.map(({ at, blocks, rows, listTop, scrollY }) => {
      const other = rows.find((row) => row.key === "t:a");
      const target = blocks.find(closingOrRestored);
      const y = listTop + scrollY + other.y;
      const previous = blocks.find((block) => block.key === "t:a");
      const top = y + other.height + previous.gap + (target?.lead ?? 0);
      return {
        ms: (at - rowsStart) * 1000,
        x: view.sidebarWidth / 2,
        y: top + (target?.height ?? 0) / 2,
        opacity: target?.alpha ?? 0,
        neighbors: [y + other.height / 2],
        barY: listTop,
        clipped: !!target && (top < listTop || top + target.height > view.viewport[1]),
      };
    });
    results.push({ scenario, reducedMotion: view.reduced, frames });
  }
  const dock = (await traceTransition(ask, "sidebar", { run: "toggleSidebar" })).filter((frame) => Number.isFinite(frame.dock));
  assert(dock.length, "No desktop sidebar renders");
  results.push({
    scenario: "sidebar",
    reducedMotion: dock[0].reduced,
    direction: -1,
    frames: dock.map(({ at, slot }) => ({ ms: (at - dock[0].at) * 1000, x: slot })),
  });
  return results;
}

// Keep the batch stalled until the selected tab starts. A timeout cannot rescue a failed promotion.
async function stress(ask) {
  const requests = new Set();
  const pending = [];
  let hold = true;
  const server = createServer((req, res) => {
    if (!/^\/[0-7]$/.test(req.url)) return res.writeHead(404).end();
    requests.add(req.url);
    if (hold && req.url !== "/7") pending.push(res);
    else res.end(fixture);
  });
  await new Promise((done, fail) => server.once("error", fail).listen(0, "127.0.0.1", done));
  const wait = async (predicate) => {
    for (const deadline = Date.now() + 5000; !predicate() && Date.now() < deadline;) await sleep(20);
    assert(predicate(), "Timed out waiting for the batch. Started " + [...requests].join(", "));
  };
  try {
    const ids = [];
    for (let i = 0; i < 8; i++) {
      const url = "http://127.0.0.1:" + server.address().port + "/" + i;
      ids.push(await ask({ run: "newTab", args: { url, background: true } }));
    }
    await wait(() => requests.size > 0);
    assert(requests.size <= 2 && !requests.has("/6") && !requests.has("/7"), "Batch exceeded the background budget");
    await ask({ run: "closeTab", args: { id: ids[6] } });
    await ask({ run: "activate", args: { id: ids[7] } });
    await wait(() => requests.has("/7"));
    assert.equal((await ask({ get: "windows" }))[0].shown, ids[7]);
    // Also count requests arriving while the foreground promotion was in flight.
    const admitted = requests.size - 1;
    assert(admitted <= 2, "Additional background loads started before a slot was released");
    hold = false;
    for (const response of pending) response.end(fixture);
    await wait(() => requests.size >= 7);
    assert(!requests.has("/6"), "Closed tab still fetched");
    console.error("Batch admitted", admitted, "background loads, promoted the last tab and skipped the closed tab");
  } finally {
    server.close();
    server.closeAllConnections();
  }
}

async function pass(appPath, origin, mode, run, device, checkBatch, count) {
  const data = mkdtempSync(join(tmpdir(), "bay-foreground-"));
  let app;
  try {
    const fixture = count ? uxSeed(origin, count) : seed(origin, mode);
    if (desktopHost) prepareDesktopDocuments(data, fixture);
    app = await launch(appPath, {
      data,
      session: fixture,
      js: "none",
      onboarded: true,
      ready: false,
      env: {
        BAY_DEV_RENDER_HIDDEN: "1",
        BAY_DOWNLOADS_DIR: join(data, "downloads"),
        BAY_DEV_CLIPBOARD: join(data, "clipboard"),
        BAY_CHROMIUM_SWITCHES: "--disable-backgrounding-occluded-windows --disable-features=MacWebContentsOcclusion --no-first-run --password-store=basic",
      },
    });
    const ask = (command) => gpuiRequest(data, command);
    if (count) return await measureUx({ app, ask, origin, count, frames, residentBytes }).then((rows) => rows.map((row) => ({ ...device, run, ...row })));
    const warmup = await frames(app, origin + "/a");
    const cadence = [...warmup.framesMs].sort((a, b) => a - b)[24];
    assert(cadence > 0 && cadence < 40, "Foreground frame clock unavailable");
    device.refreshHz ??= Math.round(1000 / cadence);
    assert(Math.abs(1000 / cadence - device.refreshHz) < 4, "Display frame rate changed between runs");
    const initial = await ask({ get: "session" });
    assert.deepEqual(initial.tabLists, { default: ["a", "b"], work: ["c"] });
    assert.equal(initial.windows[0].sidebarOpen, mode === "full");
    const seedPage = await app.page(origin + "/a");
    try {
      assert.equal(await seedPage.eval('document.cookie === "" && !localStorage.length'), true, "Browser storage leaked into the fixture");
      await seedPage.eval("document.cookie='test=1'; localStorage.setItem('test', '1')");
    } finally {
      seedPage.close();
    }
    const records = [];
    for (const phase of ["cold", "warm"]) {
      // Both passes start on a. The warm pass revisits the same URL, tab, and Space.
      for (const [scenario, path, command, args, tab] of [
        ["scroll", "a", null, null, "a"],
        ["load", "d", "navigate", { id: "a", url: origin + "/d" }, "a"],
        ["tabs", "b", "activate", { id: "b" }, "b"],
        ["spaces", "c", "switchSpace", { space: "work" }, "c"],
      ]) {
        const start = Date.now();
        if (command) await ask({ run: command, args });
        const { first, framesMs } = await frames(app, origin + "/" + path, scenario === "scroll", start);
        assert(first >= start - 100, scenario + " reused a stale frame");
        assert.equal((await ask({ get: "windows" }))[0].shown, tab);
        records.push({
          ...device,
          scenario,
          mode,
          phase,
          run,
          framesMs,
          latencyMs: Math.max(0, first - start),
          memoryKind: "browser-rss",
          memoryBytes: residentBytes(app.pid),
        });
      }
      await ask({ run: "switchSpace", args: { space: "default" } });
      await ask({ run: "activate", args: { id: "a" } });
      await ask({ run: "navigate", args: { id: "a", url: origin + "/a" } });
      await frames(app, origin + "/a");
    }
    if (mode === "full") for (const trace of await transitions(ask)) records.push({ ...device, run, ...trace });
    if (checkBatch) await stress(ask);
    return records;
  } finally {
    if (app) await app.quit({ graceful: false });
    rmSync(data, { recursive: true, force: true });
  }
}

async function main() {
  const { values } = parseArgs({
    options: {
      "ux-power": { type: "string" },
      stress: { type: "boolean" },
      app: { type: "string", default: "target/gpui/Bay GPUI.app" },
      runs: { type: "string", default: "3" },
    },
  });
  const appPath = realpathSync(resolve(values.app));
  if (desktopHost) checkedBuild(appPath, resolve(import.meta.dirname, "../../.."));
  else {
    const id = execFileSync("plutil", ["-extract", "CFBundleIdentifier", "raw", join(appPath, "Contents/Info.plist")], { encoding: "utf8" }).trim();
    assert.equal(id, "in.krishkalaria.bay.gpui", "Use the development GPUI bundle");
  }
  const runs = Number(values.runs);
  assert(Number.isSafeInteger(runs) && runs >= 1, "--runs must be a positive integer");
  const device = {
    platform: "desktop",
    device: [arch(), cpus()[0].model, Math.round(totalmem() / 1024 ** 2) + " MiB"].join(" "),
    os: platform() + " " + release(),
    build: createHash("sha256")
      .update(readFileSync(binaryOf(appPath)))
      .digest("hex")
      .slice(0, 16),
  };
  const server = createServer((req, res) => {
    if (!/^\/[abcd]$/.test(req.url.split("?")[0])) {
      res.writeHead(404).end();
      return;
    }
    res.writeHead(200, { "content-type": "text/html", "cache-control": "private, max-age=3600" }).end(fixture);
  });
  await new Promise((done, fail) => server.once("error", fail).listen(0, "127.0.0.1", done));
  try {
    const origin = "http://127.0.0.1:" + server.address().port;
    const power = values["ux-power"];
    if (power !== undefined) {
      assert(["plugged", "saver"].includes(power));
      for (let run = 1; run <= runs; run++)
        for (const count of [10, 100, 500]) {
          const records = await pass(appPath, origin, "full", run, { ...device, power }, false, count);
          for (const record of records) console.log(JSON.stringify(record));
        }
      return;
    }
    for (let run = 1; run <= runs; run++) {
      for (const mode of run % 2 ? ["minimal", "full"] : ["full", "minimal"]) {
        console.error("Foreground run", run, mode, device.build);
        const checkBatch = values.stress && mode === "full" && run === runs;
        const records = await pass(appPath, origin, mode, run, device, checkBatch);
        for (const record of records) console.log(JSON.stringify(record));
      }
    }
  } finally {
    server.close();
    server.closeAllConnections();
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
