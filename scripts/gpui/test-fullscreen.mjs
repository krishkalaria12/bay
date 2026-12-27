// macOS, after scripts/gpui/build-app.sh: node scripts/gpui/test-fullscreen.mjs [app]
// With a checkout in a folder macOS guards (Desktop, Documents), pass a copy of the app from elsewhere: a new build's
// engine otherwise waits there for the permission prompt.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { gpuiRequest } from "./desktop-platform.mjs";

const root = resolve(import.meta.dirname, "../..");
const binary = join(resolve(process.argv[2] ?? join(root, "target/gpui/Bay GPUI.app")), "Contents/MacOS/bay");
assert.ok(existsSync(binary), "Build the development app first");
const data = mkdtempSync(join(tmpdir(), "bay-fullscreen-"));
const file = (name) => join(data, name);
const player = `<!doctype html><title>Loading</title>
<style>body{background:magenta}video{width:40vw}video:fullscreen{width:100vw;height:100vh}</style>
<video id="movie"></video><script>
const canvas = document.createElement("canvas"), ctx = canvas.getContext("2d");
canvas.width = 640; canvas.height = 360;
// Lime until the video leaves for Picture in Picture, then two blues in turn, as a video that plays on.
let color = "lime", tick = 0, back = 0;
const playOn = () => { clearTimeout(back); color = "blue"; };
setInterval(() => { ctx.fillStyle = color === "blue" && ++tick % 2 ? "#0000b0" : color; ctx.fillRect(0,0,640,360); }, 50);
movie.srcObject = canvas.captureStream(15);
movie.onloadedmetadata = () => document.title = "Player";
movie.addEventListener("enterpictureinpicture", () => { playOn(); document.title = "PiP"; });
movie.addEventListener("leavepictureinpicture", () => {
  document.title = "Inline";
  // On the second departure the page opens its own window through Media Session.
  navigator.mediaSession.setActionHandler("enterpictureinpicture", async () => {
    const pip = await documentPictureInPicture.requestWindow();
    pip.document.body.append("Playing");
    playOn();
    navigator.mediaSession.setActionHandler("enterpictureinpicture", null);
    document.title = "Document PiP";
  });
});
const settled = () => {
  if (!document.fullscreenElement) return;
  // The page's own window can take a moment to close.
  if (document.pictureInPictureElement || documentPictureInPicture.window) return requestAnimationFrame(settled);
  document.title = "Full";
  back = setTimeout(() => color = "lime", 2000);
};
document.onfullscreenchange = () => requestAnimationFrame(() => requestAnimationFrame(settled));
</script>`;
const server = createServer((req, res) => {
  res.setHeader("Content-Type", "text/html");
  res.end(req.url === "/" ? player : "<title>Incoming</title>");
});
let child, watcher;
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
// What the window showed, each frame of it: the video as it is ("now") or was before leaving it ("before"), the inline
// page, or Chrome's black placeholder; in the middle and where the inline player would be.
const frames = [];
let moves = 0;
let lastBlue;
function named(color) {
  const [r, g, b] = color.split(",").map(Number);
  if (g > Math.max(r, b) + 60) return "before";
  if (b > Math.max(r, g) + 60) return "now";
  if (Math.min(r, b) > g + 60) return "page";
  return "placeholder";
}
function look(line) {
  const colors = line.split(" ").slice(1);
  const blue = Number(colors[0].split(",")[2]);
  if (Math.abs(blue - lastBlue) > 30) moves++;
  lastBlue = blue;
  return [...new Set(colors.map(named))].join("/");
}
async function watch(window) {
  const helper = file("window-frames");
  execFileSync(
    "clang",
    [
      "-fobjc-arc",
      ...["AppKit", "ScreenCaptureKit", "CoreMedia", "CoreVideo"].flatMap((f) => ["-framework", f]),
      "packages/chromium/tests/window-frames.m",
      "-o",
      helper,
    ],
    { cwd: root },
  );
  watcher = spawn(helper, [window, "0.5,0.5", "0.2,0.3"], { stdio: ["pipe", "pipe", "inherit"] });
  let ready = false;
  createInterface({ input: watcher.stdout }).on("line", (line) => (line === "ready" ? (ready = true) : frames.push(look(line))));
  await until("window frames", () => ready);
}
function onlyShowed(allowed, when) {
  const runs = [];
  for (const frame of frames) {
    if (runs.at(-1)?.[0] === frame) runs.at(-1)[1]++;
    else runs.push([frame, 1]);
  }
  const list = runs.map(([name, count]) => `${name} ×${count}`).join(", ");
  console.log(`${when}: ${list}`);
  assert.ok(runs.length, `${when}: no frames`);
  assert.ok(
    runs.every(([name]) => allowed.includes(name)),
    `${when}: ${list}`,
  );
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
  child = spawn(binary, [], {
    env: {
      ...process.env,
      BAY_CHROMIUM_SWITCHES: "--mute-audio --disable-features=MacWebContentsOcclusion --disable-backgrounding-occluded-windows",
      BAY_DATA_DIR: data,
      BAY_BACKGROUND: "1",
      BAY_DEV_RENDER_HIDDEN: "1",
      DYLD_INSERT_LIBRARIES: shim,
    },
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
  await watch(await action("window"));
  for (const scenario of ["video", "document", "incoming link"]) {
    const incoming = scenario === "incoming link";
    const pipTitle = scenario === "document" ? "Document PiP" : "PiP";
    await until("full-screen player", async () => {
      const s = await state();
      return s.page && s.entered && !s.covered && !s.returning && frames.at(-1) === "before";
    });
    await action("leave");
    await until(pipTitle, () => title(pipTitle));
    if (incoming) {
      await ask({ app: "openUrls", urls: [url + "link"], sourceApp: "com.apple.Terminal" });
      await until("incoming tab", () => title("Incoming"));
    }
    // Away long enough for the video to have played on.
    if (!incoming) await until("live video over the page", async () => (await state()).live);
    await delay(1500);
    if (scenario === "video") {
      // Reverse the swipe before the Space takes focus. The same video should float again.
      await action("fakeOcclusion:visible");
      await until("video PiP closed before focus", () => title("Inline"));
      await action("fakeOcclusion:occluded");
      await until("video PiP after reversing the swipe", () => title("PiP"));
    }
    const away = frames.at(-1);
    frames.length = moves = 0;
    await action("fakeOcclusion:visible");
    assert.equal(await action("frame"), "video");
    await delay(700);
    const swiping = await state();
    if (!incoming) {
      // An unchanged window has no new frame to report.
      frames.unshift(away);
      onlyShowed(["now"], `${scenario}, swiping back (${moves} moves)`);
      assert.ok(moves >= 4, "the video stands still during the swipe");
    }
    assert.equal(swiping.covered, incoming);
    assert.equal(swiping.hasFrame, true);
    assert.equal(swiping.returning, !incoming);
    if (scenario === "video") assert.ok(await title("Inline"), "video PiP still covers the returning player");
    if (scenario === "document") assert.ok(await title(pipTitle), "the page's own window waits for focus");
    frames.length = 0;
    await action("return");
    if (!incoming) {
      await until("restored video", () => title("Full"));
      // Past the fade of Chrome's placeholder.
      await delay(900);
      onlyShowed(["now"], scenario + ", back in full screen");
    } else await until("native fullscreen exit without waiting for the video", async () => !(await state()).fullScreen, 900);
  }
  assert.equal((await state()).covered, false);
  console.log("Passed fullscreen return from video PiP, document PiP and an incoming link");
} finally {
  watcher?.kill();
  if (child && child.exitCode === null) {
    child.kill();
    await new Promise((resolve) => child.once("exit", resolve));
  }
  server.close();
  rmSync(data, { recursive: true, force: true });
}
