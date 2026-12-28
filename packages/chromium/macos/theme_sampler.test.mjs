// The window tint page_script.js reports ("theme"), checked in headless Chrome: what sits under the top edge counts as a
// header only when it stays there, whichever box scrolls. Skips when no Chrome is found (CHROME_PATH names one).
//
//   node --test packages/chromium/macos/theme_sampler.test.mjs
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { pathToFileURL } from "node:url";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const script = readFileSync(new URL("./page_script.js", import.meta.url), "utf8")
  .trim()
  .replace(/;$/, "");

const findChrome = () => {
  const candidates = [
    process.env.CHROME_PATH,
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
  ];

  for (const name of ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]) {
    const found = spawnSync("which", [name], { encoding: "utf8" });

    if (found.status === 0) candidates.push(found.stdout.trim());
  }

  return candidates.find((path) => path && existsSync(path));
};

const chromePath = findChrome();
let chrome;
let dir;
let port;

before(async () => {
  if (!chromePath) return;
  dir = mkdtempSync(join(tmpdir(), "bay-theme-"));
  chrome = spawn(
    chromePath,
    [
      "--headless=new",
      "--remote-debugging-port=0",
      `--user-data-dir=${join(dir, "profile")}`,
      "--no-first-run",
      "--window-size=1000,800",
      // CI's Linux runners refuse the sandbox's user namespaces; the pages are local fixtures.
      ...(process.platform === "linux" ? ["--no-sandbox"] : []),
      "about:blank",
    ],
    { stdio: ["ignore", "ignore", "pipe"] },
  );
  let stderr = "";
  chrome.stderr.setEncoding("utf8").on("data", (chunk) => {
    stderr = (stderr + chunk).slice(-4096);
  });
  await once(chrome, "spawn");
  const portFile = join(dir, "profile", "DevToolsActivePort");

  // A cold CI runner can take more than ten seconds to start Chrome.
  const deadline = performance.now() + 60_000;
  while (performance.now() < deadline) {
    if (chrome.exitCode !== null || chrome.signalCode !== null) {
      throw new Error(`Chrome exited before DevTools was ready (${chrome.signalCode ?? chrome.exitCode})\n${stderr}`);
    }
    if (existsSync(portFile)) {
      const [number, endpoint] = readFileSync(portFile, "utf8").split("\n");
      if (endpoint && Number(number) > 0) {
        port = Number(number);
        return;
      }
    }
    await sleep(100);
  }
  throw new Error(`Timed out after 60s waiting for Chrome DevTools\n${stderr}`);
});

after(async () => {
  if (chrome?.pid && chrome.exitCode === null && chrome.signalCode === null) {
    const exited = once(chrome, "exit");
    const forceKill = setTimeout(() => chrome.kill("SIGKILL"), 5000);
    chrome.kill();
    await exited;
    clearTimeout(forceKill);
  }

  if (dir) rmSync(dir, { recursive: true, force: true, maxRetries: 5 });
});

// Run a fixture with the page script installed as Bay installs it.
const withPage = async (html, run) => {
  const file = join(dir, `page-${Math.random().toString(36).slice(2)}.html`);
  writeFileSync(file, `<!doctype html><html><head><meta charset="utf-8">${html}`);
  const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" })).json();
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });
  let id = 0;
  const pending = new Map();
  const loaded = [];
  ws.onmessage = ({ data }) => {
    const message = JSON.parse(data);

    if (message.id) pending.get(message.id)?.(message);
    if (message.method === "Page.loadEventFired") loaded.shift()?.();
  };
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      const n = ++id;
      pending.set(n, (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)));
      ws.send(JSON.stringify({ id: n, method, params }));
    });
  const evaluate = async (expression) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };

  try {
    await send("Page.enable");
    await send("Page.addScriptToEvaluateOnNewDocument", {
      source: `window.__themes = []; (${script})((kind, data) => { if (kind === "theme") window.__themes.push(JSON.parse(data)); });`,
    });
    const load = new Promise((resolve) => loaded.push(resolve));
    await send("Page.navigate", { url: pathToFileURL(file).href });
    await load;
    return await run(evaluate);
  } finally {
    ws.close();
    await fetch(`http://127.0.0.1:${port}/json/close/${target.id}`).catch(() => {});
  }
};

const themeAfter = (html, scroll) =>
  withPage(html, async (evaluate) => {
    await sleep(150);
    await evaluate(`(() => { ${scroll} })()`);
    await sleep(400);
    return evaluate("window.__themes.at(-1)");
  });

const BLUE = "#173E76";
const messages = (n) =>
  Array.from(
    { length: n },
    (_, i) => `<p>Reply ${i}</p><div class="msg" style="background:${BLUE};height:120px;margin:40px 0 40px auto;width:85%"></div>`,
  ).join("");
// A chat: the page stays put and a transcript scrolls inside it.
const chat = (inside, { meta = "", shell = "height:100%" } = {}) =>
  `${meta}<style>html,body{margin:0;height:100%;overflow:hidden;background:#000;color:#fff}#t{height:100%;overflow:auto}p{height:200px;margin:0}</style>
  </head><body><div style="${shell}"><div id="t">${inside}</div></div></body></html>`;
