// Writes the settings the Settings window's search finds (components/settings/definitions.ts SETTINGS) as JSON, for
// the GPUI app's runtime crate (packages/rust/bay-runtime/src/settings_index.json).
//
//   node --no-warnings --import ./src/test-loader.mjs scripts/settings-index.mjs <out file>
import { writeFileSync } from "node:fs";

const out = process.argv[2];

if (!out) {
  console.error("usage: settings-index.mjs <out file>");
  process.exit(2);
}

await import("../src/test-native-stub.mjs");

const { SETTINGS } = await import("../src/components/settings/definitions.ts");

const entries = Object.values(SETTINGS).map(({ id, pane, title, words, topTabsTitle }) => {
  const entry = { id, pane, title, words: words ?? "" };

  if (topTabsTitle) entry.topTabsTitle = topTabsTitle;

  return entry;
});

writeFileSync(out, `${JSON.stringify(entries, null, 2)}\n`);

console.log(`wrote ${out} (${entries.length} settings)`);
