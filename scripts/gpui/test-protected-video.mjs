// macOS scratch build. Use Chromium's public encrypted media fixture and its own Clear Key test player.
// node scripts/gpui/test-protected-video.mjs [build folder]
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { launch, session } from "../lib/instance.mjs";
import { screen } from "./desktop-platform.mjs";
import { defaultBuild } from "./scratch.mjs";

const bundle = resolve(process.argv[2] ?? defaultBuild, "Bay GPUI.app");
const source =
  process.env.CHROMIUM_SRC ??
  join(execFileSync("python3", [join(import.meta.dirname, "../mac_engine.py"), "--print-root"], { encoding: "utf8" }).trim(), "chromium_git/chromium/src");
const fixtures = join(source, "media/test/data");
const media = "bear-320x240-av_enc-av.webm";
const video = readFileSync(join(fixtures, media));
const server = createServer((req, res) => {
  const path = new URL(req.url, "http://localhost").pathname;
  if (path === "/") {
    // After a real move the other engine must load this same address and accept FairPlay.
    res.writeHead(200, { "Content-Type": "text/html" }).end(`<!doctype html><title>Video</title><video muted></video>
      <script>
        if (window.WebKitMediaKeys) navigator.requestMediaKeySystemAccess("com.apple.fps", [{
          initDataTypes: ["sinf"], videoCapabilities: [{contentType: 'video/mp4; codecs="avc1.42E01E"'}]
        }]).then(() => document.title = "FairPlay accepted", error => document.title = error.name);
      </script>`);
  } else if (path === "/" + media) {
    const offset = Number(req.headers.range?.match(/^bytes=(\d+)-/)?.[1] ?? 0);
    if (req.headers.range) res.setHeader("Content-Range", `bytes ${offset}-${video.length - 1}/${video.length}`);
    res
      .writeHead(req.headers.range ? 206 : 200, {
        "Content-Type": "video/webm",
        "Accept-Ranges": "bytes",
        "Content-Length": video.length - offset,
      })
      .end(video.subarray(offset));
  } else if (path === "/eme_player.html" || /^\/eme_player_js\/\w+\.js$/.test(path)) {
    res.writeHead(200, { "Content-Type": path.endsWith(".js") ? "text/javascript" : "text/html" }).end(readFileSync(join(fixtures, path)));
  } else res.writeHead(404).end();
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const site = `http://127.0.0.1:${server.address().port}/`;
const player =
  site +
  "eme_player.html?" +
  new URLSearchParams({
    mediaFile: media,
    keySystem: "org.w3.clearkey",
    mediaType: 'video/webm; codecs="vorbis, vp8"',
    useMSE: "0",
    playCount: "0",
  });
const data = mkdtempSync(join(tmpdir(), "bay-playback-"));
let app;
const ask = (command) => app.eval(JSON.stringify(command));
const { until } = screen(ask);
const tab = () => ask({ get: "tab", id: "video" });
const facts = () => ask({ app: "engines", tab: "video" });
const start = (url, protectedVideoFallback = "ask") =>
  launch(bundle, {
    data,
    onboarded: true,
    probe: true,
    env: { BAY_DEV_RENDER_HIDDEN: "1" },
    args: ["--disable-features=MacWebContentsOcclusion"],
    session:
      url &&
      session({
        tabs: [{ id: "video", url }],
        settings: { restoreSession: true, launchTab: "lastTab", searchSuggestions: false, protectedVideoFallback },
      }),
  });

// Intentionally unsupported even on a build with a working Widevine component.
const probe = `navigator.requestMediaKeySystemAccess("com.widevine.alpha", [{
  videoCapabilities:[{contentType:'video/webm; codecs="vp9"', robustness:"UNSUPPORTED_TEST_ROBUSTNESS"}]
}]).then(() => "accepted", error => error.name)`;

try {
  for (const url of [player, undefined]) {
    app = await start(url);
    const page = await app.page("eme_player.html");
    await until("Clear Key", () => page.eval("!!window.player?.video.mediaKeys"));
    await page.eval("player.video.muted = true; player.video.play()", { userGesture: true });
    await until("playback", () => page.eval("player.video.currentTime > 0.25"));
    await page.eval("player.video.pause(); player.video.currentTime = 1.5");
    await until("seek", () => page.eval("!player.video.seeking && Math.abs(player.video.currentTime - 1.5) < 0.15"));
    await page.eval("player.video.play()", { userGesture: true });
    await until("resume", () => page.eval("player.video.currentTime > 1.8 && !player.video.error"));
    assert.equal((await facts()).engineOffer, null);
    assert.equal((await tab()).engine, "chromium");
    page.close();
    await app.quit();
  }

  console.log("Clear Key played, sought and resumed before and after relaunch.");

  for (const fallback of ["stay", "ask", "move"]) {
    app = await start(site, fallback);
    const page = await app.page(site);
    await until("control page", () => page.eval("!!document.querySelector('video')"));
    assert.equal(await page.eval(probe, { userGesture: true }), "NotSupportedError");
    await until("manual recovery", async () => (await facts()).protectedVideoRefused);
    assert.equal((await facts()).engineOffer, null);
    const attempt = `const video = document.querySelector("video"); video.src = "/${media}"; video.play().catch(() => {}); void 0`;
    await page.eval(attempt, { userGesture: true });
    if (fallback === "stay") {
      await until("playback help", async () => (await ask({ app: "capture" })).toasts.w1?.title === "Protected video couldn’t start");
      assert.equal((await facts()).engineOffer, null);
      assert.equal((await tab()).engine, "chromium");
    } else {
      if (fallback === "ask") {
        await until("WebKit offer", async () => (await facts()).engineOffer);
        assert.equal((await tab()).engine, "chromium");
        await ask({ app: "engines", do: "offer", tab: "video", answer: "open" });
      }
      await until("FairPlay in WebKit", async () => (await tab()).title === "FairPlay accepted");
      assert.equal((await tab()).engine, "webkit");
    }
    console.log(`Stalled encrypted video with ${fallback} ended in ${(await tab()).engine}.`);
    page.close();
    await app.quit();
  }
} finally {
  await app?.quit({ graceful: false });
  server.close();
  server.closeAllConnections();
  rmSync(data, { recursive: true, force: true });
}
