import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { WATCH_ACTIVITY_SCRIPT } from "../src/activity.ts";

type Flags = { draft: boolean; transfer: boolean; call: boolean; pip: boolean; media: boolean; submit: boolean };
type Message = Flags & { type: string; frame: string };
const clear = { draft: false, transfer: false, call: false, pip: false, media: false, submit: false };

function fixture(platform: "desktop" | "ios" | "android" = "android") {
  const dom = new JSDOM(
    '<form><input type="password"><input type="file"><input type="range"><textarea>Original</textarea><div contenteditable></div></form><video></video>',
    { runScripts: "outside-only", url: "https://example.com/secret" },
  );
  const { window } = dom;
  const { document } = window;
  const messages: Message[] = [];
  const receive = (message: Message) => messages.push(JSON.parse(JSON.stringify(message)));
  // Desktop Chromium evaluates with page globals present. Never pass page activity to a
  // page-defined callback or use a page function in place of the host's lexical bridge.
  Object.defineProperty(window, "reportActivity", { value: () => assert.fail("page callback called") });
  Object.defineProperty(window, "watchPageActivity", { value: () => assert.fail("page installer called") });
  if (platform === "android") Object.defineProperty(window, "post", { value: receive });
  if (platform === "ios") Object.defineProperty(window, "webkit", { value: { messageHandlers: { bayActivity: { postMessage: receive } } } });
  const source =
    platform === "desktop"
      ? readFileSync(new URL("../../../crates/core/bay-core/src/activity.js", import.meta.url), "utf8") + "\nwatchPageActivity(null);"
      : WATCH_ACTIVITY_SCRIPT;
  const install = () => vm.runInContext(`(() => { ${source} })()`, dom.getInternalVMContext());
  const read = (): Flags => JSON.parse(vm.runInContext("JSON.stringify(window.__bayActivity.read())", dom.getInternalVMContext()));
  const emit = (target: EventTarget, type: string) => target.dispatchEvent(new window.Event(type, { bubbles: true, cancelable: true }));
  install();
  return { messages, document, window, install, emit, read };
}

test("both phone bridges receive flags only, re-install synchronizes without duplicate listeners", () => {
  for (const platform of ["ios", "android"] as const) {
    const { messages, document, window, emit, install } = fixture(platform);
    const { frame } = messages[0]!;
    const blank = { type: "activity", frame, ...clear };
    assert.ok(frame);
    assert.deepEqual(messages, [blank]);
    install();
    const input = document.querySelector("input")!;
    input.value = "do not send";
    emit(input, "input");
    input.value += " another character";
    emit(input, "input");
    assert.deepEqual(messages, [blank, blank, { ...blank, draft: true }]);
    emit(window, "pagehide");
    assert.deepEqual(messages.at(-1), blank);
    emit(window, "pageshow");
    assert.deepEqual(messages.at(-1), { ...blank, draft: true });
    input.value = "";
    emit(input, "input");
    assert.deepEqual(messages.at(-1), blank);
  }
});

test("blurred contenteditable drafts block sleep until successful submission on desktop and mobile", async () => {
  for (const platform of ["desktop", "ios", "android"] as const) {
    const { document, emit, messages, read } = fixture(platform);
    const editor = document.querySelector("div")!;
    const form = document.querySelector("form")!;
    assert.deepEqual(read(), clear);
    editor.textContent = "unfinished";
    emit(editor, "input");
    emit(editor, "blur");
    assert.equal(read().draft, true);
    form.addEventListener("submit", (event) => event.preventDefault(), { once: true });
    emit(form, "submit");
    await Promise.resolve();
    assert.deepEqual(read(), { ...clear, draft: true, submit: true });
    emit(form, "submit");
    await Promise.resolve();
    assert.deepEqual(read(), { ...clear, submit: true });
    emit(editor, "input");
    assert.equal(read().draft, true);
    if (platform === "desktop") assert.deepEqual(messages, []);
    else assert.doesNotMatch(JSON.stringify(messages), /unfinished|secret/);
  }
});

test("file selection, a live stream and picture-in-picture independently protect the page", () => {
  const { document, emit, messages } = fixture();
  const video = document.querySelector("video")!;
  const file = document.querySelector('input[type="file"]')!;
  const files = [{ name: "private.pdf" }];
  Object.defineProperty(file, "files", { value: files });
  emit(file, "change");
  assert.equal(messages.at(-1)?.transfer, true);
  const stream = { active: true };
  Object.defineProperty(video, "srcObject", { value: stream });
  emit(video, "play");
  assert.equal(messages.at(-1)?.call, true);
  Object.defineProperty(document, "pictureInPictureElement", { value: video, configurable: true });
  emit(video, "enterpictureinpicture");
  const { frame } = messages[0]!;
  assert.deepEqual(messages.at(-1), { type: "activity", frame, ...clear, transfer: true, call: true, pip: true });
  stream.active = false;
  files.pop();
  Object.defineProperty(document, "pictureInPictureElement", { value: null });
  emit(video, "leavepictureinpicture");
  assert.deepEqual(messages.at(-1), { type: "activity", frame, ...clear });
  assert.doesNotMatch(JSON.stringify(messages), /private.pdf/);
});

test("audible iframe playback protects a tab but a silent autoplay preview does not", () => {
  const { document, emit, messages } = fixture("ios");
  const video = document.querySelector("video")!;
  Object.defineProperty(video, "paused", { value: false });
  video.muted = true;
  emit(video, "playing");
  assert.equal(messages.at(-1)?.media, false);
  video.muted = false;
  emit(video, "volumechange");
  assert.equal(messages.at(-1)?.media, true);
  video.muted = true;
  emit(video, "volumechange");
  assert.equal(messages.at(-1)?.media, false);
});

test("late installation protects pre-existing edits without treating implicit defaults as drafts", () => {
  for (const html of [
    "<div contenteditable>unfinished</div>",
    "<select><option>A</option><option>B</option></select>",
    '<input type="range">',
    '<input type="color">',
  ]) {
    const dom = new JSDOM(html, { runScripts: "outside-only" });
    const doc = dom.window.document;
    const field = doc.body.firstElementChild!;
    if (field instanceof dom.window.HTMLSelectElement) field.selectedIndex = 1;
    if (field instanceof dom.window.HTMLInputElement) field.value = field.type === "color" ? "#ffffff" : "75";
    const source = readFileSync(new URL("../../../crates/core/bay-core/src/activity.js", import.meta.url), "utf8");
    assert.equal(vm.runInContext(source + "\nwatchPageActivity(null); window.__bayActivity.read().draft", dom.getInternalVMContext()), true);
    dom.window.close();
  }
  const { document, read } = fixture("desktop");
  document.body.insertAdjacentHTML("beforeend", "<select><option>A</option><option>B</option></select>");
  assert.equal(read().draft, false);
});
