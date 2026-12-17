import assert from "node:assert/strict";
import test from "node:test";
import { JSDOM } from "jsdom";
import { KEEP_PREVIEW_SCRIPT } from "../src/preview.ts";

test("preview promotion holds the offset through resizing and yields to a touch", () => {
  const { window } = new JSDOM("", { runScripts: "outside-only", pretendToBeVisual: true });
  const calls: number[] = [];
  Object.defineProperty(window, "scrollY", { value: 500, writable: true });
  window.scrollTo = ((options: ScrollToOptions) => {
    calls.push(options.top!);
    window.scrollY = options.top!;
  }) as typeof window.scrollTo;
  window.eval(KEEP_PREVIEW_SCRIPT);
  const emit = (type: string) => window.dispatchEvent(new window.Event(type));
  emit("resize");
  window.scrollY = 450;
  emit("resize");
  window.scrollY = 448;
  emit("scroll");
  emit("scroll");
  emit("pointerdown");
  window.scrollY = 600;
  emit("scroll");
  emit("resize");
  assert.deepEqual(calls, [500, 500]);
  window.close();
});

test("a delayed mount corrects a silent viewport shift but never undoes user input", () => {
  const { window } = new JSDOM("", { runScripts: "outside-only", pretendToBeVisual: true });
  Object.defineProperty(window, "scrollY", { value: 500, writable: true });
  window.scrollTo = ((options: ScrollToOptions) => {
    window.scrollY = options.top!;
  }) as typeof window.scrollTo;
  const timers = new Map<number, { delay: number; run: () => void }>();
  let next = 0;
  window.setTimeout = ((run: () => void, delay: number) => {
    timers.set(++next, { run, delay });
    return next;
  }) as typeof window.setTimeout;
  window.clearTimeout = (id) => {
    if (id !== undefined) timers.delete(id);
  };
  const mount = () => window.eval("(() => { const args = { mounted: true }; " + KEEP_PREVIEW_SCRIPT + " })()");
  window.eval(KEEP_PREVIEW_SCRIPT);
  // The host is busy for a second, then Android lays out the same document in a larger view.
  for (const timer of timers.values()) if (timer.delay <= 1000) timer.run();
  window.scrollY = 440;
  mount();
  assert.equal(window.scrollY, 500);
  assert.deepEqual(
    [...timers.values()].map((timer) => timer.delay),
    [750],
  );
  window.dispatchEvent(new window.Event("touchstart"));
  window.scrollY = 600;
  mount();
  assert.equal(window.scrollY, 600);
  assert.equal(timers.size, 0);
  window.close();
});

test("viewport changes after mount are corrected until interaction or navigation", () => {
  const { window } = new JSDOM("", { runScripts: "outside-only", pretendToBeVisual: true });
  const viewport = new window.EventTarget();
  Object.defineProperty(window, "visualViewport", { value: viewport });
  Object.defineProperty(window, "scrollY", { value: 500, writable: true });
  window.scrollTo = ((options: ScrollToOptions) => {
    window.scrollY = options.top!;
  }) as typeof window.scrollTo;
  const mount = () => window.eval("(() => { const args = { mounted: true }; " + KEEP_PREVIEW_SCRIPT + " })()");
  window.eval(KEEP_PREVIEW_SCRIPT);
  mount();
  window.scrollY = 450;
  viewport.dispatchEvent(new window.Event("resize"));
  assert.equal(window.scrollY, 500);
  window.dispatchEvent(new window.Event("pagehide"));
  window.scrollY = 100;
  viewport.dispatchEvent(new window.Event("scroll"));
  assert.equal(window.scrollY, 100);

  // Input before the native layout callback also cancels the pending restoration.
  window.eval(KEEP_PREVIEW_SCRIPT);
  window.dispatchEvent(new window.Event("touchstart"));
  window.scrollY = 250;
  mount();
  assert.equal(window.scrollY, 250);
  window.close();
});
