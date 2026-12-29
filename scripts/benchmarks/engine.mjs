// Compare two staged macOS GPUI builds on the same local Speedometer 3.1 checkout.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, mkdtempSync, realpathSync, rmSync, statSync } from "node:fs";
import { readFile, realpath } from "node:fs/promises";
import { createServer } from "node:http";
import { arch, cpus, release, tmpdir } from "node:os";
import { extname, join, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { launch, session, sleep } from "../lib/instance.mjs";

const pages = {
  newsMs: "resources/newssite/news-next/dist/index.html",
  editorMs: "resources/editors/dist/codemirror.html",
  todoMs: "resources/todomvc/architecture-examples/react/dist/index.html",
};

const mime = {
  ".html": "text/html",
  ".mjs": "text/javascript",
  ".js": "text/javascript",
  ".css": "text/css",
  ".json": "application/json",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".webp": "image/webp",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
};

export function serve(root) {
  root = realpathSync(root);
  return createServer(async (req, res) => {
    try {
      const path = decodeURIComponent(new URL(req.url, "http://localhost").pathname);
      const file = await realpath(join(root, path, path.endsWith("/") ? "index.html" : ""));
      if (!file.startsWith(root + sep)) throw new Error("Outside suite");
      const body = await readFile(file);
      res.writeHead(200, { "Content-Type": mime[extname(file)] ?? "application/octet-stream", "Cache-Control": "no-store" }).end(body);
    } catch {
      res.writeHead(404).end();
    }
  });
}

async function identify(app) {
  app = realpathSync(app);
  const id = execFileSync("plutil", ["-extract", "CFBundleIdentifier", "raw", join(app, "Contents/Info.plist")], { encoding: "utf8" }).trim();
  assert.equal(id, "in.krishkalaria.bay.gpui", "Use a development GPUI bundle");
  const binary = join(app, "Contents/Frameworks/Chromium Framework.framework/Chromium Framework");
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(binary)) hash.update(chunk);
  return { app, bytes: statSync(binary).size, frameworkSha256: hash.digest("hex") };
}

async function navigate(page, url) {
  const { errorText } = await page.send("Page.navigate", { url });
  assert(!errorText, errorText);
  for (const deadline = Date.now() + 30000; Date.now() < deadline; await sleep(50)) {
    try {
      const nav = await page.eval(`location.href.split("#")[0] === ${JSON.stringify(url)} && performance.getEntriesByType("navigation")[0]?.toJSON()`);
      if (!nav?.loadEventEnd) continue;
      assert.equal(nav.responseStatus, 200, url);
      return nav.loadEventEnd;
    } catch (error) {
      if (!error.message.includes("context was destroyed")) throw error;
    }
  }
  throw new Error("Navigation timed out for " + url);
}

// Observe the suite's own completion signal without polling during a timed run.
function speedometer() {
  if (document.hidden || innerWidth < 850 || innerHeight < 650) throw new Error("Speedometer requires a visible viewport of at least 850 × 650");
  return new Promise((resolve, reject) => {
    const observer = new MutationObserver(() => {
      if (document.documentElement.dataset.visibleSection !== "summary") return;
      observer.disconnect();
      const score = Number(document.querySelector("#result-number").textContent);
      if (document.querySelector("#summary.valid") && Number.isFinite(score) && score > 0) resolve(score);
      else reject(new Error("Invalid Speedometer result"));
    });
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-visible-section"] });
    globalThis.benchmarkClient.start();
  });
}

async function measure(appPath, origin) {
  const data = mkdtempSync(join(tmpdir(), "bay-engine-"));
  let app, page;
  try {
    app = await launch(appPath, {
      data,
      onboarded: true,
      session: session({ settings: { restoreSession: true, launchTab: "lastTab" }, tabs: [{ id: "a", url: origin + "/index.html" }] }),
      env: { BAY_DEV_RENDER_HIDDEN: "1", BAY_DOWNLOADS_DIR: join(data, "downloads"), BAY_DEV_CLIPBOARD: join(data, "clipboard") },
      switches: "--disable-backgrounding-occluded-windows --disable-features=MacWebContentsOcclusion --no-first-run --password-store=basic",
    });
    page = await app.page(origin + "/index.html");
    const result = {};
    for (const [metric, path] of Object.entries(pages)) result[metric] = await navigate(page, origin + "/" + path);
    await navigate(page, origin + "/index.html");
    result.speedometer = await page.eval(`(${speedometer})()`, { timeout: 600000 });
    return result;
  } finally {
    page?.close();
    if (app) await app.quit({ graceful: false });
    rmSync(data, { recursive: true, force: true });
  }
}

export async function compare(runs, sample) {
  assert(Number.isSafeInteger(runs) && runs >= 2, "Use at least two paired runs");
  const samples = [];
  for (let run = 1; run <= runs; run++) {
    for (const build of run % 2 ? ["baseline", "optimized"] : ["optimized", "baseline"]) {
      samples.push({ run, build, ...(await sample(build, run)) });
    }
  }
  const metrics = {};
  for (const key of [...Object.keys(pages), "speedometer"]) {
    function summarize(build) {
      const values = samples
        .filter((row) => row.build === build)
        .map((row) => row[key])
        .sort((a, b) => a - b);
      assert(
        values.every((value) => Number.isFinite(value) && value > 0),
        "Invalid " + key,
      );
      const median = (values[Math.floor((runs - 1) / 2)] + values[Math.floor(runs / 2)]) / 2;
      return { min: values[0], median, max: values.at(-1) };
    }
    const baseline = summarize("baseline");
    const optimized = summarize("optimized");
    metrics[key] = { baseline, optimized, changePercent: 100 * (optimized.median / baseline.median - 1) };
  }
  return { samples, metrics };
}

async function main() {
  const [baseline, optimized, suite, runs = "6"] = process.argv.slice(2);
  assert(suite && process.argv.length <= 6, "Usage: node scripts/benchmarks/engine.mjs BASELINE.app OPTIMIZED.app SPEEDOMETER_DIR [PAIRS]");
  assert.equal(process.platform, "darwin");
  assert.match(await readFile(join(suite, "index.html"), "utf8"), /<title>Speedometer 3\.1<\/title>/);
  for (const page of Object.values(pages)) assert(statSync(join(suite, page)).isFile(), page);
  const builds = { baseline: await identify(baseline), optimized: await identify(optimized) };
  assert.notEqual(builds.baseline.frameworkSha256, builds.optimized.frameworkSha256, "Both apps contain the same engine");
  const server = serve(suite);
  await new Promise((resolve, reject) => server.once("error", reject).listen(0, "127.0.0.1", resolve));
  try {
    const result = await compare(Number(runs), (build, run) => {
      console.error("Pair", run, build);
      return measure(builds[build].app, "http://127.0.0.1:" + server.address().port);
    });
    const machine = { cpu: cpus()[0].model, arch: arch(), darwin: release() };
    console.log(JSON.stringify({ machine, builds, ...result }, null, 2));
  } finally {
    server.close();
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
