import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("./page_interactions.js", import.meta.url), "utf8");

// A main frame, virtual clock and explicit intersection deliveries. No page
// launches, actual media permissions, timers or operating-system input.
function page({ native = true, releaseByDefault = false, webkit = false } = {}) {
  let now = 0,
    next = 0,
    observer,
    captured,
    defer = releaseByDefault;
  const events = [],
    timers = new Map(),
    messages = [],
    calls = [];
  function listen(name, callback, { signal } = {}) {
    events.push({ name, callback, signal });
  }
  const target = {
    isConnected: true,
    closest: () => null,
    hasPointerCapture: (id) => captured === id,
    releasePointerCapture: () => {
      captured = null;
    },
    setPointerCapture: (id) => {
      captured = id;
    },
  };
  const video = {
    ...target,
    paused: false,
    volume: 1,
    videoWidth: 640,
    readyState: 4,
    currentSrc: "a",
    hasAttribute: () => false,
    async requestPictureInPicture() {
      calls.push("open");
      document.pictureInPictureElement = video;
    },
  };
  const videos = [video];
  const document = {
    addEventListener: listen,
    querySelectorAll: () => videos,
    hasFocus: () => true,
    pictureInPictureEnabled: true,
    elementFromPoint: () => target,
    async exitPictureInPicture() {
      calls.push("exit");
      leave();
    },
  };
  const window = {
    addEventListener: listen,
    removeEventListener(name, callback) {
      const index = events.findIndex((e) => e.name === name && e.callback === callback);
      if (index >= 0) events.splice(index, 1);
    },
  };
  const location = { href: "https://site.test/watch" };
  const later = (callback, ms) => {
    timers.set(++next, { callback, time: now + ms });
    return next;
  };
  async function tick(ms) {
    now += ms;
    for (const [id, timer] of timers) {
      if (timer.time <= now) {
        timers.delete(id);
        timer.callback();
      }
    }
    await new Promise(setImmediate);
  }
  const world = {
    window,
    document,
    location,
    AbortController,
    performance: { now: () => now },
    setTimeout: later,
    clearTimeout: (id) => timers.delete(id),
    requestAnimationFrame: (cb) => later(cb, 16),
    cancelAnimationFrame: (id) => timers.delete(id),
    getComputedStyle: () => ({ cursor: "default" }),
    IntersectionObserver: class {
      constructor(callback, { threshold }) {
        assert.equal(threshold[0], 0.55);
        observer = this;
        this.deliver = callback;
      }
      observe(v) {
        this.video = v;
      }
      unobserve() {
        this.video = null;
      }
      disconnect() {
        this.video = null;
      }
    },
    post(kind, json) {
      if (kind === "pageInteractions") messages.push(JSON.parse(json));
    },
    native: native
      ? (action) => {
          calls.push(action);
          if (action === "menuOnRelease") defer = true;
          if (action === "restoreMenu") defer = releaseByDefault;
        }
      : undefined,
  };
  function install(scroll = true, drag = true, epoch = 7, occupied = false) {
    world.config = { epoch, scroll, drag, occupied, webkit, slop: 16 };
    runInNewContext(`(function(post, pageInput) { "use strict";\n${source}\n})(post, native)`, world);
  }
  function emit(name, fields = {}) {
    const event = {
      pointerType: "mouse",
      pointerId: 1,
      isTrusted: true,
      button: 2,
      target,
      buttons: name === "pointerup" ? 0 : 2,
      clientX: 125,
      clientY: 70,
      preventDefault() {
        this.defaultPrevented = true;
      },
      stopImmediatePropagation() {},
      ...fields,
    };
    for (const e of events) if (e.name === name && !e.signal?.aborted) e.callback(event);
    return !!event.defaultPrevented;
  }
  function leave() {
    document.pictureInPictureElement = null;
    emit("leavepictureinpicture", { target: video });
  }
  function ratio(intersectionRatio, scroll = true) {
    if (scroll) {
      emit("wheel");
      emit("scroll");
    }
    if (observer?.video) observer.deliver([{ target: observer.video, intersectionRatio }]);
  }
  install();
  return {
    install,
    document,
    video,
    videos,
    ratio,
    tick,
    emit,
    calls,
    messages,
    leave,
    location,
    outcomes: () => messages.map((m) => m.outcome),
    phases: () => messages.map((m) => m.phase),
    deferred: () => defer,
    captured: () => captured,
  };
}

test("a previously visible player has to stay below 55% for 250 ms after scrolling", async () => {
  const p = page();
  p.ratio(0);
  await p.tick(500);
  p.ratio(0.55);
  p.ratio(0.54);
  await p.tick(249);
  p.ratio(1);
  await p.tick(500);
  assert.deepEqual(p.calls, []);
  p.ratio(0.5);
  await p.tick(250);
  assert.deepEqual(p.calls, ["scrollPip", "open"]);
  p.ratio(0.6);
  await p.tick(249);
  assert.deepEqual(p.outcomes(), ["opened"]);
  await p.tick(1);
  assert.deepEqual(p.outcomes(), ["opened", "returned"]);
  assert.equal(p.calls.at(-1), "exit");
});

