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
import { JSON_VIEWER_SCRIPT } from "../../../crates/ui/bay-app/scripts/jsonViewerScript.ts";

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
  // Headless Shell can defer the document's first script context until the first
  // evaluation. Make document-start injection run before parsing the fixture.
  writeFileSync(file, `<!doctype html><html><head><meta charset="utf-8"><script>void 0</script>${html}`);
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
      source: `window.__themes = []; window.__receive = (${script})((kind, data) => {
        if (kind === "theme") window.__themes.push(JSON.parse(data));
        if (kind === "cosmetic") window.__cosmetic?.(JSON.parse(data));
      });`,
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

test("cosmetic discovery scans nested insertions once, including moved subtrees and later changes", optional, async () => {
  await withPage("</head><body><main></main></body></html>", async (evaluate) => {
    const result = await evaluate(`(async () => {
      const batch = () => new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(Error("missing cosmetic names")), 3000);
        window.__cosmetic = ({ ids, classes }) => {
          clearTimeout(timer);
          resolve({ ids: ids.sort(), classes: classes.sort() });
        };
      });
      window.__receive("config", JSON.stringify({ cosmetic: true }));
      const original = Element.prototype.querySelectorAll;
      let scans = 0;
      Element.prototype.querySelectorAll = function (selector) {
        if (selector === "[id],[class]") scans++;
        return original.call(this, selector);
      };
      const first = batch();
      const root = document.body.appendChild(document.createElement("section"));
      let node = root;
      for (let i = 0; i < 40; i++) node = node.appendChild(document.createElement("div"));
      node.className = "nested common";
      const moved = node.appendChild(document.createElement("aside"));
      moved.innerHTML = '<span id="moved" class="common other"></span>';
      document.querySelector("main").appendChild(moved);
      const names = await first;
      const initialScans = scans;
      const second = batch();
      root.id = "later";
      node.appendChild(moved);
      moved.firstChild.className = "edited";
      node.insertAdjacentHTML("beforeend", '<div><div class="fresh"></div></div>');
      return { names, initialScans, later: await second };
    })()`);
    assert.deepEqual(result, {
      names: { ids: ["moved"], classes: ["common", "nested", "other"] },
      initialScans: 2,
      later: { ids: ["later"], classes: ["edited", "fresh"] },
    });
  });
});

test("JSON Find, keyboard selection, copy path and folding work across offscreen groups", optional, async () => {
  await withPage("</head><body><pre></pre></body></html>", async (evaluate) => {
    const result = await evaluate(`(async () => {
      const n = 2000;
      const pre = document.querySelector("pre");
      const raw = JSON.stringify(Array.from({length: n}, (_, i) => ({
        "a.b": { name: "Person-" + i, deep: { secret: "nested-" + i + (i % 4 ? "" : "x".repeat(500)) } },
        link: "https://example.invalid/" + i,
      })));
      pre.textContent = raw;
      Object.defineProperty(document, "contentType", {value: "application/json"});
      const messages = [];
      // Force the initial task to yield so a selection can start on the source
      // before even a fast renderer finishes staging the tree.
      let tick = 0;
      performance.now = () => (tick += 10);
      ((post) => { ${JSON_VIEWER_SCRIPT.replace('mode: "closed"', 'mode: "open"')} })((kind, value) => {
        if (kind === "devMode") messages.push(JSON.parse(value));
      });
      delete performance.now;
      const shadow = document.querySelector("bay-json").shadowRoot;
      const tree = shadow.querySelector(".tree");
      const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
      const wait = async (condition) => {
        const deadline = performance.now() + 5000;
        while (!condition()) {
          if (performance.now() > deadline) throw Error("timed out waiting for " + condition);
          await frame();
        }
      };
      const ready = () => wait(() => !tree.hasAttribute("aria-busy"));
      if (!tree.hasAttribute("aria-busy") || !window.find("Person-1999")) throw Error("missing source during staging");
      await frame();
      if (window.getSelection().toString() !== "Person-1999") throw Error("lost source selection");
      window.getSelection().removeAllRanges();
      await ready();
      const height = tree.scrollHeight;
      const initial = tree.querySelectorAll(".row").length;
      const found = window.find("Person-1999");
      await frame();
      await frame();
      const selection = shadow.getSelection();
      const match = selection.toString();
      selection.modify("extend", "forward", "character");
      const extended = selection.toString();
      selection.removeAllRanges();
      await wait(() => tree.querySelector('a[href$="/1999"]'));
      const stable = tree.scrollHeight === height && scrollY > 0;
      const last = tree.lastChild;
      const name = Array.from(last.querySelectorAll(".key")).findLast(k => k.textContent === '"name"');
      name.click();
      selection.selectAllChildren(tree);
      const copy = selection.toString();
      const copied = copy.match(/"name": "Person-[0-9]+"/g)?.length;
      const arrows = copy.includes("▾") || copy.includes("▸");
      selection.removeAllRanges();
      Array.from(last.querySelectorAll(".closed .fold")).at(-1).click();
      await ready();
      const opened = tree.textContent.includes("nested-1999");
      shadow.querySelector(".collapse").click();
      await ready();
      const collapsed = !tree.textContent.includes("Person-");
      scrollTo(0, 0);
      shadow.querySelector(".expand").click();
      await ready();
      const expanded = tree.textContent.includes("nested-0") && tree.textContent.includes("nested-1999");
      // Even unvisited groups now have wrapped lines. End must reach the last value.
      const wrapped = tree.scrollHeight;
      scrollTo(0, document.documentElement.scrollHeight);
      await wait(() => tree.querySelector('a[href$="/1999"]'));
      const atEnd = tree.scrollHeight === wrapped && scrollY + innerHeight === document.documentElement.scrollHeight;
      shadow.querySelector(".raw").click();
      const original = tree.hidden && pre.style.display !== "none" && pre.textContent === raw;
      return { height, initial, found, match, extended, stable, messages, copied, arrows, opened, collapsed, expanded, atEnd, original };
    })()`);
    assert.equal(result.height, (2000 * 7 + 2) * 19 + 50);
    assert.ok(result.initial < 500);
    assert.ok(result.found && result.stable);
    assert.equal(result.match, "Person-1999");
    assert.equal(result.extended, 'Person-1999"');
    assert.deepEqual(result.messages, [{ type: "copyJsonPath", text: '$[1999]["a.b"].name' }]);
    assert.equal(result.copied, 2000);
    assert.equal(result.arrows, false);
    assert.ok(result.opened && result.collapsed && result.expanded && result.original);
    assert.ok(result.atEnd);
  });
});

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

