// Keep the command map, store observer, engine counters and UI hooks in sync
// with the disclosure and Worker allowlist. Run from any working directory.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const crates = fileURLToPath(new URL("../../crates/", import.meta.url));
const app = join(crates, "ui/bay-app/src");
const core = join(crates, "core/bay-telemetry");
const schema = JSON.parse(readFileSync(join(core, "events.json"), "utf8")).events;
function rustSource(directory) {
  return readdirSync(directory, { recursive: true })
    .filter((path) => path.endsWith(".rs"))
    .map((path) => readFileSync(join(directory, path), "utf8"))
    .join("\n");
}
const source = rustSource(app);

test("every disclosed usage counter has a desktop emitter and every counter is disclosed", () => {
  const perf = readFileSync(join(core, "src/perf.rs"), "utf8");
  const commands = perf.slice(perf.indexOf("pub fn command("), perf.indexOf("self.hit(field)"));
  const observed = readFileSync(join(app, "telemetry.rs"), "utf8");
  const engine = readFileSync(join(app, "diagnostics.rs"), "utf8");
  // The plugin service counts through its host.
  const plugins = rustSource(join(crates, "ui/bay-plugins-ui/src/service"));
  const counters = new Set();
  for (const [, field] of source.matchAll(/\bhit\(\s*"([a-z_]+)"/g)) counters.add(field);
  for (const [, field] of source.matchAll(/\bdiagnostics::add\(\s*"([a-z_]+)"/g)) counters.add(field);
  for (const [, field] of plugins.matchAll(/\bcount\(\s*"([a-z_]+)"/g)) counters.add(field);
  for (const [, field] of commands.matchAll(/=>\s*"([a-z_]+)"/g)) counters.add(field);
  for (const [, field] of observed.matchAll(/"((?:tabs|windows|spaces)_opened|period_minutes)"/g)) counters.add(field);
  for (const [, field] of engine.matchAll(/"(engine_[a-z_]+)"/g)) counters.add(field);
  assert.deepEqual([...counters].sort(), Object.keys(schema.usage_counts.fields).sort());
});

test("feature events have registered fields and a public disclosure", () => {
  for (const name of [
    "split_view_opened",
    "space_switched",
    "sync_toggled",
    "pip_shown",
    "extension_installed",
    "extensions_loaded",
    "passkey_access_requested",
    "translate_finished",
    "browser_import",
  ]) {
    assert.ok(source.match(new RegExp('telemetry::record\\(\\s*"' + name + '"')), name);
    assert.equal(schema[name].group, "Usage");
    assert.ok(schema[name].line.trim());
    assert.ok(Object.keys(schema[name].fields).length);
  }
});
