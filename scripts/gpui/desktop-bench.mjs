// Native desktop comparison. Uses the same saved-tab, switching, typing and idle scenarios as bench.mjs.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { cpus, freemem, platform, release, tmpdir, totalmem } from "node:os";
import { join } from "node:path";
import { devtools, session, sleep } from "../lib/instance.mjs";
import { checkedBuild, cpuSample, foregroundEvidence, launchDesktop, memorySample, processSampler, readJsonLines } from "./desktop-platform.mjs";

export function webuiBenchDriver(app, source, window = "w1") {
  const evaluate = (body) => app.eval(body, { window });

  return {
    install: () => evaluate(source),
    call: (method, argument) => evaluate(`return globalThis.bayGpuiBench.${method}(${JSON.stringify(argument) ?? ""});`),
    close: () => evaluate(`nn.store.getState().closePanel(${JSON.stringify(window)}); return true;`),
  };
}

export async function desktopBench({ root, target, out, opt, config }) {
  if (opt["rn-debug"]) throw new Error("Windows/Linux comparisons require staged WebUI builds; --rn-debug is macOS-only");
  const builds = { webui: checkedBuild(opt.rn, root, "webui"), gpui: checkedBuild(opt.gpui, root, "gpui") };

  if (existsSync(out)) throw new Error(`results folder already exists: ${out}`);
  mkdirSync(out, { recursive: true });
  const lock = join(target, "p5-build.lock");
  mkdirSync(lock);
  writeFileSync(join(lock, "owner"), `bench ${process.pid}\n`);
  const samples = [];
  let server;

  const save = (metadata) => {
    const caveats = [
      "All performance gates remain unverified. RSS and working sets are process accounting, not macOS physical footprint or unique system memory.",
      "Harness response latency includes file polling. GPUI platform submission and WebUI two-rAF timings have different boundaries. Neither measures display presentation.",
      "No native main-queue, wakeup or energy counters are available through these adapters. The native memory guard uses free RAM; --max-swap-gb is macOS-only. Native Wayland does not expose global foreground ownership. Occlusion is not verified on either platform.",
      "Foreground ownership is checked between phases where the OS exposes it. A focus change inside a phase may go undetected. Background runs are diagnostic only.",
    ];

    writeFileSync(join(out, "results.json"), JSON.stringify({ metadata, samples, caveats, gates: "unverified" }, null, 2) + "\n");
    writeFileSync(
      join(out, "summary.md"),
      `# GPUI / WebUI desktop benchmark\n\nAll performance gates remain unverified.\n\n| Runtime | Round | Saved tabs | Browser RSS/working set MiB | Tree MiB | Idle CPU % |\n| --- | --- | --- | --- | --- | --- |\n${samples.map((s) => `| ${s.side} | ${s.round + 1} | ${s.tabs} | ${(s.memory.browserBytes / 2 ** 20).toFixed(2)} | ${(s.memory.treeBytes / 2 ** 20).toFixed(2)} | ${s.idle.cpuPercent.toFixed(2)} |`).join("\n")}\n\n${caveats.map((text) => `- ${text}`).join("\n")}\n`,
    );
  };

  try {
    const sample = processSampler();
    const scratch = mkdtempSync(join(tmpdir(), "bay-gpui-bench-"));
    server = createServer((req, res) => {
      res.setHeader("Content-Type", "text/html; charset=utf-8");
      res.end(
        `<!doctype html><meta charset=utf-8><title>Benchmark ${req.url}</title><style>body{font:17px/1.6 Georgia;max-width:980px;margin:auto;padding:32px 48px}</style><h1>Local benchmark page</h1>${`<p>${"browser benchmark deterministic local paragraph ".repeat(30)}</p>`.repeat(config.paragraphs)}`,
      );
    });
    await new Promise((done) => server.listen(0, "127.0.0.1", done));
    const origin = `http://127.0.0.1:${server.address().port}`;

    const metadata = {
      config,
      platform: platform(),
      osRelease: release(),
      cpu: cpus()[0]?.model,
      totalMemoryBytes: totalmem(),
      scratch,
      origin,
      display: { session: process.env.XDG_SESSION_TYPE, display: process.env.DISPLAY, wayland: process.env.WAYLAND_DISPLAY },
      builds: Object.fromEntries(
        Object.entries(builds).map(([side, app]) => {
          const executable = process.platform === "win32" ? "Bay.exe" : "bay";
          const manifest = JSON.parse(readFileSync(join(app, "app-manifest.json"), "utf8"));

          return [
            side,
            {
              app,
              sha256: manifest.files[executable],
              manifest,
              engine: JSON.parse(readFileSync(join(app, "engine-manifest.json"), "utf8")),
            },
          ];
        }),
      ),
    };

    save(metadata);

    for (let round = 0; round < config.runs; round++)
      for (const count of new Set([1, 30, config.tabs]))
        for (const side of round % 2 ? ["gpui", "webui"] : ["webui", "gpui"]) {
          if (freemem() < 512 * 2 ** 20) throw new Error("less than 512 MiB available memory; stopping benchmark");
          const data = join(scratch, `${round}-${side}-${count}`);

          const fixture = session({
            tabs: Array.from({ length: count }, (_, i) => ({
              id: `bench-${i}`,
              url: `${origin}/page/${i}`,
              title: `Benchmark tab ${i}`,
              unloaded: i > 0,
              muted: true,
            })),
            settings: {
              restoreSession: true,
              launchTab: "lastTab",
              searchSuggestions: false,
              tidyTabs: false,
              warnBeforeQuitting: false,
              warnBeforeClosingWindow: false,
              tabLayout: "sidebar",
              appearance: "light",
              defaultEngine: "chromium",
              engineMode: "chromium",
            },
          });

          fixture.tabLists = { default: fixture.tabs.map((tab) => tab.id) };
          const launchedAtWall = Date.now();
          const launchedAt = performance.now();

          const app = await launchDesktop(builds[side], side, {
            data,
            background: opt.background,
            fixture,
            env: { BAY_BENCH: "1", BAY_BENCH_MODE: config.mode },
          });

          const result = {
            side,
            round,
            tabs: count,
            data,
            pid: app.pid,
            harnessReadyMs: performance.now() - launchedAt,
            nativeMainQueueMs: null,
            foreground: [],
            switch: [],
            typing: [],
          };

          const webui = side === "webui" ? webuiBenchDriver(app, readFileSync(join(root, "scripts/gpui/bench-rn.js"), "utf8")) : null;

          const checkpoint = (phase) => {
            const evidence = opt.background ? { active: null, method: "background diagnostic" } : foregroundEvidence(app.pid);
            result.foreground.push({ phase, ...evidence });

            if (evidence.active === false) throw new Error(`measured app lost foreground during ${phase}`);
          };

          const activate = (id) =>
            side === "gpui" ? app.ask({ run: "activate", args: { id } }) : app.eval(`nn.store.getState().activate(${JSON.stringify(id)}); return true;`);

          const measured = async (action, extra) => {
            const start = performance.now();

            if (side === "webui")
              return {
                ...(await webui.call(action, extra)),
                responseLatencyMs: performance.now() - start,
              };
            const token = `desktop-${Date.now()}-${Math.random()}`;
            await app.ask({ app: "bench", do: action, token, ...(action === "switch" ? { tab: extra } : extra) });

            for (const end = Date.now() + 15000; Date.now() < end; await sleep(50)) {
              const row = readJsonLines(join(data, "bench-gpui.jsonl")).find((entry) => entry.token === token);

              if (row?.error) throw new Error(row.error);

              if (row) return { ...row, responseLatencyMs: performance.now() - start };
            }

            throw new Error("GPUI platform submission timed out");
          };

          try {
            if (webui) await webui.install();
            checkpoint("ready");
            result.engine = await (await fetch(`http://127.0.0.1:${app.port}/json/version`)).json();
            const browser = await devtools(result.engine, { name: "benchmark browser" });

            try {
              result.graphics = await browser.send("SystemInfo.getInfo");
            } catch (error) {
              result.graphics = { unavailable: String(error) };
            } finally {
              browser.close();
            }

            const mark = side === "gpui" ? readJsonLines(join(data, "bench-gpui.jsonl")).find((row) => row.kind === "firstSubmitted") : null;
            result.startupProxyMs = mark ? mark.at - launchedAtWall : null;
            result.startupMarker = side === "gpui" ? "first GPUI platform submission" : "unavailable without native probe";
            result.harnessResponseMs = [];

            for (let i = 0; i < 10; i++) {
              const at = performance.now();

              if (side === "gpui") await app.ask({ get: "windows" });
              else await app.eval("return true;");
              result.harnessResponseMs.push(performance.now() - at);
              await sleep(50);
            }

            const warm = Math.min(count, config.liveTabs);

            for (let i = 0; i < warm; i++) {
              if (freemem() < 512 * 2 ** 20) throw new Error("memory guard stopped tab warming");
              await activate(`bench-${i}`);
              await sleep(100);
            }

            await sleep(config.settleSeconds * 1000);
            checkpoint("settled-memory");
            result.memory = memorySample(sample(app.pid), app.pid);

            for (let i = 0; i < config.switches && warm > 1; i++) result.switch.push(await measured("switch", `bench-${(i + 1) % warm}`));
            checkpoint("switch-complete");

            if (count > 1) {
              if (webui) await webui.call("open");
              else {
                await app.ask({ run: "openPanel", args: { windowId: "w1", text: "" } });
                await sleep(300);
              }

              const query = "baybenchmark";

              for (let i = 0; i < query.length; i++)
                result.typing.push(await measured("type", side === "webui" ? query.slice(0, i + 1) : { key: query[i], expectedText: query.slice(0, i + 1) }));

              if (result.typing.at(-1)?.typed !== query) throw new Error("address bar did not retain benchmark text");

              if (webui) await webui.close();
              else await app.ask({ run: "closePanel", args: { windowId: "w1" } });
            }

            const targets = await (await fetch(`http://127.0.0.1:${app.port}/json/list`)).json();
            result.pageTargets = targets.filter((page) => page.type === "page" && page.url.startsWith(origin));
            const page = result.pageTargets.find((entry) => entry.url.endsWith(`/page/${warm > 1 ? config.switches % warm : 0}`));

            if (page) {
              const cdp = await devtools(page);

              try {
                await cdp.eval(
                  "window.__benchFrames=[]; window.__benchGo=true; requestAnimationFrame(function f(t){if(window.__benchGo){window.__benchFrames.push(t);requestAnimationFrame(f)}})",
                );
                const viewport = await cdp.eval("({width:innerWidth,height:innerHeight})");
                await cdp.send("Input.synthesizeScrollGesture", {
                  x: Math.floor(viewport.width / 2),
                  y: Math.floor(viewport.height / 2),
                  yDistance: -500,
                  speed: 500,
                  gestureSourceType: "mouse",
                });
                await sleep(500);
                result.pageFrames = await cdp.eval("window.__benchGo=false;window.__benchFrames.slice(1).map((t,i)=>t-window.__benchFrames[i])");
              } finally {
                cdp.close();
              }
            }

            result.status = side === "gpui" ? await app.ask({ get: "windows" }) : await webui.call("status");

            if (webui) result.status.tabs = await app.eval("return Object.keys(nn.store.getState().tabs).length;");

            const observed = side === "gpui" ? result.status.reduce((sum, window) => sum + window.tabs.length, 0) : result.status.tabs;

            if (observed !== count) throw new Error(`expected ${count} saved tabs, observed ${observed}`);
            checkpoint("idle-start");
            const before = sample(app.pid);
            await sleep(config.idleSeconds * 1000);
            const after = sample(app.pid);
            result.idle = cpuSample(before, after);
            result.idleRaw = { before, after };
            checkpoint("idle-end");
            samples.push(result);
            save(metadata);
          } finally {
            await app.quit({ graceful: false });
          }
        }

    console.log(`Desktop results: ${join(out, "results.json")}`);
  } catch (error) {
    writeFileSync(join(out, "failure.json"), JSON.stringify({ error: String(error), completedSamples: samples.length }, null, 2));
    throw error;
  } finally {
    server?.close();

    if (readFileSync(join(lock, "owner"), "utf8") === `bench ${process.pid}\n`) rmSync(lock, { recursive: true });
  }
}
