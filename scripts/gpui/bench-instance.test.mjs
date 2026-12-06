import assert from "node:assert/strict";
import { test } from "node:test";
import { benchEnvironment, benchLaunchSpec, ownsProcess, validForeground } from "./bench-instance.mjs";

test("foreground launch removes inherited hidden mode and injected offscreen libraries", () => {
  const env = benchEnvironment(
    {
      PATH: "/bin",
      BAY_BACKGROUND: "1",
      BAY_DEV_RENDER_HIDDEN: "1",
      BAY_CHROMIUM_SWITCHES: "--disable-features=MacWebContentsOcclusion",
      DYLD_INSERT_LIBRARIES: "/old/offscreen.dylib",
      BAY_BENCH_LIBRARIES: "/old/offscreen.dylib",
      BAY_JS_LOCATION: "localhost:1",
      BAY_UPDATE_FEED_URL: "http://127.0.0.1:9/none.xml",
    },
    { BAY_DATA_DIR: "/private/tmp/bench" },
    { libraries: ["/private/tmp/probe.dylib"] },
  );

  for (const key of ["BAY_BACKGROUND", "BAY_DEV_RENDER_HIDDEN", "BAY_CHROMIUM_SWITCHES", "DYLD_INSERT_LIBRARIES", "BAY_JS_LOCATION", "BAY_UPDATE_FEED_URL"])
    assert.equal(key in env, false);
  assert.equal(env.BAY_BENCH_LIBRARIES, "/private/tmp/probe.dylib");
  assert.equal(env.BAY_BENCH_MODE, "foreground");
  assert.equal(env.PATH, "/bin");
  const launch = benchLaunchSpec("/repo/bench-start.sh", "/build/Bay.app/Contents/MacOS/Bay", "/private/tmp/bench", env, 7);
  assert.deepEqual(launch.args, ["/repo/bench-start.sh", "/build/Bay.app/Contents/MacOS/Bay"]);
  assert.equal(launch.options.env, env);
  assert.deepEqual(launch.options.stdio, ["ignore", 7, 7]);
});

test("background mode requires an explicit option", () => {
  const env = benchEnvironment({}, { BAY_DATA_DIR: "/tmp/bench" }, { background: true, libraries: ["/tmp/offscreen.dylib", "/tmp/probe.dylib"] });
  assert.equal(env.BAY_BACKGROUND, "1");
  assert.equal(env.BAY_DEV_RENDER_HIDDEN, "1");
  assert.equal(env.BAY_BENCH_MODE, "background");
  assert.match(env.BAY_CHROMIUM_SWITCHES, /MacWebContentsOcclusion/);
});

test("cleanup rejects reused pids and different binaries", () => {
  const expected = { binary: "/build/Bay.app/Contents/MacOS/Bay", started: "Sun Dec 6 12:00:00 2026" };
  assert.equal(ownsProcess({ started: expected.started, command: `${expected.binary} --arg` }, expected), true);
  assert.equal(ownsProcess({ started: "different", command: expected.binary }, expected), false);
  assert.equal(ownsProcess({ started: expected.started, command: "/Applications/Bay.app/Contents/MacOS/Bay" }, expected), false);
  assert.equal(ownsProcess(null, expected), false);
});

test("foreground evidence rejects another app, minimized, offscreen and non-normal windows", () => {
  const window = { visible: true, key: true, occlusionVisible: true, miniaturized: false, level: 0, alpha: 1, width: 1280, height: 800, onScreen: true };
  const evidence = { pid: 42, frontPid: 42, active: true, windows: [window] };
  assert.equal(validForeground(evidence, 42), true);
  assert.equal(validForeground({ ...evidence, frontPid: 99 }, 42), false);

  for (const patch of [{ miniaturized: true }, { level: -1 }, { onScreen: false }, { visible: false }, { key: false }, { occlusionVisible: false }])
    assert.equal(validForeground({ ...evidence, windows: [{ ...window, ...patch }] }, 42), false);
  assert.equal(validForeground({ ...evidence, windows: null }, 42), false);
  assert.equal(validForeground({ ...evidence, windows: undefined }, 42), false);
  assert.equal(validForeground({ ...evidence, windows: [null] }, 42), false);
});