test("layout changes, hidden pages, other players, calls, fullscreen and opt-outs do not float", async () => {
  for (const change of [
    (p) => {
      p.document.hidden = true;
    },
    (p) => {
      p.document.fullscreenElement = {};
    },
    (p) => {
      p.video.srcObject = {};
    },
    (p) => {
      p.video.disablePictureInPicture = true;
    },
    (p) => {
      p.video.currentSrc = "other";
    },
    (p) => {
      p.video.paused = true;
    },
    (p) => {
      p.video.muted = true;
    },
    (p) => {
      p.videos.push({ ...p.video });
    },
    (p) => {
      p.document.pictureInPictureElement = {};
    },
    (p) => {
      p.video.isConnected = false;
    },
  ]) {
    const p = page();
    p.ratio(1);
    p.ratio(0.5);
    change(p);
    await p.tick(260);
    assert.deepEqual(p.calls, [], String(change));
  }
  const p = page();
  p.ratio(1, false);
  p.ratio(0.4, false);
  await p.tick(400);
  assert.deepEqual(p.calls, []);
});

test("manual windows, including a same-player reopen, are never returned", async () => {
  const p = page();
  p.document.pictureInPictureElement = p.video;
  p.ratio(1);
  p.ratio(0);
  await p.tick(300);
  p.ratio(1);
  await p.tick(300);
  assert.deepEqual(p.calls, []);
  p.document.pictureInPictureElement = null;
  p.ratio(0);
  await p.tick(300);
  p.leave();
  p.document.pictureInPictureElement = p.video;
  p.ratio(1);
  await p.tick(300);
  p.document.pictureInPictureElement = null;
  p.ratio(0);
  await p.tick(300);
  assert.deepEqual(p.outcomes(), ["opened", "dismissed"]);
  assert.deepEqual(p.calls, ["scrollPip", "open"]);
});

test("a rejected request cannot loop or re-arm for the same source", async () => {
  const p = page();
  p.video.requestPictureInPicture = async () => {
    throw new Error("denied");
  };
  for (let i = 0; i < 3; i++) {
    p.ratio(1);
    p.ratio(0);
    await p.tick(300);
  }
  assert.deepEqual(p.outcomes(), ["denied"]);
  p.video.currentSrc = "b";
  p.emit("playing");
  p.ratio(1);
  p.ratio(0);
  await p.tick(300);
  assert.deepEqual(p.outcomes(), ["denied", "denied"]);
});

// A page whose video asked for picture in picture and still waits for the answer.
async function pendingRequest() {
  const p = page();
  let resolve;
  p.video.requestPictureInPicture = () =>
    new Promise((done) => {
      resolve = done;
    });
  p.ratio(1);
  p.ratio(0);
  await p.tick(300);
  return { p, resolve };
}

test("stopping a pending observer returns its own late window and disconnects", async () => {
  const { p, resolve } = await pendingRequest();
  p.install(false, false);
  p.document.pictureInPictureElement = p.video;
  resolve();
  await p.tick(0);
  assert.deepEqual(p.outcomes(), ["opened", "returned"]);
  p.ratio(1);
  p.ratio(0);
  await p.tick(300);
  assert.equal(p.calls.filter((x) => x === "exit").length, 1);
});

test("press-menu and release-menu hosts each deliver one native jittery click", () => {
  for (const releaseByDefault of [false, true]) {
    const p = page({ releaseByDefault });
    for (let i = 0; i < 2; i++) {
      assert.equal(p.emit("pointerdown"), false);
      assert.equal(p.deferred(), true);
      p.emit("pointermove", { clientX: 117 });
      assert.equal(p.emit("pointerup", { clientX: 132 }), false);
      assert.equal(p.emit("contextmenu"), false);
      assert.equal(p.deferred(), releaseByDefault);
    }
    assert.deepEqual(p.phases(), ["start", "end", "start", "end"]);
    assert.equal(p.messages[1].left, 8);
  }
});

test("drag measures both directions, suppresses only the release menu, and never dispatches early", async () => {
  for (const dx of [-95, 90]) {
    const p = page();
    p.emit("pointerdown");
    p.emit("pointermove", { clientX: 125 + dx });
    await p.tick(16);
    assert.deepEqual(p.phases(), ["start", "move"]);
    assert.equal(p.captured(), 1);
    p.emit("pointerup", { clientX: 125 + dx });
    assert.deepEqual(p.phases(), ["start", "move", "end"]);
    assert.deepEqual(p.messages.at(-1), {
      epoch: 7,
      phase: "end",
      dx,
      left: Math.max(0, -dx),
      right: Math.max(0, dx),
      vertical: 0,
    });
    assert.equal(p.captured(), null);
    assert.equal(p.emit("contextmenu"), true);
    assert.equal(p.emit("contextmenu"), false);
    p.emit("pointerdown");
    p.emit("pointerup");
    assert.equal(p.emit("contextmenu"), false);
  }
});

