import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";

import { withArgs } from "../src/args.ts";
import { FIND_SCRIPT, FIND_STEP_SCRIPT, FIND_CLEAR_SCRIPT, MAX_MATCHES } from "../src/find.ts";

function fixture(html: string) {
  const dom = new JSDOM(html, { runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  const marks = new Map<string, Set<Range>>();

  // jsdom has no layout or Custom Highlight API. Stub only geometry and painting, keeping real
  // DOM ranges, computed visibility, shadow trees, slot assignment and script isolation.
  window.Range.prototype.getClientRects = () => [{ width: 50, height: 12 }];
  window.Range.prototype.getBoundingClientRect = () => new window.DOMRect(10, 80, 50, 12);
  Object.assign(window, {
    CSS: { highlights: marks },
    Highlight: class extends Set<Range> {
      constructor(...ranges: Range[]) {
        super(ranges);
      }
    },
    CSSStyleSheet: class {
      replaceSync() {}
    },
  });
  document.adoptedStyleSheets = [];
  const run = (script: string) => JSON.parse(vm.runInContext(`JSON.stringify((() => { ${script}\n })())`, dom.getInternalVMContext()));

  return {
    window,
    document,
    marks,
    run,
    find: (query: string, options = {}) => run(withArgs(FIND_SCRIPT, { query, ...options })),
    step: (step: 1 | -1) => run(withArgs(FIND_STEP_SCRIPT, { step })),
    clear: () => run(FIND_CLEAR_SCRIPT),
    current: () => marks.get("bay-find-current")?.values().next().value?.toString(),
  };
}

test("Find counts inline phrases once, keeps source offsets and wraps the same index both ways", () => {
  const page = fixture("<p>İ   blue <b>sea</b> bird. Blue\n  sea bird.</p><p>blue</p><p>sea bird</p>");
  const original = page.document.body.innerHTML;

  assert.deepEqual(page.find("blue sea bird"), { count: 2, index: 0 });
  assert.equal(page.current(), "blue sea bird");
  assert.deepEqual(page.step(-1), { count: 2, index: 1 });
  assert.equal(page.current(), "Blue\n  sea bird");
  assert.deepEqual(page.step(1), { count: 2, index: 0 });
  assert.deepEqual(page.step(1), { count: 2, index: 1 });
  assert.deepEqual(page.step(1), { count: 2, index: 0 });
  assert.equal(page.document.body.innerHTML, original);
  page.clear();
  assert.equal(page.marks.size, 0);
  assert.equal(page.document.adoptedStyleSheets.length, 0);
  assert.deepEqual(page.step(1), { count: 0, index: -1 });
});

test("Match case and Whole words combine, checking Unicode neighbors across inline boundaries", () => {
  const page = fixture("<p>Bay bay BAY Bay<b>ou</b> éBay Bay_1 Bay山 ☀Bay! [a.b] aab</p>");

  assert.equal(page.find("Bay").count, 8);
  assert.equal(page.find("Bay", { matchCase: true }).count, 6);
  assert.equal(page.find("Bay", { wholeWords: true }).count, 4);
  assert.equal(page.find("Bay", { matchCase: true, wholeWords: true }).count, 2);
  assert.equal(page.find("[a.b]").count, 1);
  assert.equal(page.current(), "[a.b]");
  assert.deepEqual(page.find("   "), { count: 0, index: -1 });
  assert.equal(page.marks.size, 0);
});

test("Only rendered text counts, including open shadow roots and assigned slots once", () => {
  const page = fixture(`
    <p>ink</p><p hidden>ink</p><b style="display:none">ink</b>
    <details><summary>ink</summary>ink</details><span style="visibility:hidden">ink</span>
    <div style="opacity:0">ink</div><input type="password" value="ink"><textarea>ink</textarea>
    <script>ink</script><div id="host"><span slot="shown">ink</span><span>ink</span></div>`);
  const host = page.document.getElementById("host")!;
  const root = host.attachShadow({ mode: "open" });
  root.adoptedStyleSheets = [];
  root.innerHTML = '<p>i<b>nk</b></p><slot name="shown">ink</slot>';

  assert.deepEqual(page.find("ink"), { count: 4, index: 0 });
  assert.equal(root.adoptedStyleSheets.length, 1);
  assert.equal(page.marks.get("bay-find")?.size, 4);
  page.step(1);
  page.step(1);
  const match = page.marks.get("bay-find-current")?.values().next().value;
  assert.equal(match?.startContainer.getRootNode(), root);
  assert.equal(match?.toString(), "ink");
  page.clear();
  assert.equal(root.adoptedStyleSheets.length, 0);
});

test("Find centers an offscreen result in its panel, remeasures, then clears the keyboard", () => {
  const page = fixture('<div id="panel" style="overflow:auto"><div>needle</div></div>');
  const panel = page.document.getElementById("panel")!;
  const calls: string[] = [];
  let top = 900;
  Object.defineProperties(panel, {
    scrollHeight: { value: 1000 },
    clientHeight: { value: 180 },
    clientWidth: { value: 300 },
  });
  panel.getBoundingClientRect = () => new page.window.DOMRect(0, 500, 300, 180);
  page.window.Range.prototype.getBoundingClientRect = () => new page.window.DOMRect(10, top, 40, 20);
  panel.scrollBy = ({ top: delta }: ScrollToOptions) => {
    calls.push("panel");
    top -= delta!;
    assert.equal(top, 580);
  };
  Object.defineProperty(page.window, "visualViewport", { value: { offsetTop: 0, offsetLeft: 0, width: 360, height: 320 } });
  page.window.scrollBy = ({ top: delta }: ScrollToOptions) => {
    calls.push("window");
    top -= delta!;
  };

  assert.deepEqual(page.find("needle"), { count: 1, index: 0 });
  assert.deepEqual(calls, ["panel", "window"]);
  // Its middle rests a third of the way down the 320 the keyboard leaves.
  assert.equal(Math.round(top + 10), 107);
  page.clear();
});

test("Find respects reduced motion and bounds navigation to its maximum highlighted count", () => {
  const page = fixture("<p>" + "hit ".repeat(MAX_MATCHES + 1) + "</p>");
  page.window.matchMedia = () => ({ matches: true });
  assert.deepEqual(page.find("hit"), { count: MAX_MATCHES, index: 0 });
  assert.equal(page.marks.has("bay-find-flash"), false);
  assert.deepEqual(page.step(-1), { count: MAX_MATCHES, index: MAX_MATCHES - 1 });
  page.clear();
});

test("Only the current result flashes and clearing releases just Find's stylesheet", () => {
  const page = fixture("<p>hit hit</p>");
  const otherSheet = new page.window.CSSStyleSheet();
  page.document.adoptedStyleSheets = [otherSheet];
  let finish: (() => void) | undefined;
  page.window.setTimeout = (callback: () => void) => {
    finish = callback;
    return 1;
  };

  page.find("hit");
  page.step(1);
  assert.equal(page.marks.get("bay-find-flash")?.values().next().value?.startOffset, 4);
  finish?.();
  assert.equal(page.marks.has("bay-find-flash"), false);
  assert.equal(page.current(), "hit");
  page.clear();
  assert.equal(page.document.adoptedStyleSheets.length, 1);
  assert.equal(page.document.adoptedStyleSheets[0], otherSheet);
});

test("The selection fallback preserves a user selection made after a search", () => {
  const page = fixture("<p>first second</p>");
  page.window.Highlight = undefined;
  page.find("first");
  const selection = page.window.getSelection()!;
  assert.equal(selection.toString(), "first");
  page.clear();
  assert.equal(selection.rangeCount, 0);
  page.find("first");
  const other = page.document.createRange();
  const node = page.document.querySelector("p")!.firstChild!;
  other.setStart(node, 6);
  other.setEnd(node, 12);
  selection.removeAllRanges();
  selection.addRange(other);
  page.clear();
  assert.equal(selection.toString(), "second");
});

test("invalid find requests leave the current search intact", () => {
  const page = fixture("<p>one one</p>");
  page.find("one");
  assert.equal(page.run('const args = { query: "one", matchCase: 1 };' + FIND_SCRIPT), null);
  assert.equal(page.run('const args = { step: "1" };' + FIND_STEP_SCRIPT), null);
  assert.deepEqual(page.step(1), { count: 2, index: 1 });
});
