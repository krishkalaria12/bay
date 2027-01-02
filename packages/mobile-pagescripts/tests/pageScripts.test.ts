import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import * as v from "valibot";

import { withArgs } from "../src/args.ts";
import { FORCE_DARK_SCRIPT, PAGE_FONT_SCRIPT } from "../src/fonts.ts";
import { ARTICLE_HELPERS, READABILITY_SCRIPT } from "../src/article.ts";
import { MARKDOWN_SCRIPT } from "../src/markdown.ts";
import { hideElementsScript, PICK_PARENT_SCRIPT, START_PICKER_SCRIPT, STOP_PICKER_SCRIPT } from "../src/picker.ts";
import { WATCH_IMAGES_SCRIPT } from "../src/images.ts";
import { CLOSE_READER_SCRIPT, OPEN_READER_SCRIPT } from "../src/reader.ts";
import { openReaderScript, updateReaderScript } from "./readerFixture.ts";
import { PAGE_COLOR_SCRIPT, pageTweaksScript } from "../src/tweaks.ts";
import { READABILITY, TURNDOWN } from "../src/vendor.generated.ts";

const markdownScript = `${READABILITY_SCRIPT}\n${MARKDOWN_SCRIPT}`;

function fixture(html = '<section id="card"><a id="link" href="/next">Next</a></section>') {
  const dom = new JSDOM(html, { url: "https://example.com/story", runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  // Compatibility-click timing must not depend on host CPU load during parallel test runs.
  window.Date.now = () => 1_000;
  let target = document.getElementById("link");
  // Hit testing needs a layout engine. Everything else (DOM, selectors, shadow roots, CSS and events) is jsdom.
  document.elementFromPoint = () => target!;
  // SAFETY: jsdom has no CSS.escape, so the picker tests use this identity escape for selectors.
  window.CSS = { escape: (str: string) => str } as any;
  const listeners = new Map<string, Set<EventListenerOrEventListenerObject>>();
  const add = window.addEventListener.bind(window);
  const remove = window.removeEventListener.bind(window);
  // SAFETY: the wrapper mirrors the original listener signature, so it is the same addEventListener implementation.
  window.addEventListener = ((type: string, listener: EventListenerOrEventListenerObject, options?: any) => {
    if (!listeners.has(type)) listeners.set(type, new Set());
    listeners.get(type)!.add(listener);
    add(type, listener, options);
  }) as typeof add;
  // SAFETY: the wrapper mirrors the original listener signature, so it is the same removeEventListener implementation.
  window.removeEventListener = ((type: string, listener: EventListenerOrEventListenerObject, options?: any) => {
    listeners.get(type)?.delete(listener);
    remove(type, listener, options);
  }) as typeof remove;
  const messages: any[] = [];
  // SAFETY: page scripts call window.post, which jsdom has no bridge for, so the fixture provides it here.
  (window as any).post = (message: any) => messages.push(message);
  const context = dom.getInternalVMContext();

  // Both native bridges serialize the return value before delivering it back to the app.
  const run = (source: string) => {
    const json = vm.runInContext(`JSON.stringify((() => { ${source}\n })())`, context);

    return json === undefined ? undefined : JSON.parse(json);
  };

  const event = (type: string, values: any = {}) => {
    const result = new window.Event(type, { bubbles: true, cancelable: true });
    Object.assign(result, { clientX: 20, clientY: 30, touches: [], changedTouches: [], ...values });
    window.dispatchEvent(result);

    return { prevented: result.defaultPrevented };
  };

  // SAFETY: the fixture exposes the jsdom window with added post and CSS behavior, so tests use it untyped.
  return {
    document,
    window: window as any,
    messages,
    listeners,
    context,
    run,
    event,
    target: (el: any) => {
      target = el;
    },
  };
}

test("article markup strips executable content, handlers and unsafe URL schemes", () => {
  const { run } = fixture();
  const html = `<p onclick="evil()" style="color:red">Text <a href="javascript:evil()">bad</a><a href="/next">safe</a><img src="data:image/svg+xml,bad" onerror="evil()"><img src="/photo.png" alt="photo"><script>evil()</script><iframe src="/frame"></iframe><svg onload="evil()"></svg><bay-widget>custom</bay-widget></p>`;
  const output = run(`${ARTICLE_HELPERS}\nreturn safeArticle(${JSON.stringify(html)}).innerHTML;`);
  assert.doesNotMatch(output, /onclick|onerror|onload|style=|javascript:|data:|script|iframe|svg|bay-widget|custom/);
  assert.match(output, /href="https:\/\/example.com\/next"/);
  assert.match(output, /src="https:\/\/example.com\/photo.png"/);
  assert.match(output, /alt="photo"/);
});

test("Reader opens once, updates in place and restores the page overflow declaration", () => {
  const f = fixture();
  f.window[Symbol.for("bay.reader")] = {
    Readability: class {
      parse() {
        return { content: "<p>Article</p>", length: 300, title: "Story" };
      }
    },
  };
  f.document.documentElement.style.setProperty("overflow", "scroll", "important");
  assert.equal(f.run(openReaderScript()).ok, true);
  const state = f.window[Symbol.for("bay.reader")];
  const host = state.host;
  assert.equal(host.shadowRoot, null);
  assert.equal(f.document.getElementsByTagName("bay-reader").length, 1);
  assert.equal(f.run(openReaderScript(28)).ok, true);
  assert.equal(state.host, host);
  assert.equal(host.style.getPropertyValue("--bay-size"), "28px");
  assert.equal(f.run(updateReaderScript(19)), true);
  assert.equal(host.style.getPropertyValue("--bay-size"), "19px");
  assert.equal(f.run(CLOSE_READER_SCRIPT), true);
  assert.equal(f.document.getElementsByTagName("bay-reader").length, 0);
  assert.equal(f.document.documentElement.style.getPropertyValue("overflow"), "scroll");
  assert.equal(f.document.documentElement.style.getPropertyPriority("overflow"), "important");
  assert.equal(f.run(updateReaderScript()), false);
  assert.equal(f.run(CLOSE_READER_SCRIPT), true);
});

test("Reader declines pages without an article without changing the page", () => {
  const f = fixture();
  f.window[Symbol.for("bay.reader")] = {
    Readability: class {
      parse() {
        return null;
      }
    },
  };
  assert.equal(f.run(openReaderScript()).ok, false);
  assert.equal(f.document.getElementsByTagName("bay-reader").length, 0);
  assert.equal(f.document.documentElement.style.getPropertyValue("overflow"), "");
});

test("picker handles touch taps directly, suppresses page actions and lets a drag scroll", () => {
  const f = fixture();
  f.run(START_PICKER_SCRIPT);
  f.run(START_PICKER_SCRIPT);
  assert.equal(f.listeners.get("touchend")?.size, 1);
  assert.equal(f.event("pointerdown").prevented, false);
  const point = { clientX: 20, clientY: 30 };
  f.event("touchstart", { touches: [point] });
  const tap = f.event("touchend", { changedTouches: [point] });
  assert.equal(tap.prevented, true);
  assert.equal(f.messages.length, 1);
  assert.equal(f.messages[0].type, "picked");
  assert.match(f.messages[0].selector, /a/);
  assert.equal(f.messages[0].label, "Link “Next”");
  assert.equal(f.messages[0].tag, "<a>");
  f.event("click");
  assert.equal(f.messages.length, 1, "compatibility click must not pick twice");
  f.event("touchstart", { touches: [point] });
  const move = f.event("touchmove", { touches: [{ clientX: 20, clientY: 100 }] });
  assert.equal(move.prevented, false);
  assert.equal(f.event("touchend", { changedTouches: [point] }).prevented, false);
  assert.equal(f.messages.length, 1, "a drag must not pick");
  assert.equal(f.run(PICK_PARENT_SCRIPT), true);
  assert.equal(f.messages[1].label, "Section “Next”");
  assert.equal(f.run(PICK_PARENT_SCRIPT), false);
  const picker = f.window[Symbol.for("bay.picker")];
  f.run(STOP_PICKER_SCRIPT);
  f.run(STOP_PICKER_SCRIPT);

  for (const type of picker.events) assert.equal(f.listeners.get(type)?.has(picker.onTap), false, type);
  assert.equal(f.listeners.get("scroll")?.has(picker.onScroll), false);
  assert.equal(f.listeners.get("resize")?.has(picker.onResize), false);
  assert.equal(f.document.getElementsByTagName("bay-picker").length, 0);
  f.event("click");
  assert.equal(f.messages.length, 2);
  f.run(START_PICKER_SCRIPT);
  f.event("click");
  assert.equal(f.messages.length, 3, "picker can restart after cleanup");
});

test("the picker describes elements in words, with whitespace collapsed", () => {
  const f = fixture('<section id="card"><a id="link" href="/past">  past\n   stories </a></section>');
  f.run(START_PICKER_SCRIPT);
  const point = { clientX: 20, clientY: 30 };
  f.event("touchstart", { touches: [point] });
  f.event("touchend", { changedTouches: [point] });
  assert.equal(f.messages[0].label, "Link “past stories”");
  f.run(STOP_PICKER_SCRIPT);
});

test("replacing hidden rules supports undo and ignores invalid selectors", () => {
  const f = fixture();
  assert.equal(f.run(hideElementsScript(["#card", "["])), 1);
  assert.match(f.document.head.textContent, /#card\{display:none!important\}/);
  assert.doesNotMatch(f.document.head.textContent, /\[\{/);
  assert.equal(f.run(hideElementsScript([])), 0);
  assert.equal(f.document.head.textContent, "");
  assert.equal(f.document.head.children.length, 1, "undo replaces the existing sheet");
  assert.ok(f.document.getElementById("card"), "hiding must preserve the page DOM");
});

test("embedded vendor constructors and every generated script parse as standalone page code", () => {
  assert.equal(v.is(v.function(), vm.runInNewContext(READABILITY)), true);
  assert.equal(v.is(v.function(), vm.runInNewContext(TURNDOWN, { window: {} })), true);

  for (const script of [
    READABILITY_SCRIPT,
    MARKDOWN_SCRIPT,
    markdownScript,
    OPEN_READER_SCRIPT,
    openReaderScript(),
    updateReaderScript(),
    CLOSE_READER_SCRIPT,
    START_PICKER_SCRIPT,
    PICK_PARENT_SCRIPT,
    STOP_PICKER_SCRIPT,
    hideElementsScript([]),
  ])
    new vm.Script(`(async () => { ${script}\n })()`);
});

const paragraphs = Array.from(
  { length: 6 },
  (_, index) =>
    `<p>Paragraph ${index + 1}. ${"This is a readable article about the coast, the harbour, and the people who work there. ".repeat(6)} <a href="/next">Read more</a>.</p>`,
).join("");

test("real Readability and Turndown extract an article and produce Markdown with its address", () => {
  const f = fixture(`<title>Harbour story</title><article><h1>Harbour story</h1>${paragraphs}</article>`);
  const article = f.run(openReaderScript());
  assert.equal(article.ok, true);
  assert.equal(article.title, "Harbour story");
  const { markdown } = f.run(markdownScript);
  assert.ok(markdown.startsWith("# Harbour story\n\n"));
  assert.match(markdown, /Paragraph 1\./);
  assert.match(markdown, /\[Read more\]\(https:\/\/example.com\/next\)/);
  assert.ok(markdown.endsWith("\n\nhttps://example.com/story\n"));
  assert.doesNotMatch(markdown, /bay-reader|--bay-/);
  assert.equal(f.window.Readability, undefined);
  assert.equal(f.window.module, undefined);
  assert.equal(f.window.exports, undefined);
  assert.equal(f.window[Symbol.for("bay.reader")].Readability, f.window[Symbol.for("bay.readability")]);
  assert.equal(f.window[Symbol.for("bay.markdown")].Readability, f.window[Symbol.for("bay.readability")]);
});

test("pagescripts.json bundles Readability once and combines it cleanly for both Reader and Markdown", () => {
  const bundle = JSON.parse(readFileSync(new URL("../resources/pagescripts.json", import.meta.url), "utf8")) as Record<string, string>;
  assert.ok(bundle.readability?.includes("function Readability"));
  assert.equal(bundle["open-reader"]?.includes("function Readability"), false);
  assert.equal(bundle.markdown?.includes("function Readability"), false);

  const f = fixture(`<title>Harbour story</title><article><h1>Harbour story</h1>${paragraphs}</article>`);
  const { markdown } = f.run(`${bundle.readability}\n${bundle.markdown}`);
  assert.ok(markdown.startsWith("# Harbour story\n\n"));
  const sharedCtor = f.window[Symbol.for("bay.readability")];
  assert.equal(typeof sharedCtor, "function");
  const article = f.run(withArgs(`${bundle.readability}\n${bundle["open-reader"]}`, { variables: { "--bay-size": "19px" } }));
  assert.equal(article.ok, true);
  assert.equal(f.window[Symbol.for("bay.readability")], sharedCtor);
  assert.equal(f.window[Symbol.for("bay.reader")].Readability, sharedCtor);
});

test("Markdown falls back to short page content when Readability finds no article", () => {
  const f = fixture('<title>Short page</title><p>Hello <strong>world</strong>. <a href="/next">Next</a></p>');
  f.window[Symbol.for("bay.markdown")] = {
    Readability: class {
      parse() {
        return null;
      }
    },
  };
  const { markdown } = f.run(markdownScript);
  assert.match(markdown, /Hello \*\*world\*\*/);
  assert.match(markdown, /\[Next\]\(https:\/\/example.com\/next\)/);
});

test("the favicon script picks the page's best non-SVG icon, else /favicon.ico", async () => {
  const { FAVICON_SCRIPT } = await import("../src/favicon.ts");

  const icon = (head: string) => {
    const dom = new JSDOM(`<head>${head}</head>`, { url: "https://example.com/a/b", runScripts: "outside-only" });

    return JSON.parse(vm.runInContext(`JSON.stringify((() => { ${FAVICON_SCRIPT}\n })())`, dom.getInternalVMContext())).href;
  };

  assert.equal(icon(""), "https://example.com/favicon.ico");
  assert.equal(
    icon('<link rel="icon" href="/16.png" sizes="16x16"><link rel="apple-touch-icon" href="/touch.png"><link rel="icon" href="/i.svg" type="image/svg+xml">'),
    "https://example.com/touch.png",
  );
  assert.equal(icon('<link rel="shortcut icon" href="https://cdn.example.net/f.ico"><link rel="icon" href="/logo.svg">'), "https://cdn.example.net/f.ico");
});

test("page tweaks zoom the page, put it back at 100% and leave a page's own AMP canonical alone", () => {
  const page = fixture('<html amp><head><link rel="canonical" href="https://example.com/story"></head><body><p>Hi</p></body></html>');
  const root = page.document.body;
  assert.equal(page.run(pageTweaksScript({ textSize: 130, skipAmp: true })), "ok");
  assert.equal(root.style.getPropertyValue("zoom"), "1.3");
  assert.equal(page.run(pageTweaksScript({ textSize: 100, skipAmp: true })), "ok");
  assert.equal(root.style.getPropertyValue("zoom"), "");
});

test("the top colour comes from the background under the top edge, then theme-color", () => {
  const page = fixture('<header id="top" style="background: rgb(10, 20, 30)"><a id="link">Hi</a></header>');
  assert.deepEqual(page.run(PAGE_COLOR_SCRIPT), [10, 20, 30]);
  const plain = fixture('<meta name="theme-color" content="rgb(200, 100, 50)"><p id="link">Hi</p>');
  assert.deepEqual(plain.run(PAGE_COLOR_SCRIPT), [200, 100, 50]);
  // Half-transparent backgrounds don't count: the page behind them shows through, down to the browser's canvas.
  const faint = fixture('<div id="link" style="background: rgba(0, 0, 0, 0.3)">Hi</div>');
  assert.deepEqual(faint.run(PAGE_COLOR_SCRIPT), [255, 255, 255]);
});

test("the bottom colour (for behind the native bar) skips theme-color, which describes a page's top", () => {
  const plain = fixture('<meta name="theme-color" content="rgb(200, 100, 50)"><p id="link">Hi</p>');
  assert.deepEqual(plain.run(`const args = ${JSON.stringify({ edge: "bottom" })};\n${PAGE_COLOR_SCRIPT}`), [255, 255, 255]);
});

test("the image watcher arms once and reports long presses on bare images only", () => {
  const f = fixture(`<img id="image" src="/photo.jpg" alt="A quiet bay"><a id="wrap" href="/next"><img id="inlink" src="/tied.jpg"></a><p id="link">Hi</p>`);
  const timers: { fn: () => void; ms: number }[] = [];
  f.window.setTimeout = (fn: () => void, ms: number) => {
    timers.push({ fn, ms });

    return timers.length;
  };

  f.window.clearTimeout = (_id: any) => {};

  assert.equal(f.run(WATCH_IMAGES_SCRIPT), true);
  assert.deepEqual(JSON.parse(JSON.stringify(f.messages)), [{ type: "image", ready: true }]);

  const fire = (el: any, type: string, touches: any[]) => {
    const touch = new f.window.Event(type, { bubbles: true, cancelable: true });
    Object.assign(touch, { touches });

    el.dispatchEvent(touch);
  };

  const image = f.document.getElementById("image");
  const inLink = f.document.getElementById("inlink");
  const text = f.document.getElementById("link");

  // Two fingers anywhere isn't a long press, and neither is text or an image a link already covers.
  fire(image, "touchstart", [{}, {}]);
  assert.equal(timers.length, 0);
  fire(text, "touchstart", [{}]);
  fire(inLink, "touchstart", [{}]);
  assert.equal(timers.length, 0);

  // A bare image held for the watcher's window reports it.
  fire(image, "touchstart", [{}]);
  assert.deepEqual(
    timers.map((timer) => timer.ms),
    [400],
  );
  f.messages.length = 0;
  timers[0]!.fn();
  assert.deepEqual(JSON.parse(JSON.stringify(f.messages)), [{ type: "image", src: "https://example.com/photo.jpg", title: "A quiet bay" }]);
});

test("Reader restores each overflow axis and priority independently", () => {
  const f = fixture(`<article>${paragraphs}</article>`);
  const style = f.document.documentElement.style;
  style.setProperty("overflow-x", "hidden", "important");
  for (const y of ["", "auto"]) {
    style.setProperty("overflow-y", y);
    assert.equal(f.run(openReaderScript()).ok, true);
    assert.equal(style.getPropertyValue("overflow-y"), "hidden");
    f.run(CLOSE_READER_SCRIPT);
    assert.equal(style.getPropertyValue("overflow-x"), "hidden");
    assert.equal(style.getPropertyPriority("overflow-x"), "important");
    assert.equal(style.getPropertyValue("overflow-y"), y);
    assert.equal(style.getPropertyPriority("overflow-y"), "");
  }
});

test("resetting zoom restores the original inline declaration", () => {
  const f = fixture();
  const style = f.document.body.style;
  style.setProperty("zoom", "0.8", "important");
  for (const textSize of [130, 150, 100]) f.run(pageTweaksScript({ textSize, skipAmp: false }));
  assert.equal(style.getPropertyValue("zoom"), "0.8");
  assert.equal(style.getPropertyPriority("zoom"), "important");
});

test("font and dark rules leave page elements with matching IDs alone", async () => {
  const f = fixture('<div id="bay-site-font">Font</div><div id="bay-force-dark">Dark</div>');
  for (const on of [false, true, true, false]) {
    const font = withArgs(PAGE_FONT_SCRIPT, { family: on ? "serif" : "" });
    await vm.runInContext(`(async () => { ${font} })()`, f.context);
    f.run(withArgs(FORCE_DARK_SCRIPT, { on }));
    assert.equal(f.document.body.textContent, "FontDark");
    assert.equal(f.document.head.querySelectorAll("style").length, on ? 2 : 0);
  }
});

for (const press of ["shadow", "cancelled", "missing", "empty"]) {
  test(`image watcher handles a ${press} image press`, () => {
    const f = fixture();
    const image = f.document.createElement("img");
    if (press !== "missing") image.setAttribute("src", press === "empty" ? "" : "/photo.jpg");
    const host = f.document.createElement("div");
    f.document.body.append(host);
    (press === "shadow" ? host.attachShadow({ mode: "open" }) : host).append(image);
    const timers = new Set<() => void>();
    f.window.setTimeout = (fn: () => void) => timers.add(fn) && fn;
    f.window.clearTimeout = (fn: () => void) => timers.delete(fn);
    f.run(WATCH_IMAGES_SCRIPT);
    f.messages.length = 0;
    const start = new f.window.Event("touchstart", { bubbles: true, composed: true });
    image.dispatchEvent(Object.assign(start, { touches: [{}] }));
    if (press === "cancelled") image.dispatchEvent(new f.window.Event("touchcancel", { bubbles: true }));
    for (const fire of timers) fire();
    assert.deepEqual(
      f.messages.map((m) => m.src),
      press === "shadow" ? ["https://example.com/photo.jpg"] : [],
    );
  });
}
