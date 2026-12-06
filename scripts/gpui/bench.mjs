#!/usr/bin/env node
// Interleaved GPUI/RN measurements. Foreground is the default; --background is a separate diagnostic mode.
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { attach, binaryOf, devtools, freePort, isAlive, processInfo, session, sleep } from "../lib/instance.mjs";
import { benchEnvironment, benchLaunchSpec, ownsProcess, validForeground } from "./bench-instance.mjs";
import { delta, memory, stats } from "./bench-metrics.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const target = join(root, "packages/rust/target");
const fixtureTime = Date.now() - 60000;

const { values: opt } = parseArgs({
  options: {
    gpui: {
      type: "string",
      default:
        process.platform === "darwin"
          ? join(target, "gpui-release/Bay GPUI.app")
          : join(root, process.platform === "win32" ? "dist/windows-app" : "dist/linux-app"),
    },
    rn: {
      type: "string",
      default: join(
        root,
        process.platform === "darwin"
          ? "apps/browser/build-ref/Build/Products/Release/Bay.app"
          : process.platform === "win32"
            ? "dist/windows-webui-app"
            : "dist/linux-webui-app",
      ),
    },
    webui: { type: "string" },
    runs: { type: "string", default: "3" },
    tabs: { type: "string", default: "500" },
    "live-tabs": { type: "string", default: "30" },
    switches: { type: "string", default: "12" },
    idle: { type: "string", default: "30" },
    settle: { type: "string", default: "15" },
    paragraphs: { type: "string", default: "300" },
    "max-swap-gb": { type: "string", default: "10" },
    out: { type: "string" },
    "rn-debug": { type: "boolean", default: false },
    "metro-port": { type: "string", default: "8091" },
    background: { type: "boolean", default: false },
    help: { type: "boolean", short: "h" },
  },
});

if (opt.help) {
  console.log(`node scripts/gpui/bench.mjs [--gpui <app>] [--rn <app>] [--runs 3] [--tabs 500] [--live-tabs 30]
  [--switches 12] [--idle 30] [--settle 15] [--paragraphs 300] [--max-swap-gb 10] [--out <new-directory>]
  [--rn-debug --metro-port 8091] [--background]
Windows/Linux: --gpui <staged-gpui-dir> --webui <staged-webui-dir>. Uses native RSS/working sets and CPU; gates remain unverified.
Build GPUI first: scripts/gpui/build-app.sh --release --out packages/rust/target/gpui-release
Quick run: --runs 1 --tabs 40 --live-tabs 3 --switches 3 --idle 2 --settle 1 --paragraphs 10
Runs activate each measured scratch app in turn and reject focus loss. --background keeps the old offscreen diagnostic.
Defaults test 500 saved tabs and warm 30. Use --live-tabs 500 to request 500 live pages, subject to memory guards.
Fresh process/profile launches preserve OS caches. First-frame markers and per-engine UI timing proxies differ.
JSON and Markdown land in packages/rust/target/bench/<timestamp>. No installed app, real profile or release is used.`);
  process.exit(0);
}

function number(key, min, max) {
  const value = Number(opt[key]);

  if (!Number.isFinite(value) || value < min || value > max || !Number.isInteger(value)) throw new Error(`--${key} must be an integer ${min}..${max}`);

  return value;
}

opt.gpui = resolve(opt.gpui);

opt.rn = resolve(opt.webui ?? opt.rn);

const config = {
  mode: opt.background ? "background" : "foreground",
  runs: number("runs", 1, 50),
  tabs: number("tabs", 2, 5000),
  liveTabs: number("live-tabs", 1, 5000),
  switches: number("switches", 1, 100),
  idleSeconds: number("idle", 1, 600),
  settleSeconds: number("settle", 0, 120),
  paragraphs: number("paragraphs", 1, 1200),
  maxSwapGb: number("max-swap-gb", 1, 64),
};

