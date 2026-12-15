import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { SCRIPT } from "../../../crates/ui/bay-app/scripts/inspectorScript.ts";
import { JSON_VIEWER_SCRIPT } from "../../../crates/ui/bay-app/scripts/jsonViewerScript.ts";

// The installed desktop scripts must work in a document without a network or a package service.
function fixture() {
  const dom = new JSDOM('<pre>{"answer":42}</pre>', { runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  Object.defineProperty(document, "contentType", { value: "application/json" });
  Object.assign(window, {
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
