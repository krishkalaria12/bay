import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { WATCH_READING_SCRIPT } from "../src/reading.ts";

const url = "https://example.com/story";
const mark = { entry: "first", slot: 0, restored: false, fraction: 0.5, paragraph: 1, offset: 0.1, article: true };

function fixture(nativeIndex = 0, key: string | null = mark.entry) {
  const dom = new JSDOM("<article><p>First</p><p>Reading here</p></article>", { url, runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  for (let index = 0; index < 4; index++) window.history.pushState({}, "", url);
  const messages: (typeof mark)[] = [];
  const pending = new Map<number, () => void>();
  let timer = 0;
  let height = 2400;
  let anchor = 1000;
  let y = 0;
  const paragraph = document.querySelectorAll("p")[1]!;
  Object.defineProperties(document, {
    scrollingElement: { get: () => ({ scrollHeight: height }) },
    elementFromPoint: { value: () => paragraph },
  });
  Object.defineProperties(paragraph, {
    getBoundingClientRect: { value: () => ({ top: anchor - y }) },
    getClientRects: { value: () => [{}] },
  });
  Object.defineProperties(window, {
    innerHeight: { value: 400 },
    scrollY: { get: () => y },
    scrollTo: {
      value: ({ top }: { top: number }) => {
        y = top;
      },
    },
    post: { value: (message: typeof mark) => messages.push(message) },
    navigation: { value: key === null ? undefined : { currentEntry: { key } } },
    setTimeout: {
      value: (fn: () => void) => {
        pending.set(++timer, fn);
        return timer;
      },
    },
    clearTimeout: { value: (id: number) => pending.delete(id) },
  });
  const install = (saved: (typeof mark)[], disabled = false) => {
    const options = JSON.stringify({ saved, url, disabled });
    vm.runInContext(`(() => { ${withArgs(WATCH_READING_SCRIPT, { options, nativeIndex })} })()`, dom.getInternalVMContext());
  };
  const tick = () => {
    const ready = new Map(pending);
    pending.clear();
    for (const fn of ready.values()) fn();
  };
  const emit = (type: string) => window.dispatchEvent(new window.Event(type));
  return {
    install,
    emit,
    tick,
    messages,
    y: () => y,
    scroll: (top: number) => {
      y = top;
      emit("scroll");
    },
    layout: (size: number, top: number) => {
      height = size;
      anchor = top;
    },
    rotate: () => {
      window.innerWidth = 680;
      emit("resize");
    },
  };
}

test("an entry waits for stable layout and follows its visible paragraph after rotation", () => {
  const page = fixture();
  page.install([mark]);
  page.tick();
  page.layout(3000, 1400);
  page.tick();
  assert.equal(page.y(), 0);
  page.tick();
  assert.equal(page.y(), 1360);
  page.tick();
  assert.equal(page.messages[0]?.fraction, 1360 / 2600);
  assert.equal(page.messages[0]?.paragraph, 1);
  page.layout(2200, 1000);
  page.rotate();
  page.tick();
  page.tick();
  assert.equal(page.y(), 960);
});

test("touch immediately cancels a deferred restore, and disabling removes listeners", () => {
  const page = fixture();
  page.install([mark]);
  page.emit("touchstart");
  page.scroll(300);
  page.tick();
  page.tick();
  assert.equal(page.y(), 300);
  assert.equal(page.messages[0]?.fraction, 0.15);
  page.install([], true);
  page.scroll(400);
  page.tick();
  assert.equal(page.messages.length, 1);
});

test("short pages lose the marker and duplicate navigation reports do not add listeners", () => {
  const page = fixture();
  page.layout(550, 15);
  page.install([]);
  page.install([]);
  page.scroll(100);
  page.tick();
  assert.equal(page.messages.length, 1);
  assert.equal(page.messages[0]?.fraction, 0);
});

test("WebKit without the Navigation API uses the native cursor, not the history size", () => {
  const page = fixture(2, null);
  page.install([
    { ...mark, entry: "native-3", slot: 3, offset: 0.4 },
    { ...mark, entry: "native-2", slot: 2 },
  ]);
  page.tick();
  page.tick();
  assert.equal(page.y(), 960);
});

test("a reconstructed multi-entry session recovers only its matching slot when entry keys change", () => {
  for (const restored of [true, false]) {
    const page = fixture(1, "fresh");
    page.install([
      { ...mark, restored, slot: 3, offset: 0.4 },
      { ...mark, restored, slot: 1 },
    ]);
    page.tick();
    page.tick();
    assert.equal(page.y(), restored ? 960 : 0);
  }
});
