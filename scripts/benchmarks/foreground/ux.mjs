// The driver uses synthetic profiles only. Power is supplied by the operator,
// since enabling the OS power saver would affect unrelated applications.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { session, sleep } from "../../lib/instance.mjs";

export function uxSeed(origin, count) {
  assert([10, 100, 500].includes(count));
  return session({
    spaces: ["Personal", "Work"],
    windows: [{ sidebarOpen: true }, { spaceId: "work", frame: [140, 140, 960, 640] }],
    settings: { restoreSession: true, launchTab: "lastTab", tabLayout: "sidebar", searchSuggestions: false },
    tabs: Array.from({ length: count }, (_, i) => ({
      id: "t" + i,
      title: "Harbor " + i,
      url: origin + "/a?tab=" + i,
      windowId: i === count - 1 ? "w2" : "w1",
      createdAt: Date.now(),
      lastActiveAt: Date.now(),
    })),
  });
}

export function summarize(samples) {
  assert(samples.length && samples.every((n) => Number.isFinite(n) && n >= 0));
  const sorted = [...samples].sort((a, b) => a - b);
  const percentile = (p) => sorted[Math.ceil(p * sorted.length) - 1];
  return { n: samples.length, medianMs: percentile(0.5), p95Ms: percentile(0.95), stalls250ms: samples.filter((n) => n >= 250).length };
}

async function until(name, read, ready) {
  for (let end = performance.now() + 5000; performance.now() < end; await sleep(10)) {
    const value = await read();
    if (ready(value)) return value;
  }
  throw new Error("Timed out waiting for " + name);
}

function cpu(pid) {
  if (process.platform === "win32")
    return Number(execFileSync("powershell.exe", ["-NoProfile", "-Command", "(Get-Process -Id " + pid + ").TotalProcessorTime.TotalMilliseconds"]));
  return (
    String(execFileSync("ps", ["-p", String(pid), "-o", "time="]))
      .trim()
      .split(/[:-]/)
      .reduce((n, v) => n * 60 + Number(v), 0) * 1000
  );
}

// Menu dispatch is queued. Observe the intended window before sending a
// single key, keeping the entire menu round trip inside the timing sample.
export async function typeFirstKey(ask) {
  await ask({ app: "menu", id: "newTab", window: "w1" });
  await until(
    "new tab panel",
    () => ask({ get: "ui" }),
    (ui) => ui.w1?.panel?.open && ui.w1.panel.mode === "newTab",
  );
  await ask({ app: "keys", keys: ["h"] });
}

export async function measureUx({ app, ask, origin, count, frames, residentBytes }) {
  const samples = {};
  const windows = () => ask({ get: "windows" });
  const start = await windows();
  assert.equal(start.length, 2);
  assert.equal(start.find((w) => w.id === "w1").tabs.length, count - 1);
  await frames(app, origin + "/a?tab=0");
  await ask({ app: "a11y", enabled: true });
  const tree = async () =>
    (await ask({ app: "a11y" })).windows.find((w) => Object.values(w.tree?.nodes ?? {}).some((node) => node.element_id === 'Name("t:t0")'))?.tree;
  const find = (t, id) => Object.values(t?.nodes ?? {}).find((n) => n.element_id === 'Name("' + id + '")');
  const first = await until("sidebar", tree, (t) => find(t, "sidebar-rows"));
  const size = first.frame.scale_factor;
  const { x, y, width, height } = find(first, "sidebar-rows").bounds;
  const wheel = (phase, dx) =>
    ask({ app: "windowParity", do: "targetPointer", event: "wheel", phase, dx, dy: 0, x: (x + width / 2) / size, y: (y + height / 2) / size, window: "w1" });
  const overlay = async () => {
    // The snapshot is captured after the command returns. Read the completed
    // sample separately so a prior window or iteration cannot satisfy the check.
    await ask({ app: "overlays", do: "snapshot", window: "w1" });
    return (await ask({ app: "overlays" })).snapshot?.window?.palette;
  };
  async function sample(name, work) {
    const before = cpu(app.pid);
    const at = performance.now();
    const measured = await work();
    const duration = performance.now() - at;
    const cpuMs = cpu(app.pid) - before;
    assert(Number.isFinite(cpuMs) && cpuMs >= 0);
    (samples[name] ??= []).push({ ms: measured ?? duration, cpuMs, rss: residentBytes(app.pid) });
  }
  async function activate(i) {
    const at = Date.now();
    await ask({ run: "activate", args: { id: "t" + i, window: "w1" } });
    const { first } = await frames(app, origin + "/a?tab=" + i, false, at);
    assert.equal((await windows()).find((w) => w.id === "w1").shown, "t" + i);
    return Math.max(0, first - at);
  }
  const page = (sleep = false) => ask({ app: "benchmarkTab", tab: "t2", sleep });
  await sample("restore", () => activate(2));
  await activate(0);
  for (let pass = 0; pass < 5; pass++) {
    assert.equal((await page()).awake, true);
    await sample("warm", () => activate(2));
    await activate(0);
    await page(true);
    await until("background page discard", page, (p) => !p.awake);
    await sample("wake", () => activate(2));
    await activate(0);
    for (const dir of [1, -1]) {
      await sample(dir === 1 ? "swipeOpen" : "swipeBack", async () => {
        await wheel("began", (dir * width * 0.4) / size);
        await wheel("changed", (dir * width * 0.4) / size);
        await wheel("ended", 0);
        await until(
          "swipe completion",
          () => ask({ app: "a11y" }),
          (r) =>
            r.windows.some((w) =>
              dir === 1 ? find(w.tree, "library-back") && !find(w.tree, "sidebar-rows") : find(w.tree, "t:t0") && !find(w.tree, "library-sidebar"),
            ),
        );
      });
    }
    await sample("firstKey", async () => {
      await typeFirstKey(ask);
      await until("first typed character", overlay, (p) => p?.open && p.typed === "h");
    });
    await sample("localSuggestions", async () => {
      await ask({ app: "keys", keys: ["a", "r"] });
      await until("matching suggestions", overlay, (p) => p?.typed === "har" && p.rows?.length > 0);
    });
    await ask({ app: "keys", keys: ["escape"] });
    await until("closed command bar", overlay, (p) => !p?.open);
  }
  return Object.entries(samples).map(([scenario, rows]) => ({
    scenario,
    count,
    windows: 2,
    ...summarize(rows.map((s) => s.ms)),
    maxBrowserRss: Math.max(...rows.map((s) => s.rss)),
    browserCpuMs: rows.reduce((n, s) => n + s.cpuMs, 0),
    samples: rows,
  }));
}