test("Escape, missed releases, navigation and release outside the original page cancel", async () => {
  for (const cancel of [
    (p) => p.emit("keydown", { key: "Escape" }),
    (p) => p.emit("pointercancel"),
    (p) => p.emit("pointermove", { buttons: 0 }),
    (p) => p.emit("lostpointercapture"),
    (p) => {
      p.location.href += "/next";
    },
    (p) => {
      p.document.elementFromPoint = () => null;
    },
    (p) => p.install(false, false),
    (p) => p.install(true, true, 8),
    (p) => p.tick(10001),
  ]) {
    const p = page();
    p.emit("pointerdown");
    p.emit("pointermove", { clientX: 55 });
    await cancel(p);
    p.emit("pointerup", { clientX: 45 });
    await p.tick(50);
    assert.equal(p.phases().at(-1), "cancel", String(cancel));
    assert.equal(p.phases().includes("end"), false);
    assert.equal(p.deferred(), false);
  }
});

test("editors, maps, modified or synthetic presses and unsupported hosts keep the page's input", () => {
  for (const fields of [
    { ctrlKey: true },
    { shiftKey: true },
    { button: 0 },
    { isTrusted: false },
    { pointerType: "pen" },
    { target: { isContentEditable: true } },
    ...["canvas", ".leaflet-container", ".gm-style", ".mapboxgl-map"].map((term) => ({
      target: { closest: (selectors) => selectors.includes(term) },
    })),
  ]) {
    const p = page();
    p.emit("pointerdown", fields);
    assert.deepEqual(p.calls, []);
    assert.deepEqual(p.messages, []);
  }
  const p = page({ native: false });
  p.emit("pointerdown");
  p.emit("pointerup");
  assert.equal(p.emit("contextmenu"), false);
  assert.deepEqual(p.messages, []);
});

test("Escape cancels a Windows release menu without suppressing the next right click", () => {
  const p = page({ releaseByDefault: true });
  p.emit("pointerdown");
  p.emit("pointermove", { clientX: 42 });
  assert.equal(p.emit("keydown", { key: "Escape" }), true);
  assert.equal(p.captured(), null);
  p.emit("pointerup");
  assert.equal(p.emit("contextmenu"), true);
  p.emit("pointerdown");
  p.emit("pointerup");
  assert.equal(p.emit("contextmenu"), false);
  assert.deepEqual(p.phases(), ["start", "cancel", "start", "end"]);
});

test("a cached page is inert until the host supplies a new document epoch", async () => {
  const p = page();
  p.ratio(1);
  p.ratio(0);
  p.emit("pagehide");
  p.emit("pointerdown");
  await p.tick(300);
  assert.deepEqual(p.messages, []);
  p.install(true, true, 8);
  p.emit("pointerdown");
  assert.deepEqual(p.messages, [{ phase: "start", epoch: 8 }]);
});

test("a manual replacement while the request is settling is not claimed", async () => {
  const { p, resolve } = await pendingRequest();
  p.leave();
  p.document.pictureInPictureElement = p.video;
  resolve();
  await p.tick(0);
  p.ratio(1);
  await p.tick(300);
  assert.deepEqual(p.outcomes(), ["dismissed"]);
  assert.equal(p.calls.includes("exit"), false);
});

test("a host that dispatched the context menu early keeps that menu and never navigates", () => {
  const p = page();
  p.emit("pointerdown");
  assert.equal(p.emit("contextmenu"), false);
  p.emit("pointerup", { clientX: 10 });
  assert.deepEqual(p.phases(), ["start", "cancel"]);
});

test("an old single-argument Chromium wrapper cannot claim the native hook via a page global", () => {
  const rust = readFileSync(new URL("./page_interactions.rs", import.meta.url), "utf8");
  const probe = JSON.parse(rust.match(/pub const INPUT_PROBE: &str =\s*(".*");/)[1]);
  const results = [];
  const world = { post: (kind, text) => results.push([kind, text]), pageInput: () => {} };
  runInNewContext(`(function(post){'use strict';\n${probe}\n})(post)`, world);
  runInNewContext(`(function(post, pageInput){'use strict';\n${probe}\n})(post, pageInput)`, world);
  assert.deepEqual(results, [
    ["result", "no"],
    ["result", "yes"],
  ]);
});

test("unsupported Chromium stays inert and WebKit uses only its own media permissions", async () => {
  for (const webkit of [false, true]) {
    const p = page({ native: false, webkit });
    p.ratio(1);
    p.ratio(0);
    await p.tick(300);
    p.emit("pointerdown");
    assert.deepEqual(p.calls, webkit ? ["open"] : []);
    assert.deepEqual(p.outcomes(), webkit ? ["opened"] : []);
  }
});

test("host-reported PiP in a child frame blocks a pending request without closing that window", async () => {
  const p = page();
  p.ratio(1);
  p.ratio(0);
  p.install(true, true, 7, true);
  await p.tick(300);
  assert.deepEqual(p.calls, []);
  p.install(true, true, 7, false);
  p.ratio(1);
  p.ratio(0);
  await p.tick(300);
  p.install(true, true, 7, true);
  p.ratio(1);
  await p.tick(300);
  assert.deepEqual(p.outcomes(), ["opened", "returned"]);
});
