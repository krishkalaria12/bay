import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import { transformFileSync } from "@babel/core";
import * as v from "valibot";

const require = createRequire(import.meta.url);
const filename = fileURLToPath(new URL("./colors.ts", import.meta.url));

const { code } = transformFileSync(filename, {
  cwd: fileURLToPath(new URL("../../..", import.meta.url)),
  envName: "production",
  plugins: [require.resolve("@babel/plugin-transform-modules-commonjs")],
});

// The Classic strip mounts these styles for its selected tab's body and flares. Run the actual production
// transform in a separate UI context, where ordinary JS functions cannot be called synchronously.
const uiFunctions = new WeakSet();

const onUI = (fn) => {
  uiFunctions.add(fn);

  return fn;
};

const shared = (value) => ({ get: onUI(() => value) });
const interpolation = [];

const interpolateColor = onUI((progress, range, colors) => {
  interpolation.push({ progress, range: [...range], colors: [...colors] });

  return progress === 0 ? colors[0] : colors[1];
});

function transfer(value) {
  if (v.is(v.function(), value)) {
    if (uiFunctions.has(value)) return value;

    return () => {
      throw new Error("Cannot synchronously call a non-worklet function on the UI thread");
    };
  }

  if (Array.isArray(value)) return value.map(transfer);

  if (v.is(v.record(v.string(), v.unknown()), value)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, transfer(item)]));

  return value;
}

const exports = {};

runInNewContext(code, {
  exports,
  global: { Error },
  require(name) {
    if (name === "react") return {};

    if (name === "react/compiler-runtime") return { c: (size) => Array(size).fill(Symbol.for("react.memo_cache_sentinel")) };

    if (name === "@bay/platform/motion") return { useAnimatedStyle: (worklet) => worklet, interpolateColor };

    if (name === "../../lib/windowTint") return {};

    return require(name);
  },
});

function style(color, prop) {
  const worklet = exports.useEasedColorStyle(color, prop);
  assert.ok(worklet.__workletHash, "Reanimated compiled the style into a worklet");
  const run = runInNewContext(`(${worklet.__initData.code})`);

  return JSON.parse(JSON.stringify(run.call({ __closure: transfer(worklet.__closure) })));
}

test("Classic tab fills run on the UI thread with plain theme colors", () => {
  interpolation.length = 0;
  assert.deepEqual(style("#231942", "backgroundColor"), { backgroundColor: "#231942" });
  assert.deepEqual(style("rgba(255,255,255,0.15)", "borderColor"), { borderColor: "rgba(255,255,255,0.15)" });
  assert.equal(interpolation.length, 0);
});

test("Classic tab fills read shared colors on the UI thread", () => {
  interpolation.length = 0;
  const colors = ["#231942", "#5e548e"];
  assert.deepEqual(style({ progress: shared(0), colors: shared(colors) }, "backgroundColor"), { backgroundColor: colors[0] });
  assert.deepEqual(style({ progress: shared(1), colors: shared(colors) }, "borderColor"), { borderColor: colors[1] });
  assert.deepEqual(interpolation, [
    { progress: 0, range: [0, 1], colors },
    { progress: 1, range: [0, 1], colors },
  ]);
});
