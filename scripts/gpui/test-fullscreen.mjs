// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-fullscreen.mjs
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { gpuiRequest } from "./desktop-platform.mjs";

const root = resolve(import.meta.dirname, "../..");
const binary = join(root, "target/gpui/Bay GPUI.app/Contents/MacOS/bay");
assert.ok(existsSync(binary), "Build the development app first");
const data = mkdtempSync(join(root, "target/fullscreen-"));
const file = (name) => join(data, name);
const player = `<!doctype html><title>Loading</title>
<style>body{background:magenta}video{width:40vw}video:fullscreen{width:100vw;height:100vh}</style>
<video id="movie"></video><script>
const canvas = document.createElement("canvas"), ctx = canvas.getContext("2d");
canvas.width = 640; canvas.height = 360;
setInterval(() => { ctx.fillStyle = "lime"; ctx.fillRect(0,0,640,360); }, 50);
movie.srcObject = canvas.captureStream(15);
movie.onloadedmetadata = () => document.title = "Player";
movie.addEventListener("enterpictureinpicture", () => document.title = "PiP");
movie.addEventListener("leavepictureinpicture", () => {
  document.title = "Inline";
  // On the second departure the page opens its own window through Media Session.
  navigator.mediaSession.setActionHandler("enterpictureinpicture", async () => {
    const pip = await documentPictureInPicture.requestWindow();
    pip.document.body.append("Playing");
    navigator.mediaSession.setActionHandler("enterpictureinpicture", null);
    document.title = "Document PiP";
  });
});
document.onfullscreenchange = () => {
  if (document.fullscreenElement) requestAnimationFrame(() => requestAnimationFrame(() => {
    if (document.fullscreenElement && !documentPictureInPicture.window) document.title = "Full";
  }));
};
</script>`;
const server = createServer((req, res) => {
  res.setHeader("Content-Type", "text/html");
  res.end(req.url === "/" ? player : "<title>Incoming</title>");
});
let child;
async function until(name, condition, timeout = 10000) {
  for (const end = Date.now() + timeout; Date.now() < end; await delay(40)) {
    assert.equal(child.exitCode, null, "Bay exited");
    if (await condition()) return;
  }
  throw Error("Timed out waiting for " + name);
}
const ask = (command, timeout) => gpuiRequest(data, command, { timeout });
async function action(name) {
  rmSync(file("answer"), { force: true });
  writeFileSync(file("next"), name);
  renameSync(file("next"), file("action"));
  await until(name, () => existsSync(file("answer")));
  return readFileSync(file("answer"), "utf8");
}
const state = async () => JSON.parse(await action("state")).pageFullScreen;
async function title(name) {
  const windows = await ask({ get: "windows" });
  assert.equal(windows.length, 1);
  return windows[0].tabs.some((t) => t.id === windows[0].shown && t.title === name);
}
try {
  const shim = file("test.dylib");
  execFileSync(
    "clang",
    ["-dynamiclib", "-fobjc-arc", "-framework", "AppKit", "scripts/gpui/bench-offscreen.m", "packages/chromium/tests/fullscreen-return.m", "-o", shim],
    { cwd: root },
  );
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const url = "http://127.0.0.1:" + server.address().port + "/";
  writeFileSync(file("onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  child = spawn(binary, ["--mute-audio", "--disable-features=MacWebContentsOcclusion"], {
    env: { ...process.env, BAY_DATA_DIR: data, BAY_BACKGROUND: "1", BAY_DEV_RENDER_HIDDEN: "1", DYLD_INSERT_LIBRARIES: shim },
    stdio: "ignore",
  });
  await until(
    "desktop harness",
    async () => {
      try {
        return await ask({ get: "windows" }, 1500);
      } catch (error) {
        if (error.message !== "GPUI harness timed out") throw error;
        return false;
      }
    },
    45000,
  );
  await ask({ run: "updateSettings", args: { openLinksInLittleBay: false, warnBeforeQuitting: false } });
  await ask({ run: "newTab", args: { url } });
  await until("video page", () => title("Player"));
  await action("play");
  await until("full screen", () => title("Full"));
  for (const scenario of ["video", "document", "incoming link"]) {
    const incoming = scenario === "incoming link";
    const pipTitle = scenario === "document" ? "Document PiP" : "PiP";
    await until("full-screen player", async () => {
      const s = await state();
      return s.page && s.entered && !s.covered && !s.returning;
    });
    await action("leave");
    await until(pipTitle, () => title(pipTitle));
    if (incoming) {
      await ask({ app: "openUrls", urls: [url + "link"], sourceApp: "com.apple.Terminal" });
      await until("incoming tab", () => title("Incoming"));
    }
    await action("fakeOcclusion:visible");
    assert.equal(await action("frame"), "video");
    const swiping = await state();
    assert.equal(swiping.covered, true);
    assert.equal(swiping.hasFrame, true);
    assert.equal(swiping.returning, !incoming);
    if (!incoming) assert.ok(await title(pipTitle), "PiP should keep playing until the window gets focus");
    await action("return");
    if (!incoming) await until("restored video", () => title("Full"));
    else await until("native fullscreen exit without waiting for the video", async () => !(await state()).fullScreen, 900);
  }
  assert.equal((await state()).covered, false);
  console.log("Passed fullscreen return from video PiP, document PiP and an incoming link");
} finally {
  if (child && child.exitCode === null) {
    child.kill();
    await new Promise((resolve) => child.once("exit", resolve));
  }
  server.close();
  rmSync(data, { recursive: true, force: true });
}
