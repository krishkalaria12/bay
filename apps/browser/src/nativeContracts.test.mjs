import assert from "node:assert/strict";
import { test } from "node:test";
import { assertNativeStub } from "./test-native-stub.mjs";

test("injected native stubs reject wrong method and constant shapes", () => {
  assert.throws(() => assertNativeStub("BayApp", { apiVersion: "8" }, { partial: true }), /apiVersion must be number/);
  assert.throws(() => assertNativeStub("BayShell", { openWindow: null }, { partial: true }), /openWindow must be a function/);
  assert.throws(() => assertNativeStub("BayApp", {}), /must be a function/);
  assert.throws(() => assertNativeStub("BayUnknown", {}), /Unknown native stub/);
  const stub = { openWindow: async () => {} };
  assert.equal(assertNativeStub("BayShell", stub, { partial: true }), stub);
});
