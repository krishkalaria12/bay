import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { WATCH_ACTIVITY_SCRIPT } from "../src/activity.ts";
import { withArgs } from "../src/args.ts";
import { WATCH_READING_SCRIPT } from "../src/reading.ts";

const url = "https://example.com/story";
const mark = { entry: "first", slot: 0, restored: false, fraction: 0.5, paragraph: 1, offset: 0.1, article: true };

function fixture(nativeIndex = 0, key: string | null = mark.entry, address = url, desktop = false) {
  const dom = new JSDOM("<article><p>First</p><p>Reading here</p></article>", { url: address, runScripts: "outside-only" });
  const { window } = dom;
  const { document } = window;
  for (let index = 0; index < 4; index++) window.history.pushState({}, "", address);
  const messages: (typeof mark & { row?: number; sessionOnly?: boolean })[] = [];
  const requests: string[] = [];
  const corrections: string[] = [];
  const jumps: number[] = [];
  const accept = (message: typeof mark & { type: string }) => {
    if (message.type === "reading") messages.push(message);
    if (message.type === "readingEntry") requests.push(JSON.stringify(message));
    if (message.type === "scrollCorrected") corrections.push(JSON.stringify(message));
  };
  const pending = new Map<number, () => void>();
  let timer = 0;
  let elapsed = 0;
  window.performance.now = () => elapsed;
  let height = 2400;
  let anchor = 1000;
  let y = 0;
  let paragraph = document.querySelectorAll("p")[1]!;
  const navigation = Object.assign(new window.EventTarget(), { currentEntry: { key } });
  Object.defineProperties(document, {
    scrollingElement: { get: () => ({ scrollHeight: height }) },
    elementFromPoint: { value: () => paragraph },
  });
  const position = () =>
    Object.defineProperties(paragraph, {
      getBoundingClientRect: { value: () => ({ top: anchor - y }) },
      getClientRects: { value: () => [{}] },
    });
  position();
  Object.defineProperties(window, {
    innerHeight: { value: 400 },
    scrollY: { get: () => y },
    scrollTo: {
      value: ({ top }: { top: number }) => {
        jumps.push(top);
        y = top;
      },
    },
    post: {
      value: desktop
        ? (kind: string, json: string) => {
            if (kind === "reading") accept(JSON.parse(json));
          }
        : accept,
    },
    navigation: { value: key === null ? undefined : navigation },
    setTimeout: {
      value: (fn: () => void) => {
        pending.set(++timer, fn);
        return timer;
      },
    },
    clearTimeout: { value: (id: number) => pending.delete(id) },
  });
  const install = (saved: object[], disabled = false, sessionOnly = false) => {
    const options = JSON.stringify({ saved, url: address, disabled, desktop, sessionOnly });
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
    corrections,
    requests,
    manual: () => {
      window.history.scrollRestoration = "manual";
    },
    pause: (ms: number) => {
      elapsed += ms;
    },
    pushNative: (index: number) => {
      nativeIndex = index;
      window.history.pushState({}, "", address);
    },
    entry: (key: string, index: number) => {
      nativeIndex = index;
      navigation.currentEntry.key = key;
      navigation.dispatchEvent(new window.Event("currententrychange"));
    },
    jumps,
    activity: () => vm.runInContext(`(() => { ${WATCH_ACTIVITY_SCRIPT} })()`, dom.getInternalVMContext()),
    row: () => {
      document.body.innerHTML = "<ul><li>First</li><li>Current issue</li></ul>";
      paragraph = document.querySelectorAll("li")[1]!;
      position();
    },
    navigate: () => navigation.dispatchEvent(new window.Event("navigate")),
    back: () => window.dispatchEvent(new window.PageTransitionEvent("pageshow", { persisted: true })),
    fragment: () => window.history.replaceState({}, "", "#requested"),
    advance: (ticks = 25) => {
      for (let i = 0; i < ticks; i++) tick();
    },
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
  page.advance();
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
  page.advance();
  assert.equal(page.y(), 960);
});

test("a reconstructed multi-entry session recovers only its matching slot when entry keys change", () => {
  for (const restored of [true, false]) {
    const page = fixture(1, "fresh");
    page.install([
      { ...mark, restored, slot: 3, offset: 0.4 },
      { ...mark, restored, slot: 1 },
    ]);
    page.advance();
    assert.equal(page.y(), restored ? 960 : 0);
  }
});

test("capture the visible issue before a route change and wait for its late row on Back", () => {
  for (const desktop of [false, true]) {
    const list = fixture(0, "first", url, desktop);
    list.row();
    list.install([]);
    list.scroll(960);
    list.navigate();
    assert.equal(list.messages[0]?.row, 1);
    assert.equal(list.messages[0]?.paragraph, null);
    assert.equal(list.messages[0]?.offset, 0.1);
    assert.doesNotMatch(JSON.stringify(list.messages), /Current issue/);
    const back = fixture(0, "first", url, desktop);
    back.install(list.messages);
    back.advance(8);
    assert.deepEqual(back.jumps, []);
    back.row();
    back.layout(3000, 1700);
    back.tick();
    back.layout(3000, 1850);
    back.tick();
    assert.deepEqual(back.jumps, []);
    back.advance();
    assert.deepEqual(back.jumps, [1810]);
    assert.deepEqual(back.corrections, ['{"type":"scrollCorrected"}']);
  }
});

