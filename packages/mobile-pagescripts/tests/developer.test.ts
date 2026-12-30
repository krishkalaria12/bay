import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { SCRIPT } from "../../../crates/ui/bay-app/scripts/inspectorScript.ts";
import { JSON_VIEWER_SCRIPT } from "../../../crates/ui/bay-app/scripts/jsonViewerScript.ts";

import { JUMP_TO_SELECTION, REPLACE } from "../../../crates/ui/bay-app/scripts/selection.ts";

// The installed desktop scripts must work in a document without a network or a package service.
function fixture() {
  const dom = new JSDOM('<pre>{"answer":42}</pre>', { runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  Object.defineProperty(document, "contentType", { value: "application/json" });
  Object.assign(window, {
    TextEncoder,
    requestAnimationFrame: () => 1,
    matchMedia: () => ({ matches: false }),
    fetch: () => assert.fail("unexpected request"),
  });
  const run = (source: string, on = true) => {
    const result = vm.runInContext(
      `(() => {
      let answer;
      const post = (channel, value) => { if (channel === "result") answer = value; };
      const ON = ${on}, MOD_KEY_LABEL = "Ctrl";
      (() => { ${source} })();
      return answer;
    })()`,
      dom.getInternalVMContext(),
    );
    assert.equal(result, "true");
  };
  return { document, run };
}

test("the bundled inspector opens offline once and tears down on demand", () => {
  const { document, run } = fixture();
  run(SCRIPT);
  run(SCRIPT);
  assert.equal(document.querySelectorAll("bay-inspector").length, 1);
  run(SCRIPT, false);
  assert.equal(document.querySelector("bay-inspector"), null);
  run(SCRIPT);
  assert.equal(document.querySelectorAll("bay-inspector").length, 1);
});

test("the bundled JSON viewer preserves its offline source across repeated requests", () => {
  const { document, run } = fixture();
  run(JSON_VIEWER_SCRIPT);
  run(JSON_VIEWER_SCRIPT);
  assert.equal(document.querySelectorAll("bay-json").length, 1);
  assert.equal(document.querySelector("pre")?.textContent, '{"answer":42}');
});

test("the JSON viewer folds deep data and reports UTF-8 sizes and null", () => {
  for (const [raw, info] of [
    ["[".repeat(50000) + "]".repeat(50000), "1 items"],
    ['"é"', "string · 4 bytes"],
    ["null", "null · 4 bytes"],
  ]) {
    const { document, run } = fixture();
    document.querySelector("pre")!.textContent = raw;
    run(JSON_VIEWER_SCRIPT.replace('mode: "closed"', 'mode: "open"'));
    const shadow = document.querySelector("bay-json")!.shadowRoot!;
    assert.ok(shadow.querySelector(".info")!.textContent.startsWith(info));
    if (raw.startsWith("[")) {
      assert.equal(shadow.querySelectorAll(".row").length, 4);
      shadow.querySelector<HTMLElement>(".closed > .fold")!.click();
      assert.equal(shadow.querySelectorAll(".row").length, 5);
    }
  }
});

test("a later JSON fold or Raw cancels a pending build, even on a deeply nested response", () => {
  const { document, run } = fixture();
  const window = document.defaultView!;
  const pre = document.querySelector("pre")!;
  pre.textContent = "[".repeat(50000) + '"bottom"' + "]".repeat(50000);
  // Force one group per task, then run stale continuations in a known order.
  const jobs: Array<() => void> = [];
  let time = 0;
  Object.assign(window.performance, { now: () => (time += 10) });
  Object.assign(window, {
    setTimeout: (job: () => void) => jobs.push(job),
    IntersectionObserver: class {
      observe() {}
      disconnect() {}
    },
  });
  run(JSON_VIEWER_SCRIPT.replace('mode: "closed"', 'mode: "open"'));
  const shadow = document.querySelector("bay-json")!.shadowRoot!;
  const tree = shadow.querySelector(".tree")!;
  const click = (selector: string) => shadow.querySelector<HTMLElement>(selector)!.click();
  click(".expand");
  assert.equal(jobs.length, 1);
  click(".collapse");
  jobs.shift()!();
  assert.equal(tree.querySelectorAll(".row").length, 2);
  assert.equal(jobs.length, 0);
  click(".expand");
  click(".raw");
  jobs.shift()!();
  assert.equal(pre.style.display, "");
  assert.equal(jobs.length, 0);
  click(".raw");
  while (jobs.length) jobs.shift()!();
  assert.equal(pre.style.display, "none");
  assert.ok(tree.textContent.includes('"bottom"'));
  assert.ok(tree.querySelectorAll(".row").length < 500);
});

test("desktop replace handles expanding case folds and fields without a caret", () => {
  const dom = new JSDOM('<textarea>İxy</textarea><input type="email" value="x@example.org">', { runScripts: "outside-only" });
  const { document, HTMLElement } = dom.window;
  HTMLElement.prototype.scrollIntoView = () => {};
  Object.assign(document, { execCommand: () => false });
  Object.assign(dom.window, { post: () => {} });
  const run = (s: string) => vm.runInContext(s, dom.getInternalVMContext());
  const area = document.querySelector("textarea")!;
  area.focus();
  run("(" + REPLACE + ')("x","Z",true)');
  assert.equal(area.value, "İZy");
  run("(" + REPLACE + ')("y","!",false)');
  assert.equal(area.value, "İZ!");
  const email = document.querySelector("input")!;
  email.focus();
  run(JUMP_TO_SELECTION);
  run("(" + REPLACE + ')("x","z",false)');
  assert.equal(email.value, "z@example.org");
});