// Puts the top of the fifth blue message just above the viewport's top edge.
const underEdge = (
  y = 1,
) => `const t = document.getElementById("t"); const m = t.querySelectorAll(".msg")[4]; t.scrollTop += m.getBoundingClientRect().top + 10;
  if (t.scrollTop < 100 || scrollY || document.elementFromPoint(innerWidth / 2, ${y}) !== m) throw new Error("the transcript didn't scroll");`;
const optional = { skip: chromePath ? false : "no Chrome found (set CHROME_PATH)" };

test("late activity detection compares color edits with the browser's reset value", optional, async () => {
  const activity = readFileSync(new URL("../../../crates/core/bay-core/src/activity.js", import.meta.url), "utf8");
  for (const value of ["red", "#abc", "#ABCDEF"]) {
    await withPage(`</head><body><input type="color" value="${value}"></body></html>`, async (evaluate) => {
      const result = await evaluate(`(() => {
        ${activity}
        const field = document.querySelector("input");
        const initial = field.value;
        watchPageActivity(null);
        const untouched = window.__bayActivity.read().draft;
        delete window.__bayActivity;
        field.value = "#000000";
        watchPageActivity(null);
        return { untouched, edited: window.__bayActivity.read().draft, initial };
      })()`);
      // Older engines normalize unsupported CSS colors to black.
      assert.equal(result.untouched, false, value);
      assert.equal(result.edited, result.initial !== "#000000", value);
    });
  }
});

test("the tint follows a header leaving the viewport during continuous scrolling", optional, async () => {
  const page = '<style>body{margin:0;height:8000px;background:#000}</style></head><body><header style="height:80px;background:#333"></header></body></html>';
  await withPage(page, async (evaluate) => {
    // Scroll between the load-time samples at 1s and 3s, with no pause for a trailing debounce.
    await sleep(1200);
    assert.equal(await evaluate("window.__themes.at(-1).color"), "#333333");
    await evaluate("scrollBy(0, 100); setInterval(() => scrollBy(0, 5), 25)");
    await sleep(450);
    assert.equal(await evaluate("window.__themes.at(-1).color"), "#000000");
  });
});

test("a message scrolling under the top of a chat transcript is not the header", optional, async () => {
  const theme = await themeAfter(chat(messages(12)), underEdge());
  assert.deepEqual(theme, { color: "#000000", source: "background" });
});

test("a transcript inside a fixed shell still scrolls its messages past the edge", optional, async () => {
  const theme = await themeAfter(chat(messages(12), { shell: "position:fixed;inset:0" }), underEdge());
  assert.deepEqual(theme, { color: "#000000", source: "background" });
});

test("a sticky header inside the transcript is the header", optional, async () => {
  const header = `<div style="position:sticky;top:0;height:56px;background:#222222"></div>`;
  const theme = await themeAfter(chat(header + messages(12)), underEdge(57));
  assert.deepEqual(theme, { color: "#222222", source: "header" });
});

test("a banner at the top of an unscrolled transcript is the header", optional, async () => {
  const banner = `<div style="height:80px;background:#333333"></div>`;
  const theme = await themeAfter(chat(banner + messages(12)), "");
  assert.deepEqual(theme, { color: "#333333", source: "header" });
});

test("a page's theme-color wins over whatever scrolls under the edge", optional, async () => {
  const theme = await themeAfter(chat(messages(12), { meta: `<meta name="theme-color" content="#ff0000">` }), underEdge());
  assert.deepEqual(theme, { color: "#FF0000", source: "meta" });
});

test("on a page the window scrolls, a sticky header is the header and a passing block is not", optional, async () => {
  const page = (top) => `<style>body{margin:0;background:#000}p{height:200px;margin:0}</style></head><body>${top}${messages(12)}</body></html>`;
  const scrollToFifth = `scrollTo(0, scrollY + document.querySelectorAll(".msg")[4].getBoundingClientRect().top + 10);`;

  assert.deepEqual(await themeAfter(page(""), scrollToFifth), { color: "#000000", source: "background" });
  assert.deepEqual(await themeAfter(page(`<div style="position:sticky;top:0;height:56px;background:#222222"></div>`), scrollToFifth), {
    color: "#222222",
    source: "header",
  });
});

test("on a page whose body scrolls inside a clipped root, a passing block is not the header", optional, async () => {
  const page = `<style>html{height:100%;overflow:hidden}body{margin:0;height:100%;overflow:auto;background:#000}p{height:200px;margin:0}</style></head><body>${messages(12)}</body></html>`;
  const scroll = `const m = document.querySelectorAll(".msg")[4]; document.body.scrollTop += m.getBoundingClientRect().top + 10;
  if (scrollY || document.elementFromPoint(innerWidth / 2, 1) !== m) throw new Error("the body didn't scroll");`;

  assert.deepEqual(await themeAfter(page, scroll), { color: "#000000", source: "background" });
});
