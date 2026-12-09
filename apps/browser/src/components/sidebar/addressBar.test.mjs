import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createRequire } from "node:module";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import { transformFileSync } from "@babel/core";
import * as constants from "./constants.ts";
import { sidebarButtonRoom } from "../window/geometry.ts";
import * as windowButtons from "../window/windowButtons.ts";

const require = createRequire(import.meta.url);

const { code } = transformFileSync(fileURLToPath(new URL("./AddressBar.tsx", import.meta.url)), {
  cwd: fileURLToPath(new URL("../../..", import.meta.url)),
  envName: "production",
  plugins: [require.resolve("@babel/plugin-transform-modules-commonjs")],
});

function header({ right, width }) {
  const exports = {};

  const modules = {
    "@bay/platform": { View: "View", shortcutForCommand: () => "" },
    "../../lib/theme": { useTheme: () => ({}) },
    "../../store/hooks": { useWindowId: () => "window", useActiveTab: () => ({ id: "tab" }) },
    "../toolbar/colors": { toolbarPalette: () => ({}) },
    "../toolbar/buttons": { ToolbarButton: "ToolbarButton" },
    "../window/layout": { useSidebarOnRight: () => right, useSidebarSymbol: () => "sidebar" },
    "../window/windowButtons": windowButtons,
    "../window/geometry": { sidebarButtonRoom },
    "./constants": constants,
  };

  runInNewContext(code, {
    exports,
    require(name) {
      if (name === "react/compiler-runtime") return { c: (size) => Array(size).fill(Symbol.for("react.memo_cache_sentinel")) };

      if (name.startsWith("react/") || name.startsWith("@babel/")) return require(name);

      return modules[name] ?? {};
    },
  });
  const children = exports.SidebarHeaderTools({ width }).props.children;

  return { toggle: children[0], navigation: children[1] };
}

if (!process.env.BAY_ADDRESS_BAR_CHILD) {
  for (const platform of ["macos", "windows", "linux"]) {
    test(`${platform} sidebar header hit targets`, () => {
      const env = { ...process.env, BAY_ADDRESS_BAR_CHILD: "1", BAY_TEST_PLATFORM: platform };
      delete env.NODE_TEST_CONTEXT;
      execFileSync(process.execPath, ["--no-warnings", "--import", "./src/test-loader.mjs", "--test", "src/components/sidebar/addressBar.test.mjs"], {
        cwd: new URL("../../../", import.meta.url),
        env,
        stdio: "pipe",
      });
    });
  }
} else if (process.env.BAY_TEST_PLATFORM === "macos")
  test("sidebar controls clear the native lights on either side", () => {
    for (const right of [false, true]) {
      const { toggle, navigation } = header({ right, width: 300 });
      assert.equal(toggle.props.style.left, 82.75);
      assert.ok(toggle.props.style.left > 78, "toggle hit target starts after the traffic lights");
      assert.equal(navigation.props.style.right, 7);
      assert.equal(header({ right, width: 224.74 }).toggle, null, "hide the toggle before it touches navigation");
      assert.ok(header({ right, width: 224.75 }).toggle, "show it when both controls fit");
    }
  });
else
  test("sidebar controls preserve caption button clearance", () => {
    const windows = process.env.BAY_TEST_PLATFORM === "windows";

    for (const right of [false, true]) {
      const { toggle, navigation } = header({ right, width: 400 });
      assert.equal(toggle.props.style.left, 7);
      assert.equal(navigation.props.style.right, right && windows ? 145 : 7);
    }
  });