const out = resolve(opt.out ?? join(target, "bench", new Date().toISOString().replaceAll(":", "-")));
let tools;
let dataRoot;
const lock = join(target, "p5-build.lock");
const log = (...args) => console.error("[gpui bench]", ...args);

const readJson = (path, fallback = null) => {
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch {
    return fallback;
  }
};

const lines = (path) => {
  try {
    return readFileSync(path, "utf8")
      .trim()
      .split("\n")
      .filter(Boolean)
      .flatMap((l) => {
        try {
          return [JSON.parse(l)];
        } catch {
          return [];
        }
      });
  } catch {
    return [];
  }
};

const command = (bin, args) => execFileSync(bin, args, { encoding: "utf8", timeout: 120000, maxBuffer: 16 << 20 }).trim();

function buildTool(name, source, args) {
  const binary = join(tools, name);

  if (!existsSync(binary) || statSync(source).mtimeMs > statSync(binary).mtimeMs) {
    command(args[0], [...args.slice(1), source, "-o", binary]);

    if (name.endsWith(".dylib")) command("codesign", ["--force", "--sign", "-", binary]);
  }

  return binary;
}

function system() {
  const swap = command("sysctl", ["-n", "vm.swapusage"]).match(/used = ([\d.]+)M/)?.[1];

  return {
    swapGb: swap == null ? null : Number(swap) / 1024,
    pressure: Number(command("sysctl", ["-n", "kern.memorystatus_vm_pressure_level"])),
    battery: command("pmset", ["-g", "batt"]),
  };
}

function guardMemory() {
  const now = system();

  if (now.swapGb > config.maxSwapGb || now.pressure === 4) throw new Error(`memory guard stopped the run: ${JSON.stringify(now)}`);
  const battery = now.battery.match(/(\d+)%/)?.[1];

  if (now.battery.includes("'Battery Power'") && battery != null && Number(battery) < 25) throw new Error("battery below 25%; connect power before measuring");

  return now;
}

function tree(pid) {
  const rows = command("ps", ["-axo", "pid=,ppid=,command="])
    .split("\n")
    .flatMap((line) => {
      const m = line.trim().match(/^(\d+)\s+(\d+)\s+(.*)$/);

      return m ? [{ pid: Number(m[1]), ppid: Number(m[2]), command: m[3] }] : [];
    });

  const found = rows.filter((p) => p.pid === pid);

  for (let i = 0; i < found.length; i++) found.push(...rows.filter((p) => p.ppid === found[i].pid));

  return found;
}

function usage(pid, probe) {
  const processes = tree(pid);

  if (!processes.length) throw new Error(`benchmark process ${pid} exited`);

  return command(probe, ["rusage", ...processes.map((p) => String(p.pid))])
    .split("\n")
    .filter(Boolean)
    .map((line) => ({ ...JSON.parse(line), kind: processes.find((p) => p.pid === JSON.parse(line).pid)?.command.match(/--type=(\S+)/)?.[1] ?? "browser" }));
}

function helperInjection(rows, rootPid) {
  const helpers = rows.filter((row) => row.pid !== rootPid);

  if (!helpers.length) return [];

  // Inspect only our descendants and retain booleans, never their environment contents.
  return command("ps", ["eww", "-p", helpers.map((row) => row.pid).join(","), "-o", "pid=", "-o", "command="])
    .split("\n")
    .flatMap((line) => {
      const match = line.match(/^\s*(\d+)\s+(.*)$/);

      return match ? [{ pid: Number(match[1]), dyldInjection: /(?:^|\s)DYLD_INSERT_LIBRARIES=\S+/.test(match[2]) }] : [];
    });
}

async function until(fn, description, timeout = 30000) {
  const end = Date.now() + timeout;

  while (Date.now() < end) {
    const value = await fn();

    if (value) return value;
    await sleep(20);
  }

  throw new Error(`timed out waiting for ${description}`);
}

