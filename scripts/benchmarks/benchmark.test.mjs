import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { bayEnvironment, prepareBaySession } from "./bay-adapter.mjs";
import { diaUsesSidebar, enableVerticalTabs, sidebarSession, usesVerticalTabs } from "./layout.mjs";
import { renderReport } from "./report.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const names = ["bay", "chrome", "dia", "helium", "ardia"];
const cell = (median, n = 5) => ({ median, min: median, max: median, n });
const row = (id, values) => ({
  id,
  label: id,
  unit: "ms",
  lowerIsBetter: true,
  browsers: Object.fromEntries(names.map((name, index) => [name, cell(values[index])])),
});
const fixture = (rows) => ({ sample: true, date: "synthetic", browsers: {}, rows });

test("benchmark options load the integrated scripts without launching a browser", () => {
  const result = spawnSync(process.execPath, [join(here, "browsers.mjs"), "options"], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /bay,chrome,dia,helium,ardia/);
});

test("Bay template restores the seed using PR 47's spaces and tab lists", () => {
  const session = {
    version: 2,
    settings: { custom: true },
    spaces: { work: { profileId: "profile-1" } },
    tabs: [
      { id: "blank", url: "", spaceId: "work", windowId: "w" },
      { id: "seed", url: "http://127.0.0.1:9462/?id=seed", spaceId: "work", windowId: "w" },
    ],
    tabLists: { "space:work": ["blank", "seed"] },
    windows: [{ id: "w", activeTabIds: { work: "blank" } }],
  };
  const result = prepareBaySession(session, { x: 40, y: 80, w: 1280, h: 800 }, 1000);
  assert.deepEqual(
    result.tabs.map((tab) => tab.id),
    ["seed"],
  );
  assert.deepEqual(result.tabLists, { "space:work": ["seed"] });
  assert.deepEqual(result.windows[0].frame, [40, 120, 1280, 800]);
  assert.equal(result.windows[0].activeTabIds.work, "seed");
  assert.equal(result.settings.launchTab, "lastTab");
  assert.equal(result.settings.restoreSession, true);
  assert.equal(result.settings.custom, true);
  assert.deepEqual(result.spaces, session.spaces);
  assert.equal(session.tabs.length, 2);
  assert.throws(() => prepareBaySession({ version: 2, tabs: [] }, {}, 1000), /painted seed/);
  const env = bayEnvironment("/scratch/home", 9461, "http://127.0.0.1:9462/appcast.xml");
  assert.equal(env.BAY_DATA_DIR, "/scratch/home/data");
  assert.equal(env.BAY_REMOTE_DEBUGGING_PORT, "9461");
  assert.equal(env.BAY_BACKGROUND, "1");
  assert.equal(env.BAY_UPDATE_FEED_URL, "http://127.0.0.1:9462/appcast.xml");
});

test("report preserves Bay losses, ties, missing data and escapes metadata", () => {
  const loss = row("newtab", [100, 10, 20, 30, 40]);
  loss.browsers.dia = { median: null, min: null, max: null, n: 0, note: "<missing>" };
  const tie = row("switch", [5, 5, 7, 8, 9]);
  const data = fixture([loss, tie]);
  data.machine = { chip: "<script>alert(1)</script>" };
  const html = renderReport(data);
  assert.match(html, /worse.*Google Chrome/);
  assert.match(html, /Bay ties Google Chrome/);
  assert.match(html, /Not measured/);
  assert.match(html, /&lt;script&gt;/);
  assert.doesNotMatch(html, /<script>/);
  assert.match(html, /Synthetic test data/);
  for (const name of ["Bay", "Google Chrome", "Dia", "Helium", "Ardia"]) assert.ok(html.includes(name));
  assert.throws(() => renderReport({ rows: [] }), /No measured rows/);
});

test("grouped report does not count absent Bay values as wins", () => {
  const missing = row("memory-1", [null, 10, 20, 30, 40]);
  missing.browsers.bay = { median: null, min: null, max: null, n: 0 };
  const loss = row("memory-10", [100, 10, 20, 30, 40]);
  const tie = row("memory-20", [10, 10, 20, 30, 40]);
  const html = renderReport(fixture([missing, loss, tie]));
  assert.match(html, /1<span> \/ 2<\/span>/);
  assert.doesNotMatch(html, /NaN|Infinity/);
});

