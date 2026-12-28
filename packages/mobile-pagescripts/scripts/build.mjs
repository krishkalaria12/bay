#!/usr/bin/env node
// Writes resources/pagescripts.json, the page scripts both apps bundle: every
// `*_SCRIPT` src exports, keyed by its name in kebab case (WATCH_MEDIA_SCRIPT is "watch-media"). A script that takes
// arguments reads them from `args`, which the app declares ahead of it as `const args = <JSON>;` (withArgs).
//
// Run after changing a page script: node packages/mobile-pagescripts/scripts/build.mjs
// --check fails instead of writing when the file is out of date (the package's test command runs it).
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const sources = join(here, "../src");
const output = join(here, "../resources/pagescripts.json");

const scripts = {};

for (const file of readdirSync(sources)
  .filter((name) => name.endsWith(".ts"))
  .sort()) {
  const module = await import(pathToFileURL(join(sources, file)).href);

  // Every `*_SCRIPT` export is a script's text.
  for (const [name, source] of Object.entries(module).filter(([name]) => name.endsWith("_SCRIPT"))) {
    // A Windows checkout has CRLF sources, but the scripts are the same either way.
    scripts[name.slice(0, -"_SCRIPT".length).toLowerCase().replaceAll("_", "-")] = source.replaceAll("\r\n", "\n").trim() + "\n";
  }
}

// Check both native registries even in --check mode, before touching the bundle.
const native = (path) => readFileSync(join(here, "../../../apps", path), "utf8");
const swift = native("ios/BayEngine/Sources/PageScripts.swift");
const kotlin = native("android/engine/src/main/kotlin/bay/engine/PageScripts.kt");
function checkKeys(platform, keys) {
  const missing = Object.keys(scripts).filter((key) => !keys.includes(key));
  const extra = keys.filter((key, i) => !Object.hasOwn(scripts, key) || keys.indexOf(key) !== i);
  if (missing.length || extra.length) throw new Error(platform + " missing: " + missing + ", extra or duplicate: " + extra);
}
checkKeys(
  "iOS",
  Array.from(swift.matchAll(/^  case (\w+)(?: = "([^"]+)")?$/gm), (m) => m[2] ?? m[1]),
);
checkKeys(
  "Android",
  Array.from(kotlin.matchAll(/^  [A-Z_]+\("([^"]+)"\)[,;]/gm), (m) => m[1]),
);

const sorted = Object.fromEntries(Object.entries(scripts).sort(([a], [b]) => (a < b ? -1 : 1)));
const text = JSON.stringify(sorted, null, 1) + "\n";

if (process.argv.includes("--check")) {
  let current = "";

  try {
    current = readFileSync(output, "utf8").replaceAll("\r\n", "\n");
  } catch {
    // Missing: out of date.
  }

  if (current !== text) {
    console.error("packages/mobile-pagescripts/resources/pagescripts.json is out of date: run node packages/mobile-pagescripts/scripts/build.mjs");
    process.exit(1);
  }
} else {
  writeFileSync(output, text);
  console.log(`wrote resources/pagescripts.json (${Object.keys(sorted).length} scripts, ${Math.round(text.length / 1024)} KB)`);
}