function assertBackground(pid) {
  const front = command("lsappinfo", ["front"]);
  const info = command("lsappinfo", ["info", "-only", "pid", front]);

  if (new RegExp(`\\b${pid}\\b`).test(info)) throw new Error(`SAFETY: benchmark instance ${pid} became frontmost`);
}

function fixture(count, origin) {
  const saved = session({
    tabs: Array.from({ length: count }, (_, i) => ({
      id: `bench-${i}`,
      url: `${origin}/page/${i}`,
      title: `Benchmark tab ${i}`,
      createdAt: fixtureTime,
      lastActiveAt: fixtureTime,
      unloaded: i > 0,
      muted: true,
    })),
    settings: {
      restoreSession: true,
      launchTab: "lastTab",
      searchSuggestions: false,
      tidyTabs: false,
      previewFolders: false,
      warnBeforeQuitting: false,
      warnBeforeClosingWindow: false,
      littleBayShortcut: null,
      littleBayMenuBarItem: false,
      tabLayout: "sidebar",
      appearance: "light",
      windowMaterial: "solid",
      defaultEngine: "chromium",
      engineMode: "chromium",
    },
  });

  saved.tabLists = { default: saved.tabs.map((t) => t.id) };

  return saved;
}

async function start(side, data, count, origin, libraries) {
  mkdirSync(data, { recursive: true });
  const saved = fixture(count, origin);
  writeFileSync(join(data, "session.json"), JSON.stringify(saved));
  writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  writeFileSync(join(data, "perf-probe"), "");
  const port = await freePort();

  const env = benchEnvironment(
    process.env,
    {
      BAY_DATA_DIR: data,
      BAY_DEV_CLIPBOARD: join(data, "clipboard.log"),
      BAY_DOWNLOADS_DIR: join(data, "downloads"),
      BAY_REMOTE_DEBUGGING_PORT: String(port),
      BAY_BENCH_EXECUTABLE: binaryOf(side === "rn" ? opt.rn : opt.gpui),
    },
    { background: opt.background, libraries },
  );

  if (side === "rn" && opt["rn-debug"]) env.BAY_JS_LOCATION = `localhost:${opt["metro-port"]}`;

  const binary = binaryOf(side === "rn" ? opt.rn : opt.gpui);
  const output = openSync(join(data, "app.out.log"), "a");
  const spec = benchLaunchSpec(join(here, "bench-start.sh"), binary, data, env, output);
  const launchedAt = Date.now();
  const child = spawn(spec.command, spec.args, spec.options);
  closeSync(output);
  let launchError;
  child.on("error", (error) => {
    launchError = error;
  });

  const started = (
    await until(() => {
      if (launchError) throw launchError;

      return processInfo(child.pid);
    }, "benchmark process identity")
  ).started;

  const owned = () => ownsProcess(processInfo(child.pid), { binary, started });

  const instance = {
    pid: child.pid,
    port,
    data,
    launchedAt,
    async stop() {
      if (!launchError && isAlive(child.pid) && owned()) {
        await nativeRequest(instance, { disarm: true }, 1000).catch(() => {});

        if (owned()) child.kill("SIGTERM");
      }

      await until(() => launchError || !isAlive(child.pid), "benchmark process exit", 10000).catch(() => {
        if (owned()) child.kill("SIGKILL");
      });
    },
    async eval(commandBody) {
      if (launchError) throw launchError;

      if (!isAlive(child.pid)) throw new Error(`benchmark app exited: ${join(data, "app.out.log")}`);
      let id;
      let sentAt;

      const send = () => {
        id = `bench-${process.pid}-${Date.now()}-${Math.random()}`;
        sentAt = Date.now();
        writeFileSync(join(data, "dev-eval.js"), `// ${id}\n${JSON.stringify(commandBody)}\n`);
      };

      send();

      const answer = await until(() => {
        if (launchError) throw launchError;

        if (!isAlive(child.pid)) throw new Error(`benchmark app exited: ${join(data, "app.out.log")}`);
        const reply = readJson(join(data, "dev-eval-result.json"));

        if (reply?.id === id) return reply;

        // A request present before Harness::new is stale. Only read commands retry.
        if (commandBody.get && Date.now() - sentAt > 1000) send();

        return null;
      }, "GPUI dev harness");

      if (answer.error || answer.result?.error) throw new Error(answer.error ?? answer.result.error);

      return answer.result;
    },
  };

  if (side === "rn") {
    writeFileSync(
      join(data, "instance.json"),
      JSON.stringify({
        app: opt.rn,
        binary,
        data,
        port,
        pid: child.pid,
        started,
        log: join(data, "app.out.log"),
        launchedAt,
        js: { mode: "none" },
        meta: { benchmark: true, mode: config.mode },
      }),
    );
    const app = attach(data);
    instance.eval = (code) => app.eval(code, { timeout: 30000 });
    instance.ready = () => app.ready({ timeout: 60000 });
  }

  try {
    if (opt.background) assertBackground(instance.pid);
    await until(() => existsSync(join(data, "bench-requests/request.json")), "injected native probe");

    if (side === "rn") {
      await instance.ready();
      await instance.eval(readFileSync(join(here, "bench-rn.js"), "utf8"));
    } else {
      await instance.eval({ get: "windows" });
    }

    if (!opt.background) {
      await nativeRequest(instance, { activate: true, evidence: true });
      await until(async () => validForeground((await nativeRequest(instance, { evidence: true })).state, instance.pid), "measured app foreground", 15000);
    }

    instance.evidence = [];
    await nativeRequest(instance, { arm: true, evidence: true });
    await checkpoint(instance, "ready");

    return instance;
  } catch (error) {
    await instance.stop();
    throw error;
  }
}

