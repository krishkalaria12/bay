import assert from "node:assert/strict";
import test from "node:test";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { ELEMENT_RULES } from "../src/elementRules.ts";
import { EDIT_ELEMENTS_SCRIPT, HIDE_ELEMENTS_SCRIPT, START_PICKER_SCRIPT, STOP_PICKER_SCRIPT } from "../src/picker.ts";
import { pickerScript, previewScript } from "../../../crates/app/bay-runtime/assets/pickerScript.ts";

function page(html: string, host = "example.com") {
  const { window } = new JSDOM(html, { url: "https://" + host, runScripts: "outside-only" });
  const { document } = window;
  window.CSS = { escape: (id: string) => id };
  const messages: unknown[][] = [];
  window.post = (...args: unknown[]) => messages.push(args);
  const run = (script: string) => window.eval("(() => {" + script + "\n})()");
  const elements = run(ELEMENT_RULES + "\nreturn elements;");
  const install = (rules: string[]) => run(withArgs(HIDE_ELEMENTS_SCRIPT, { rules, selectors: [], host }));
  return { document, window, elements, run, install, messages };
}

test("an ad replaced by a cart item stays visible, even if its DOM node is recycled", async () => {
  const f = page("<main><div class='slot'>Sponsored</div><div class='slot'>Cart</div></main>");
  const slot = f.document.querySelector(".slot")!;
  const rule = JSON.stringify(f.elements.capture(slot, "main > div:first-child"));
  assert.match(rule, /Sponsored/);
  assert.equal(f.install([rule]), 1);
  assert.equal(slot.style.display, "none");
  slot.textContent = "Cart";
  await Promise.resolve();
  assert.equal(slot.style.display, "");
  const reordered = page("<main><div class='slot'>Cart</div><div class='slot'>Sponsored</div></main>");
  assert.equal(reordered.install([rule, "main > div:first-child", ".slot", "{broken"]), 0);
  assert.equal(reordered.elements.inspect(rule), false);
  assert.equal(reordered.document.querySelector(".slot")!.style.display, "");
});

test("ambiguous and foreign rules pause, preview and restore affect only the chosen item", async () => {
  const html = "<div id='ad' style='display:flex!important'>Promo</div><footer id='more'>More</footer>";
  const f = page(html);
  const ad = f.document.querySelector("#ad")!;
  const more = f.document.querySelector("#more")!;
  const capture = (el: Element) => JSON.stringify(f.elements.capture(el, "#" + el.id));
  const one = capture(ad);
  const two = capture(more);
  assert.equal(f.install(["#ad"]), 0);
  assert.equal(f.install([JSON.stringify({ ...JSON.parse(one), legacy: true, fingerprint: "0000000000000000" })]), 0);
  assert.equal(page(html, "other.com").install([one, two]), 0);
  assert.equal(f.install([one, two]), 2);
  assert.equal(f.elements.inspect(one), true);
  assert.equal(ad.style.display, "flex");
  assert.equal(more.style.display, "none");
  f.elements.close();
  assert.equal(ad.style.display, "none");
  const duplicate = f.document.createElement("div");
  duplicate.id = "ad";
  f.document.body.append(duplicate);
  await Promise.resolve();
  assert.equal(ad.style.display, "flex");
  assert.equal(duplicate.style.display, "");
  assert.equal(f.elements.inspect(one), false);
  duplicate.remove();
  await Promise.resolve();
  assert.equal(ad.style.display, "none");
  assert.equal(f.install([two]), 1);
  assert.equal(ad.style.getPropertyPriority("display"), "important");
  assert.equal(more.style.display, "none");
  assert.equal(f.install([]), 0);
  assert.equal(more.style.display, "");
});

test("forms and editable ancestors never contribute user values to labels or fingerprints", () => {
  const capture = (text: string) => {
    const f = page(
      '<form id="f"><input id="i" value="' + text + '"><textarea id="t">' + text + '</textarea><div contenteditable><b id="b">' + text + "</b></div></form>",
    );
    return ["f", "i", "t", "b"].map((id) => JSON.stringify(f.elements.capture(f.document.getElementById(id), "#" + id)));
  };
  assert.deepEqual(capture("private"), capture("different"));
  assert.doesNotMatch(JSON.stringify(capture("private")), /private/);
});

function sidebar() {
  const f = page('<aside id="sidebar" style="width:120px!important;height:180px">News</aside>');
  const node = f.document.querySelector("aside")!;
  // jsdom does not lay out boxes. Model a border box at (10,20) with CSS translate.
  node.getBoundingClientRect = () => {
    const [x, y] = node.style.translate.split(" ").map(parseFloat);
    return new f.window.DOMRect(10 + (x || 0), 20 + (y || 0), parseFloat(node.style.width), parseFloat(node.style.height));
  };
  f.document.elementFromPoint = () => node;
  f.window.innerWidth = 400;
  f.window.innerHeight = 720;
  return { ...f, node };
}

