import assert from "node:assert/strict";
import test from "node:test";
import { LINK_ACTIVATION_SCRIPT } from "../src/linkActivation.ts";

test("only a matching, trusted, unconsumed new-tab link may leave the opener's Space", () => {
  const url = "https://docs.example.org/";
  const globals = {};
  let capture: (event: object) => void = () => assert.fail("missing handler");
  const document = { addEventListener: (_name: string, listener: typeof capture) => (capture = listener) };
  const run = new Function("window", "document", "args", "setTimeout", LINK_ACTIVATION_SCRIPT);
  const check = (target = url) => run(globals, document, { url: target }, () => {});
  run(globals, document, undefined, () => {});
  const anchor = { localName: "a", href: url, target: "_blank", hasAttribute: () => false };
  const click = { isTrusted: true, defaultPrevented: false, composedPath: () => [{ localName: "span" }, anchor] };
  assert.equal(check(), false);
  capture({ ...click, isTrusted: false });
  assert.equal(check(), false);
  capture({ ...click, defaultPrevented: true });
  assert.equal(check(), false);
  capture(click);
  assert.equal(check(url + "other"), false);
  capture(click);
  assert.equal(check(), true);
  assert.equal(check(), false);
});
