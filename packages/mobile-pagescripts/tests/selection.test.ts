import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { WATCH_SELECTION_SCRIPT } from "../src/selection.ts";

test("selection actions do not expose editable fields and clear on collapse", () => {
  const dom = new JSDOM('<p>example.com</p><div contenteditable="true">draft</div><input type="password">', { runScripts: "outside-only" });
  const context = dom.getInternalVMContext();
  const { document } = dom.window;
  const messages: string[] = [];
  const report = (selector?: string) => {
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    if (selector) selection.selectAllChildren(document.querySelector(selector)!);
    document.dispatchEvent(new dom.window.Event("selectionchange"));
  };
  Object.assign(context, {
    post: (message: { text: string }) => messages.push(message.text),
    setTimeout: (fn: () => void) => fn(),
    TextEncoder,
  });
  for (let i = 0; i < 2; i++) vm.runInContext(`(() => { ${WATCH_SELECTION_SCRIPT} })()`, context);
  report("p");
  report("p");
  report("div");
  report("p");
  report();
  document.querySelector("input")!.focus();
  report("p");
  assert.deepEqual(messages, ["example.com", "", "example.com", ""]);
  dom.window.close();
});
