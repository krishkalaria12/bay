import assert from "node:assert/strict";
import test from "node:test";
import vm from "node:vm";
import { JSDOM } from "jsdom";
import { IMAGE_BACKDROP_SCRIPT } from "../src/imageBackdrop.ts";

for (const type of ["image/png", "image/jpeg", "image/svg+xml", "text/html", "application/xhtml+xml"]) {
  test(`standalone images are detected by document type, including extensionless URLs (${type})`, () => {
    const dom = new JSDOM('<body style="background-color: pink"><img><img></body>', {
      url: type.startsWith("image/") ? "https://example.com/asset" : "https://example.com/asset.png",
      runScripts: "outside-only",
    });
    const { document } = dom.window;
    Object.defineProperty(document, "contentType", { value: type });
    for (let i = 0; i < 2; i++) vm.runInContext(IMAGE_BACKDROP_SCRIPT, dom.getInternalVMContext());
    assert.equal(document.querySelectorAll("style[data-bay-image]").length, type.startsWith("image/") ? 1 : 0);
    assert.equal(document.body.style.backgroundColor, "pink");
    dom.window.close();
  });
}

test("does not restyle an embedded image viewer", () => {
  const dom = new JSDOM("<iframe></iframe>", { runScripts: "outside-only" });
  const frame = dom.window.frames[0]!;
  Object.defineProperty(frame.document, "contentType", { value: "image/png" });
  frame.eval(IMAGE_BACKDROP_SCRIPT);
  assert.equal(frame.document.querySelector("style"), null);
  dom.window.close();
});

test("installs on a delayed root even before the generated viewer has a body", async () => {
  const dom = new JSDOM("", { runScripts: "outside-only" });
  const { document } = dom.window;
  document.documentElement.remove();
  Object.defineProperty(document, "contentType", { value: "image/png" });
  vm.runInContext(IMAGE_BACKDROP_SCRIPT, dom.getInternalVMContext());
  const root = document.createElement("html");
  document.appendChild(root);
  await Promise.resolve();
  assert.match(root.querySelector("style")?.textContent ?? "", /#242424/);
  dom.window.close();
});