async function activate(app, side, id) {
  return app.eval(side === "rn" ? `nn.store.getState().activate(${JSON.stringify(id)}); return true;` : { run: "activate", args: { id } });
}

async function measured(app, side, action, extra) {
  if (side === "rn") return app.eval(`return globalThis.bayGpuiBench.${action}(${JSON.stringify(extra)});`);
  const token = `${action}-${Date.now()}-${Math.random()}`;
  await app.eval({ app: "bench", do: action, token, ...(action === "switch" ? { tab: extra } : extra) });

  return until(
    () => {
      const result = lines(join(app.data, "bench-gpui.jsonl")).find((r) => r.token === token);

      if (result?.error) throw new Error(result.error);

      return result;
    },
    `${action} frame submission`,
    10000,
  );
}

async function nativeRequest(app, request = {}, timeout = 30000) {
  const token = `native-${Date.now()}-${Math.random()}`;
  const directory = join(app.data, "bench-requests");
  writeFileSync(join(directory, "request.next"), JSON.stringify({ token, ...request }));
  renameSync(join(directory, "request.next"), join(directory, "request.json"));

  return until(
    () => {
      if (!isAlive(app.pid)) throw new Error("app exited during native probe");

      return lines(join(app.data, "bench-native.jsonl")).find((r) => r.token === token);
    },
    "native probe reply",
    timeout,
  );
}

async function checkpoint(app, phase) {
  const reply = await nativeRequest(app, { evidence: true });
  const evidence = { phase, ...reply.state };
  app.evidence.push(evidence);

  if (opt.background) assertBackground(app.pid);
  else if (!validForeground(evidence, app.pid)) throw new Error(`invalid foreground/window state during ${phase}: ${JSON.stringify(evidence)}`);
  const invalid = lines(join(app.data, "bench-native.jsonl")).find((r) => r.kind === "invalid" || r.kind === "safety");

  if (invalid) throw new Error(`${invalid.error} during ${phase}`);

  return evidence;
}

async function pings(app, count = 10) {
  const values = [];

  for (let i = 0; i < count; i++) {
    values.push((await nativeRequest(app)).queueMs);
    await sleep(50);
  }

  return values;
}