test("report command aggregates synthetic samples without launching any browser", { skip: process.platform !== "darwin" }, () => {
  const temporary = mkdtempSync(join(tmpdir(), "bay-bench-test-"));
  try {
    const apps = join(temporary, "apps");
    const out = join(temporary, "out");
    const bin = join(temporary, "bin");
    const sentinel = join(temporary, "unexpected-launch");
    mkdirSync(bin);
    for (const tool of ["open", "swiftc", "osascript"]) {
      const file = join(bin, tool);
      writeFileSync(file, '#!/bin/sh\n: > "$BENCH_TEST_SENTINEL"\nexit 99\n');
      chmodSync(file, 0o755);
    }
    const bundles = ["Bay.app", "Google Chrome.app", "Dia.app", "Helium.app", "Ardia.app"];
    const samples = [];
    for (const [index, name] of names.entries()) {
      const contents = join(apps, name, bundles[index], "Contents");
      mkdirSync(contents, { recursive: true });
      writeFileSync(
        join(contents, "Info.plist"),
        '<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>Fake</string><key>CFBundleShortVersionString</key><string>1.0</string><key>CFBundleVersion</key><string>1</string><key>CFBundleIdentifier</key><string>test.fake</string></dict></plist>',
      );
      const template = join(out, "templates", name);
      mkdirSync(template, { recursive: true });
      writeFileSync(join(template, "template.json"), JSON.stringify({ browser: "Synthetic/1.2.3.4" }));
      for (const duration of [10, 20, 30, 40, 1000]) {
        samples.push({ browser: name, kind: "link", ok: true, firstPaint: duration + index });
        samples.push({ browser: name, kind: "restore", ok: true, window: duration, firstPaint: name === "dia" ? null : duration });
      }
      samples.push({ browser: name, kind: "link", ok: false, firstPaint: 99999 });
      samples.push({ browser: name, kind: "size", ok: true, download: name === "bay" ? null : 10000000, bundle: 20000000 });
    }
    writeFileSync(join(out, "samples.jsonl"), samples.map((sample) => JSON.stringify(sample)).join("\n") + "\n");
    const result = spawnSync(
      process.execPath,
      [
        join(here, "browsers.mjs"),
        "report",
        "--apps",
        apps,
        `--out=${join(temporary, "unused")}`,
        "--out",
        out,
        `--json=${join(temporary, "unused.json")}`,
        "--json",
        join(out, "bench.json"),
      ],
      {
        encoding: "utf8",
        env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, BENCH_TEST_SENTINEL: sentinel },
      },
    );
    assert.equal(result.status, 0, result.stderr);
    const json = JSON.parse(readFileSync(join(out, "bench.json"), "utf8"));
    assert.equal(json.rows.find((entry) => entry.id === "launch-link").browsers.bay.median, 30);
    assert.equal(json.rows.find((entry) => entry.id === "launch-link").browsers.bay.n, 5);
    assert.equal(json.rows.find((entry) => entry.id === "launch-restore").browsers.dia.median, null);
    assert.equal(json.method, "scripts/benchmarks/README.md");
    assert.equal(json.source, "https://github.com/ardia-browser/ardia");
    assert.ok(existsSync(join(out, "results.md")));
    assert.match(readFileSync(join(out, "results.md"), "utf8"), /\| Download \(DMG\) \| – \| 10 MB/);
    assert.ok(existsSync(join(out, "report.html")));
    assert.equal(existsSync(sentinel), false, "report attempted to launch an app or compile a probe");
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
});

test("every browser is set to sidebar tabs", () => {
  const dir = mkdtempSync(join(tmpdir(), "bay-layout-"));
  try {
    const prefs = join(dir, "udd/Default/Preferences");
    assert.equal(usesVerticalTabs(prefs), false);
    enableVerticalTabs(prefs);
    assert.equal(usesVerticalTabs(prefs), true);
    writeFileSync(prefs, JSON.stringify({ keep: 1, vertical_tabs: { collapsed_state: true, uncollapsed_width: 240 } }));
    enableVerticalTabs(prefs);
    assert.deepEqual(JSON.parse(readFileSync(prefs, "utf8")), { keep: 1, vertical_tabs: { collapsed_state: false, uncollapsed_width: 240, enabled: true } });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }

  const session = sidebarSession({ settings: { tabLayout: "top", keep: true }, windows: [{ id: "a", tabLayout: "top", sidebarOpen: false }, { id: "b" }] });
  assert.deepEqual(session.settings, { tabLayout: "sidebar", keep: true });
  assert.deepEqual(session.windows, [{ id: "a", sidebarOpen: true }, { id: "b" }]);

  const dia = (styles) => JSON.stringify({ windows: styles.map((tabLayoutStyle) => ({ tabLayoutStyle })) });
  assert.equal(diaUsesSidebar(dia([{ sidebar: {} }])), true);
  assert.equal(diaUsesSidebar(dia([{ sidebar: {} }, { topOfWindow: {} }])), false);
  assert.equal(diaUsesSidebar(dia([])), false);
  assert.equal(diaUsesSidebar(""), false);
});
