import assert from "node:assert/strict";
import test from "node:test";
import { JSDOM } from "jsdom";
import { KEEP_PREVIEW_SCRIPT } from "../src/preview.ts";

test("preview promotion holds the offset through resizing and yields to a touch", () => {
  const { window } = new JSDOM("", { runScripts: "outside-only", pretendToBeVisual: true });
  const calls: number[] = [];
  Object.defineProperty(window, "scrollY", { value: 500 });
  window.scrollTo = ((options: ScrollToOptions) => calls.push(options.top!)) as typeof window.scrollTo;
  window.eval(KEEP_PREVIEW_SCRIPT);
  const emit = (type: string) => window.dispatchEvent(new window.Event(type));
  emit("resize");
  emit("resize");
  emit("pointerdown");
  emit("resize");
  assert.deepEqual(calls, [500, 500]);
  window.close();
});