async function frameCheck(app, activeIndex) {
  const targets = await (await fetch(`http://127.0.0.1:${app.port}/json/list`)).json();
  const target = targets.find((t) => t.type === "page" && t.url.endsWith(`/page/${activeIndex}`));

  if (!target) return { error: "no local page target" };
  const page = await devtools(target);

  try {
    const viewport = await page.eval("({width:innerWidth,height:innerHeight,visible:!document.hidden})");
    await page.eval(
      "window.__benchFrames = []; window.__benchGo = true; requestAnimationFrame(function f(t) { if (window.__benchGo) { window.__benchFrames.push(t); requestAnimationFrame(f); } });",
    );
    await page.send("Input.synthesizeScrollGesture", {
      x: Math.floor(viewport.width / 2),
      y: Math.floor(viewport.height / 2),
      yDistance: -500,
      speed: 500,
      gestureSourceType: "mouse",
    });
    await sleep(500);

    return { viewport, frameIntervalsMs: await page.eval("window.__benchGo = false; window.__benchFrames.slice(1).map((t,i) => t-window.__benchFrames[i])") };
  } catch (error) {
    return { error: error.message };
  } finally {
    page.close();
  }
}

async function measure(side, round, count, origin, libraries, probe) {
  guardMemory();
  const data = join(dataRoot, `${round}-${side}-${count}`);
  log(`round ${round + 1}: ${side}, ${count} saved tabs`);
  const app = await start(side, data, count, origin, libraries);

  try {
    const mark = lines(join(data, side === "rn" ? "bench-native.jsonl" : "bench-gpui.jsonl")).find(
      (r) => r.kind === (side === "rn" ? "firstCommitted" : "firstSubmitted"),
    );

    const result = {
      side,
      round,
      tabs: count,
      data,
      pid: app.pid,
      startupProxyMs: mark ? mark.at - app.launchedAt : null,
      startupMarker: side === "rn" ? "RCT first-content CA transaction commit" : "GPUI first drawn-frame platform submission",
      launchedAt: app.launchedAt,
    };

    const warm = Math.min(count, config.liveTabs);

    for (let i = 0; i < warm; i++) {
      guardMemory();
      await activate(app, side, `bench-${i}`);
      await sleep(100);
    }

    await sleep(config.settleSeconds * 1000);
    result.requestedLiveTabs = warm;
    result.system = system();
    await checkpoint(app, "settled-memory");
    result.memory = memory(usage(app.pid, probe), app.pid);
    result.helperInjection = helperInjection(result.memory.raw, app.pid);
    const installed = lines(join(data, "bench-native.jsonl")).filter((row) => row.kind === "installed" || row.kind === "unexpectedHelperInjection");
    result.probeInstallation = installed;

    if (
      installed.length !== 1 ||
      installed[0].pid !== app.pid ||
      installed[0].injectionCleared !== true ||
      result.helperInjection.some((helper) => helper.dyldInjection)
    )
      throw new Error("benchmark probe leaked into a helper process");

    if (
      !opt.background &&
      (installed[0].backgroundEnvPresent || installed[0].renderHiddenEnvPresent || installed[0].offscreenInjected || installed[0].chromiumSwitches)
    )
      throw new Error("foreground benchmark inherited a background rendering override");
    result.pageTargets = (await (await fetch(`http://127.0.0.1:${app.port}/json/list`)).json())
      .filter((t) => t.type === "page" && t.url.startsWith(origin))
      .map((t) => ({ id: t.id, url: t.url }));
    result.engine = await (await fetch(`http://127.0.0.1:${app.port}/json/version`)).json();
    result.mainQueueMs = await pings(app);
    result.switch = [];

    [result.mainQueueDuringSwitchMs] = await Promise.all([
      pings(app),
      (async () => {
        for (let i = 0; i < config.switches && warm > 1; i++) result.switch.push(await measured(app, side, "switch", `bench-${(i + 1) % warm}`));
      })(),
    ]);
    await checkpoint(app, "switch-complete");
    result.pageFrames = await frameCheck(app, warm > 1 ? config.switches % warm : 0);

    if (count > 1) {
      if (side === "rn") await app.eval("return globalThis.bayGpuiBench.open();");
      else {
        await app.eval({ run: "openPanel", args: { windowId: "w1", text: "" } });
        await sleep(300);
      }

      result.typing = [];
      const query = "baybenchmark";

      for (let i = 0; i < query.length; i++)
        result.typing.push(await measured(app, side, "type", side === "rn" ? query.slice(0, i + 1) : { key: query[i], expectedText: query.slice(0, i + 1) }));

      if (side === "gpui") {
        const typed = result.typing.at(-1)?.typed;

        if (typed !== query) throw new Error(`GPUI address bar contains ${JSON.stringify(typed)}, expected ${JSON.stringify(query)}`);
        result.typed = typed;
      }

      await app.eval(side === "rn" ? "nn.store.getState().closePanel('w1'); return true;" : { run: "closePanel", args: { windowId: "w1" } });
    }

    if (side === "rn") result.status = await app.eval("return globalThis.bayGpuiBench.status();");
    else {
      result.status = await app.eval({ get: "windows" });
      result.drawMs = (await app.eval({ app: "bench", do: "read" })).drawMs;
    }

    const observedTabs = side === "rn" ? result.status.tabs : result.status.reduce((total, window) => total + window.tabs.length, 0);

    if (observedTabs !== count) throw new Error(`fixture requested ${count} tabs, app reports ${observedTabs}`);

    await sleep(500);
    await checkpoint(app, "idle-start");
    const before = usage(app.pid, probe);
    const at = performance.now();
    await sleep(config.idleSeconds * 1000);
    const after = usage(app.pid, probe);
    result.idle = delta(before, after, (performance.now() - at) / 1000);
    result.idleRaw = { before, after };
    result.memoryAfterIdle = memory(after, app.pid);
    await checkpoint(app, "idle-end");
    result.foregroundEvidence = app.evidence;
    result.activationEvents = lines(join(data, "bench-native.jsonl")).filter((row) => ["activation", "invalid", "safety"].includes(row.kind));
    result.mode = config.mode;
    result.sampleValid = true;
    const safety = lines(join(data, "bench-native.jsonl")).find((r) => r.kind === "safety");

    if (safety) throw new Error(safety.error);

    return result;
  } finally {
    await app.stop();
  }
}