test(
  "theme observer ignores unrelated head edits, skips scroll hit-testing for meta/lower boxes, and normalizes hex/rgb without DOM probes",
  optional,
  async () => {
    // 1. Meta theme-color normalizes hex/rgb/rgba/hsl without mutating documentElement and skips scroll elementFromPoint.
    await withPage(
      '<meta name="theme-color" content="rgba(23, 62, 118, 0.5)"><style>body{margin:0;height:4000px;background:#000}</style></head><body></body></html>',
      async (evaluate) => {
        await sleep(150);
        const res = await evaluate(`(async () => {
        let probes = 0;
        const obs = new MutationObserver((records) => {
          for (const r of records) {
            for (const n of r.addedNodes) if (n.nodeType === 1 && n.tagName === "SPAN") probes++;
          }
        });
        obs.observe(document.documentElement, { childList: true });
        let hitTests = 0;
        const origEfp = document.elementFromPoint.bind(document);
        document.elementFromPoint = (...args) => { hitTests++; return origEfp(...args); };
        const meta = document.querySelector('meta[name="theme-color"]');
        meta.setAttribute("content", "#123456");
        await new Promise((r) => setTimeout(r, 80));
        meta.setAttribute("content", "hsl(120, 100%, 50%)");
        await new Promise((r) => setTimeout(r, 80));
        scrollTo(0, 500);
        await new Promise((r) => setTimeout(r, 180));
        obs.disconnect();
        return { probes, hitTests, themes: window.__themes };
      })()`);
        assert.equal(res.probes, 0);
        assert.equal(res.hitTests, 0);
        assert.deepEqual(
          res.themes.map((t) => t.color),
          ["#173E76", "#123456", "#00FF00"],
        );
      },
    );

    // 2. Unrelated head mutations (title, favicon link) and scrolling a lower nested container skip elementFromPoint.
    await withPage(
      '<title>A</title><link rel="icon" href="data:,"><style>body{margin:0;background:#112233}#box{margin-top:200px;height:200px;overflow:auto}</style></head><body><div id="box"><div style="height:1000px"></div></div></body></html>',
      async (evaluate) => {
        // Wait past the 300 ms settled timer and finish before the 1000 ms one.
        await sleep(420);
        const res = await evaluate(`(async () => {
        let hitTests = 0;
        const origEfp = document.elementFromPoint.bind(document);
        document.elementFromPoint = (...args) => { hitTests++; return origEfp(...args); };
        document.title = "(1) Unread";
        document.querySelector('link[rel="icon"]').setAttribute("href", "data:,2");
        document.getElementById("box").scrollTop = 200;
        await new Promise((r) => setTimeout(r, 180));
        const afterUnrelated = hitTests;
        const style = document.createElement("style");
        style.textContent = "body { background: #445566; }";
        document.head.appendChild(style);
        await new Promise((r) => setTimeout(r, 100));
        return { afterUnrelated, afterStyle: hitTests, last: window.__themes.at(-1) };
      })()`);
        assert.equal(res.afterUnrelated, 0);
        assert.ok(res.afterStyle > 0);
        assert.deepEqual(res.last, { color: "#445566", source: "background" });
      },
    );
  },
);
