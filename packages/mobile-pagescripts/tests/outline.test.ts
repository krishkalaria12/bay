import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { PAGE_OUTLINE_SCRIPT } from "../src/outline.ts";
import { CLOSE_READER_SCRIPT, DEFAULT_READER, openReaderScript } from "../src/reader.ts";

function fixture(html: string) {
  const dom = new JSDOM(html, { url: "https://example.com/story", runScripts: "outside-only" });
  const { window } = dom;
  const jumps: Element[] = [];
  Object.defineProperties(window.Element.prototype, {
    getClientRects: {
      value() {
        return this.style.display === "none" ? [] : [{}];
      },
    },
    scrollIntoView: {
      value() {
        jumps.push(this);
      },
    },
  });
  const run = (script: string) => JSON.parse(vm.runInContext(`JSON.stringify((() => { ${script} })())`, dom.getInternalVMContext()));
  const collect = () => run(PAGE_OUTLINE_SCRIPT);
  const jump = (token: string, index: number) => run(withArgs(PAGE_OUTLINE_SCRIPT, { token, index }));
  return { window, jumps, run, collect, jump };
}

test("outlines follow heading levels, skip hidden chrome and distinguish repeats", () => {
  const f = fixture(`<nav><h1>Navigation</h1></nav><h1>Intro</h1><h3>One</h3><h4>Two</h4>
    <h5 hidden>Hidden</h5><h4 style="display:none">Gone</h4><form><h2>Fields</h2></form>
    <div role="heading" aria-level="2">One</div><h1>Next</h1>`);
  const { rows, token } = f.collect();
  assert.deepEqual(rows, [
    { label: "Intro", depth: 0 },
    { label: "One", depth: 1 },
    { label: "Two", depth: 2 },
    { label: "One (2)", depth: 1 },
    { label: "Next", depth: 0 },
  ]);
  assert.equal(f.jump(token, 3), true);
  assert.equal(f.jumps[0], f.window.document.querySelector("div"));
  assert.equal(f.window.document.querySelector("[tabindex]"), null);
});

test("stale selections do not jump to a replacement, changed URL or new menu", () => {
  const f = fixture("<h1>Title</h1><h2>Topic</h2>");
  const { token } = f.collect();
  f.window.document.querySelector("h2")!.outerHTML = "<h2>Other</h2>";
  assert.equal(f.jump(token, 1), false);
  const newer = f.collect();
  assert.equal(f.jump(token, 0), false);
  f.window.history.pushState({}, "", "/new");
  assert.equal(f.jump(newer.token, 0), false);
  assert.equal(f.jumps.length, 0);
});

test("a title alone has no outline and large outlines stay bounded", () => {
  assert.deepEqual(fixture("<h1>Title</h1>").collect().rows, []);
  assert.equal(fixture("<h2>Repeated</h2>".repeat(800)).collect().rows.length, 160);
});

test("a nested section remains reachable between the article and Reader's closed shadow tree", () => {
  const content = "<h2>First</h2><h3>Second</h3>";
  const f = fixture("<h1>Story</h1>" + content);
  Object.defineProperty(f.window, Symbol.for("bay.reader"), {
    value: {
      Readability: class {
        parse() {
          return { title: "Story", content, length: 500 };
        }
      },
    },
  });
  assert.equal(f.jump(f.collect().token, 2), true);
  assert.equal(f.run(openReaderScript(DEFAULT_READER)).ok, true);
  assert.equal(f.jumps.at(-1)?.textContent, "Second");
  assert.notEqual(f.jumps.at(-1)?.getRootNode(), f.window.document);
  assert.equal(f.jump(f.collect().token, 1), true);
  assert.equal(f.run(CLOSE_READER_SCRIPT), true);
  assert.equal(f.jumps.at(-1), f.window.document.querySelector("h2"));
});