function report(results) {
  const rows = [];

  const add = (name, tabs, unit, select) => {
    const read = (side) => stats(results.filter((r) => r.side === side && r.tabs === tabs).flatMap(select));
    rows.push({ name, tabs, unit, rn: read("rn"), gpui: read("gpui"), gate: "unverified" });
  };

  for (const count of new Set([1, 30, config.tabs])) {
    add("fresh-process startup proxy", count, "ms", (r) => [r.startupProxyMs]);
    add("browser footprint", count, "MiB", (r) => [r.memory.browserMb]);
    add("process tree footprint", count, "MiB", (r) => [r.memory.treeMb]);
    add("native main-queue ping", count, "ms", (r) => r.mainQueueMs);
    add("native main-queue ping while switching", count, "ms", (r) => r.mainQueueDuringSwitchMs);
    add("switch synchronous operation", count, "ms", (r) => r.switch.map((s) => s.operationMs));
    add("typing synchronous operation", count, "ms", (r) => (r.typing ?? []).map((s) => s.operationMs));
    add("switch to GPUI platform submission", count, "ms", (r) => r.switch.map((s) => s.submittedMs));
    add("switch to RN two JS rAFs", count, "ms", (r) => r.switch.map((s) => s.twoRafMs));
    add("typing to GPUI platform submission", count, "ms", (r) => (r.typing ?? []).map((s) => s.submittedMs));
    add("typing to RN two JS rAFs", count, "ms", (r) => (r.typing ?? []).map((s) => s.twoRafMs));
    add("local page scroll frame interval", count, "ms", (r) => r.pageFrames.frameIntervalsMs ?? []);
    add("observed local page targets", count, "count", (r) => [r.pageTargets.length]);
    add("idle tree CPU", count, "%", (r) => [r.idle.cpuPercent]);
    add("idle tree package wakeups", count, "/s", (r) => [r.idle.idleWakeupsPerSecond]);
    add("idle tree interrupt wakeups", count, "/s", (r) => [r.idle.interruptWakeupsPerSecond]);
  }

  const caveats = [
    opt.background
      ? "Background diagnostic with hidden offscreen windows and forced hidden rendering. It does not establish normal foreground performance."
      : "Foreground run with one measured scratch app active at a time. Each phase verifies the frontmost PID and own key, visibly unoccluded, non-minimized, normal-level window on screen; focus loss invalidates the sample. Fresh processes/profiles preserve OS caches.",
    "GPUI UI timing ends at platform frame submission; RN UI timing ends after two JS requestAnimationFrame callbacks. These are different proxies, retained separately in raw samples and never compared as a gate verdict.",
    "Synchronous switching and typing time omit later rendering. GPUI dispatches a keystroke; RN uses its existing text-change driver. The paths have different boundaries.",
    `Heavy-session fixture has ${config.tabs} saved tabs and requests ${Math.min(config.tabs, config.liveTabs)} live pages. Warming is requested by activation; actual live page counts and lifecycle differences must be checked in raw status/targets.`,
    "Main-queue pings share the same injected probe in both builds. Its watcher observes only the benchmark request subdirectory, which receives no requests during idle; no ping timer runs. GPUI's core/harness tick remains at 50 ms, RN Release harness polling at 250 ms; opt-in frame bookkeeping stays enabled. Short idle windows can include startup work.",
    "Wakeup and CPU counters cover PIDs present at both ends. Started/exited processes are flagged. Physical footprint sums are process accounting, not unique physical system memory or direct power readings.",
    "Frame submission/CA commit and JS rAF timings remain proxies rather than measured display presentation. Stable still requires the full 500-live-tab workload and display/typing, energy, VoiceOver, data/update and parity acceptance.",
    ...(opt["rn-debug"]
      ? ["RN uses a Debug build with live Metro JS. This run is a functionality check and cannot establish a release performance comparison."]
      : []),
  ];

  const fixed = (n) => (Number.isFinite(n) ? n.toFixed(2) : "missing");
  const markdown = `# GPUI / React Native benchmark\n\n${new Date().toISOString()}\n\n${config.mode === "foreground" ? "Foreground run. " : "Background diagnostic. "}All performance gate verdicts remain unverified.\n\n| Saved tabs | Measure | Unit | RN median | GPUI median |\n| --- | --- | --- | --- | --- |\n${rows.map((r) => `| ${r.tabs} | ${r.name} | ${r.unit} | ${fixed(r.rn.p50)} | ${fixed(r.gpui.p50)} |`).join("\n")}\n\n${caveats.map((c) => `- ${c}`).join("\n")}\n`;

  return { rows, caveats, markdown };
}