test("a native or site-owned restore wins even if it chooses another offset", () => {
  for (const target of [959, 960, 1275]) {
    const page = fixture();
    page.install([mark]);
    page.tick();
    page.scroll(target);
    page.advance();
    assert.equal(page.y(), target);
    assert.deepEqual(page.jumps, []);
    assert.deepEqual(page.corrections, []);
  }
});

test("a fragment target is never superseded, including during pending correction", () => {
  for (const address of [url, url + "#requested"]) {
    const page = fixture(0, "first", address);
    page.install([mark]);
    page.tick();
    page.fragment();
    page.advance();
    assert.deepEqual(page.jumps, []);
  }
});

test("input during initial load or layout settlement wins", () => {
  for (const type of ["pointerdown", "keydown", "wheel", "touchstart"]) {
    for (const early of [true, false]) {
      const page = fixture();
      page.activity();
      if (early) page.emit(type);
      page.install([mark]);
      page.tick();
      if (!early) page.emit(type);
      page.advance();
      assert.deepEqual(page.jumps, []);
    }
  }
});

test("a missing row falls back at the deadline and won't chase late content forever", () => {
  const page = fixture();
  page.install([{ ...mark, paragraph: null, row: 34 }]);
  page.advance(19);
  assert.deepEqual(page.jumps, []);
  page.tick();
  assert.deepEqual(page.jumps, [1000]);
  page.layout(4800, 3200);
  page.advance();
  assert.deepEqual(page.jumps, [1000]);
});

test("a back-forward cache return reuses the last local mark once", () => {
  const page = fixture();
  page.install([]);
  page.scroll(960);
  page.emit("pagehide");
  page.scroll(0);
  page.back();
  page.install([]);
  page.advance();
  assert.deepEqual(page.jumps, [960]);
  page.emit("pagehide");
  page.scroll(960);
  page.back();
  page.advance();
  assert.deepEqual(page.jumps, [960]);
});

test("session-only Back restores the exact entry after same-URL pushState, bypassing fresh entries", () => {
  for (const desktop of [true, false]) {
    const page = fixture(0, "first", url, desktop);
    page.install([]);
    page.install([], false, true);
    page.scroll(960);
    page.navigate();
    const first = page.messages[0]!;
    assert.equal(first.sessionOnly, true);
    page.entry("second", 1);
    page.scroll(0);
    page.install([first], false, true);
    page.advance();
    assert.deepEqual(page.jumps, []);
    page.scroll(1600);
    page.navigate();
    const second = page.messages.at(-1)!;
    assert.equal(second.entry, "second");
    assert.equal(second.slot, 1);
    page.entry("first", 0);
    page.scroll(0);
    page.install([second, first], false, true);
    page.advance();
    assert.deepEqual(page.jumps, [960]);
    assert.deepEqual(page.requests, ['{"type":"readingEntry"}', '{"type":"readingEntry"}']);
    page.install([]);
    page.scroll(520);
    page.advance();
    assert.equal(page.messages.at(-1)?.sessionOnly, false);
  }
});

test("older WebKit re-reads its cursor after a same-URL push or pop without overwriting the older entry", () => {
  const page = fixture(2, null);
  page.install([], false, true);
  page.scroll(960);
  page.advance();
  assert.equal(page.messages[0]?.entry, "native-2");
  page.pushNative(3);
  page.scroll(100);
  page.advance();
  assert.equal(page.messages.length, 1);
  assert.equal(page.requests.length, 1);
  page.install(page.messages, false, true);
  page.advance();
  assert.equal(page.messages.at(-1)?.entry, "native-3");
  page.emit("popstate");
  assert.equal(page.requests.length, 2);
});

test("a manual router gets its own render turn and a throttled callback cannot jump after the deadline", () => {
  for (const delayed of [false, true]) {
    const page = fixture();
    page.manual();
    page.install([mark]);
    page.advance(5);
    assert.deepEqual(page.jumps, []);
    if (delayed) page.pause(3000);
    else page.scroll(1234);
    page.advance();
    assert.deepEqual(page.jumps, []);
  }
});

test("a frozen WebKit document resumes with its old cursor after navigating away extended history", () => {
  const page = fixture(2, null);
  page.install([], false, true);
  page.scroll(960);
  page.emit("pagehide");
  page.pushNative(3);
  page.scroll(0);
  page.back();
  page.advance();
  assert.deepEqual(page.jumps, [960]);
});