test("mobile handles, precise adjustments, cancel, save, rotation, reload and reset", () => {
  const f = sidebar();
  f.run(START_PICKER_SCRIPT);
  const picker = f.window[Symbol.for("bay.picker")];
  const edit = (op: string, delta = 0) => f.run(withArgs(EDIT_ELEMENTS_SCRIPT, { op, delta, selector: picker.selector, labels: ["Move", "Resize"] }));
  picker.pick(f.node);
  assert.equal(edit("begin"), true);
  assert.equal(edit("preview"), false);
  assert.equal(edit("width", 2), false);
  assert.equal(edit("width", 1), true);
  assert.equal(f.node.style.width, "121px");
  assert.equal(edit("clear"), true);
  assert.equal(f.node.style.width, "120px");
  picker.pick(f.node);
  edit("begin");
  const [move, resize] = picker.root.querySelectorAll("button");
  for (const handle of [move, resize]) {
    handle.setPointerCapture = () => {};
    handle.onpointerdown({ preventDefault() {}, clientX: 0, clientY: 0 });
    handle.onpointermove({ clientX: 40, clientY: 20 });
    handle.onlostpointercapture();
  }
  edit("height", -1);
  const rule = JSON.stringify(edit("save"));
  assert.equal(JSON.parse(rule).layout.width, 160);
  assert.equal(JSON.parse(rule).layout.height, 199);
  assert.equal(JSON.parse(rule).layout.x, 40);
  assert.equal(picker.editing, false);
  assert.equal(picker.current, null);
  assert.equal(picker.root.querySelectorAll("button").length, 0);
  assert.equal(f.install([rule]), 1);
  assert.equal(f.node.style.width, "160px");
  f.install([]);
  assert.equal(f.node.style.width, "120px");
  f.run(STOP_PICKER_SCRIPT);
  assert.equal(f.node.style.translate, "");
  const reload = sidebar();
  assert.equal(reload.install([rule]), 1);
  assert.equal(reload.node.style.width, "160px");
  const resizePage = (width: number, height: number) => {
    reload.window.innerWidth = width;
    reload.window.innerHeight = height;
    reload.window.dispatchEvent(new reload.window.Event("resize"));
  };
  resizePage(720, 400);
  assert.equal(reload.node.style.width, "120px");
  resizePage(180, 720);
  assert.equal(reload.node.style.translate, "");
  resizePage(400, 720);
  assert.equal(reload.node.style.width, "160px");
  reload.install([]);
  assert.equal(reload.node.style.width, "120px");
  assert.equal(reload.node.style.getPropertyPriority("width"), "important");
  assert.equal(reload.node.style.height, "180px");
  assert.equal(reload.node.style.translate, "");
});

test("desktop picker bundles the same matcher and reports previews with their generation", () => {
  const f = sidebar();
  const rule = JSON.stringify(f.elements.capture(f.node, "#sidebar"));
  f.install([rule]);
  f.run(previewScript(rule, "review"));
  assert.equal(f.node.style.display, "");
  assert.deepEqual(JSON.parse(String(f.messages[0][1])), { type: "preview", pickerId: "review", shown: true });
  f.run(pickerScript("layout", "layout-1"));
  assert.equal(f.node.style.display, "none");
  assert.ok(f.document.querySelector("bay-boost-picker"));
  f.run(pickerScript(null));
  assert.equal(f.document.querySelector("bay-boost-picker"), null);
});

test("a draft stops when the target is replaced, including during an active drag", async () => {
  const f = sidebar();
  const root = f.document.createElement("div");
  assert.equal(
    f.elements.begin(f.node, "#sidebar", root, () => {}, ["Move", "Resize"]),
    true,
  );
  f.elements.step("width", 1);
  assert.equal(f.node.style.width, "121px");
  f.node.textContent = "Cart";
  await Promise.resolve();
  assert.equal(f.node.style.width, "120px");
  assert.equal(f.elements.save(), null);
  f.elements.close();
  assert.equal(root.children.length, 0);
});

test("desktop layout buttons preview a precise edit and only Save returns the scoped rule", () => {
  const f = sidebar();
  let root: ShadowRoot | undefined;
  const attach = f.window.Element.prototype.attachShadow;
  f.window.Element.prototype.attachShadow = function (options: ShadowRootInit) {
    root = attach.call(this, options);
    return root;
  };
  // Drive the picker's trusted-click callback without granting trust to page events.
  let click: (event: object) => void;
  const listen = f.window.addEventListener.bind(f.window);
  f.window.addEventListener = (type: string, handler: (event: object) => void, options: boolean) => {
    if (type === "click") click = handler;
    listen(type, handler, options);
  };
  f.run(pickerScript("layout", "current"));
  click!({ isTrusted: true, target: f.node, clientX: 12, clientY: 22, preventDefault() {}, stopImmediatePropagation() {} });
  root!.querySelector<HTMLButtonElement>('[aria-label="width plus one pixel"]')!.click();
  assert.equal(f.node.style.width, "121px");
  assert.equal(
    f.messages.some(([kind]) => kind === "boost"),
    false,
  );
  root!.querySelector<HTMLButtonElement>(".this")!.click();
  const message = JSON.parse(String(f.messages.find(([kind]) => kind === "boost")![1]));
  assert.equal(message.pickerId, "current");
  assert.equal(message.rules[0].host, "example.com");
  assert.equal(message.rules[0].layout.width, 121);
  assert.equal(f.node.style.width, "120px");
});