if (process.platform !== "darwin") {
  const { desktopBench } = await import("./desktop-bench.mjs");
  await desktopBench({ root, target, out, opt, config });
  process.exit(0);
}

for (const app of [opt.gpui, opt.rn]) {
  const path = realpathSync(app);

  if (/^(\/Applications\/|\/System\/|\/Users\/[^/]+\/Applications\/)/.test(path)) throw new Error("pass local build bundles, never installed apps");
}

if (existsSync(out)) throw new Error(`results folder already exists: ${out}`);

mkdirSync(out, { recursive: true });

tools = mkdtempSync(join("/private/tmp", "bay-gpui-bench-tools-"));

dataRoot = mkdtempSync(join("/private/tmp", "bay-gpui-bench-data-"));

try {
  mkdirSync(lock);
} catch {
  throw new Error(`another Phase 5 build or benchmark owns ${lock}; wait for it to finish`);
}

writeFileSync(join(lock, "owner"), `bench ${process.pid}\n`);

const samples = [];
let server;

try {
  guardMemory();
  const clang = ["clang", "-dynamiclib", "-fobjc-arc", "-framework", "AppKit", "-framework", "QuartzCore"];

  const libraries = [
    ...(opt.background ? [buildTool("bench-offscreen.dylib", join(here, "bench-offscreen.m"), clang)] : []),
    buildTool("bench-probe.dylib", join(here, "bench-probe.m"), clang),
  ];

  const probe = buildTool("nnperf", join(root, "apps/browser/scripts/perf/nnperf.swift"), ["swiftc", "-O"]);
  const pageText = "browser benchmark deterministic local paragraph ".repeat(30);
  server = createServer((req, res) => {
    res.setHeader("Content-Type", "text/html; charset=utf-8");
    res.end(
      `<!doctype html><meta charset=utf-8><title>Benchmark ${req.url}</title><style>body{font:17px/1.6 Georgia;max-width:980px;margin:auto;padding:32px 48px;background:#fbfaf7;color:#222}h1{font-size:44px}</style><h1>Local benchmark page</h1>${Array.from({ length: config.paragraphs }, (_, i) => `<p>${i} ${pageText}</p>`).join("")}`,
    );
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const plist = (app) => command("plutil", ["-convert", "json", "-o", "-", join(app, "Contents/Info.plist")]);

  const describe = (app, side) => {
    const info = JSON.parse(plist(app));
    const hash = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");
    const executable = join(app, "Contents/MacOS", info.CFBundleExecutable);
    const binarySha256 = hash(executable);
    const uuidOf = (path) => command("dwarfdump", ["--uuid", path]).match(/UUID: ([\w-]+)/)?.[1];
    const uuid = uuidOf(executable);

    const rustProfile = ["app", "debug"].find((profile) => {
      const binary = join(target, profile, "bay");

      return existsSync(binary) && uuidOf(binary) === uuid;
    });

    return {
      app: realpathSync(app),
      profile: side === "gpui" ? (rustProfile ?? "unknown caller-supplied build") : opt["rn-debug"] ? "Debug + live Metro" : "Release packed JS",
      binarySha256,
      uuid,
      plist: info,
    };
  };

  const metadata = {
    config,
    gpui: describe(opt.gpui, "gpui"),
    rn: describe(opt.rn, "rn"),
    machine: {
      os: command("sw_vers", []),
      hardware: command("sysctl", ["-n", "machdep.cpu.brand_string"]),
      memoryBytes: command("sysctl", ["-n", "hw.memsize"]),
      initial: system(),
    },
    commit: command("git", ["-C", root, "rev-parse", "HEAD"]),
    hidden: opt.background,
    mode: config.mode,
    origin,
    dataRoot,
    tools,
  };

  writeFileSync(join(out, "metadata.json"), JSON.stringify(metadata, null, 2));

  for (let round = 0; round < config.runs; round++) {
    for (const count of new Set([1, 30, config.tabs])) {
      for (const side of round % 2 ? ["gpui", "rn"] : ["rn", "gpui"]) {
        samples.push(await measure(side, round, count, origin, libraries, probe));
        const summary = report(samples);
        writeFileSync(join(out, "results.json"), JSON.stringify({ metadata, samples, rows: summary.rows, caveats: summary.caveats }, null, 2));
        writeFileSync(join(out, "summary.md"), summary.markdown);
      }
    }
  }

  log(`results: ${join(out, "results.json")}`);
  console.log(report(samples).markdown);
} catch (error) {
  writeFileSync(join(out, "failure.json"), JSON.stringify({ error: error.stack, completedSamples: samples.length }, null, 2));
  throw error;
} finally {
  server?.close();

  if (readFileSync(join(lock, "owner"), "utf8") === `bench ${process.pid}\n`) rmSync(lock, { recursive: true });
}
