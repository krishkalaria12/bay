// Exercise the document-start EME bridge with a controllable clock and native-promise ordering.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const script = readFileSync(new URL("./page_script.js", import.meta.url), "utf8");
const watcher = script.slice(script.indexOf("// Protected video:"), script.indexOf("// MARK: Content blocker"));
const widevine = "com.widevine.alpha";

function page() {
  const messages = [];
  const timers = [];
  const listeners = new Map();
  const error = new DOMException("Unsupported configuration", "NotSupportedError");
  let result;
  class Navigator {
    requestMediaKeySystemAccess() {
      return result;
    }
  }
  class HTMLMediaElement {
    currentTime = 0;
    paused = true;
    emit(type, isTrusted = true) {
      if (type === "play") this.paused = false;
      if (type === "pause") this.paused = true;
      listeners.get(type)?.({ target: this, type, isTrusted });
    }
  }

  const media = new HTMLMediaElement();
  const navigator = new Navigator();
  navigator.userActivation = { isActive: true };
  const document = {
    addEventListener: (name, listener) => listeners.set(name, listener),
  };
  let time = 0;
  const window = { Navigator, setTimeout: (fn, ms) => timers.push({ at: time + ms, fn }) };
  runInNewContext(watcher, {
    window,
    document,
    navigator,
    HTMLMediaElement,
    isStr: (value) => typeof value === "string",
    FN: Function,
    apply: Reflect.apply,
    guard: (fn) => fn,
    detachedMediaWatchers: [],
    send: (kind, data) => messages.push([kind, data.status]),
  });
  return {
    media,
    messages,
    async request(system = widevine, outcome = error) {
      result = outcome ? Promise.reject(outcome) : Promise.resolve({});
      const promise = navigator.requestMediaKeySystemAccess(system, []);
      assert.equal(promise, result);
      if (outcome) await assert.rejects(promise, (reason) => reason === outcome);
      else await promise;
    },
    advance(ms = 6000) {
      const end = time + ms;
      while (timers.sort((a, b) => a.at - b.at)[0]?.at <= end) {
        const timer = timers.shift();
        time = timer.at;
        timer.fn();
      }
      time = end;
    },
  };
}

test("even a user-activated probe only updates site controls; ordinary stalls are unrelated", async () => {
  const p = page();
  await p.request();
  p.media.emit("play");
  p.media.emit("error");
  p.advance();
  assert.deepEqual(p.messages, [["drm", "unsupported"]]);
});

test("only a rejected configuration plus an encrypted attempt can trigger fallback, in either order", async () => {
  for (const early of [false, true]) {
    const p = page();
    if (early) await p.request();
    p.media.emit("encrypted");
    p.advance();
    assert.equal(
      p.messages.some(([, status]) => status === "stalled"),
      false,
    );
    p.media.emit("play");
    p.media.emit("waitingforkey");
    if (!early) await p.request();
    p.advance();
    assert.deepEqual(p.messages, [
      ["drm", "unsupported"],
      ["drm", "stalled"],
    ]);
  }
});

test("a working configuration or playback clears a refusal, even during the grace period", async () => {
  for (const success of ["playing", "access"]) {
    const p = page();
    p.media.emit("play");
    p.media.emit("encrypted");
    await p.request();
    if (success === "access") await p.request(widevine, null);
    else p.media.emit("playing");
    p.advance();
    assert.deepEqual(p.messages, [
      ["drm", "unsupported"],
      ["drm", "clear"],
    ]);
  }
});

test("pausing or replacing a stalled player withdraws an outstanding offer", async () => {
  for (const event of ["pause", "emptied"]) {
    const p = page();
    await p.request();
    p.media.emit("encrypted");
    p.media.emit("play");
    p.advance(4000);
    p.media.emit(event);
    p.media.emit("encrypted");
    p.media.emit("play");
    p.advance(2000);
    assert.deepEqual(p.messages, [["drm", "unsupported"]]);
    p.advance(4000);
    assert.deepEqual(p.messages.at(-1), ["drm", "stalled"]);
    p.media.emit(event);
    assert.deepEqual(p.messages.at(-1), ["drm", "clear"]);
  }
});

test("license waits, expired probes, synthetic events, paused and replaced media never cause moves", async () => {
  for (const reason of ["keys", "expired", "synthetic", "paused", "emptied", "progress"]) {
    const p = page();
    await p.request();
    if (reason === "expired") p.advance(60000);
    p.media.emit("play");
    p.media.emit("waitingforkey", reason !== "synthetic");
    if (reason === "keys") p.media.mediaKeys = {};
    if (reason === "paused") p.media.paused = true;
    if (reason === "emptied") p.media.emit("emptied");
    if (reason === "progress") p.media.currentTime = 1;
    p.advance();
    assert.equal(
      p.messages.some(([, status]) => status === "stalled"),
      false,
      reason,
    );
  }
});

test("unrelated keys, permissions policy, invalid calls and successful playback stay quiet", async () => {
  const p = page();
  await p.request("org.w3.clearkey");
  await p.request("com.widevine.alphabet");
  await p.request(widevine, new DOMException("", "SecurityError"));
  await p.request(widevine, new TypeError());
  await p.request(widevine, null);
  p.media.emit("play");
  p.media.emit("encrypted");
  p.advance();
  assert.deepEqual(p.messages, []);
});
