// Effect belongs to the desktop app and the bay CLI: only apps/browser and apps/cli depend on it, the shared packages
// and the other apps stay free of it, the desktop's pure state code never reaches it, and no Node, Bun or DOM platform
// adapter goes into Hermes. The CLI is a standalone Bun tool with its own lockfile: its Bun platform layer is its own.
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import test from "node:test";

const ROOT = path.resolve(import.meta.dirname, "../..");

const SKIP = new Set(["node_modules", "dist", "build", "ios", "android", "macos", "Pods", ".turbo", "vendor", "fixtures", "target"]);

const IMPORT = /(?:from\s+|import\s*\(\s*|require\s*\(\s*)["'](effect(?:\/[^"']*)?|@effect\/[^"']+)["']/g;

// The source files under a folder, as the bundler would find them.
function sources(dir) {
  const out = [];

  const walk = (at) => {
    for (const name of readdirSync(at)) {
      if (SKIP.has(name) || name.startsWith(".")) continue;

      const full = path.join(at, name);

      if (statSync(full).isDirectory()) walk(full);
      else if (/\.(m?[jt]sx?)$/.test(name)) out.push(full);
    }
  };

  walk(dir);

  return out;
}

const effectImports = (file) => [...readFileSync(file, "utf8").matchAll(IMPORT)].map((m) => m[1]);

const workspaces = () =>
  ["apps", "packages"].flatMap((group) =>
    readdirSync(path.join(ROOT, group))
      .map((name) => path.join(ROOT, group, name))
      .filter((dir) => statSync(dir).isDirectory()),
  );

test("no workspace depends on effect", () => {
  for (const dir of workspaces()) {
    let manifest;

    try {
      manifest = JSON.parse(readFileSync(path.join(dir, "package.json"), "utf8"));
    } catch {
      continue;
    }

    const deps = { ...manifest.dependencies, ...manifest.devDependencies, ...manifest.peerDependencies };
    const named = Object.keys(deps).filter((name) => name === "effect" || name.startsWith("@effect/"));
    const rel = path.relative(ROOT, dir);

    assert.deepEqual(named, [], `${rel} stays free of effect`);
  }
});

test("no workspace imports effect", () => {
  for (const dir of workspaces()) {
    for (const file of sources(dir)) assert.deepEqual(effectImports(file), [], path.relative(ROOT, file));
  }
});
