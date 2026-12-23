// Read only the lab container or instrumentation output. Never ship a test control endpoint in the app.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { report } from "./report.mjs";

const {
  positionals: [platform, directory],
  values: { binary, motion },
} = parseArgs({
  allowPositionals: true,
  options: { binary: { type: "string", multiple: true }, motion: { type: "boolean" } },
});
assert(
  ["ios", "android"].includes(platform) && directory && binary?.length,
  "Use mobile.mjs ios|android <directory> --binary <app binary> [--binary <framework>] [--motion]",
);

const scenarios = motion ? ["close", "undo", "interrupt", "sheet"] : ["load", "scroll", "tabs", "spaces"];
const rows = [];
if (platform === "ios") {
  const read = (name) => JSON.parse(readFileSync(join(directory, name), "utf8"));
  if (motion) for (const name of scenarios) rows.push(read("motion-" + name + ".json"));
  else for (const mode of ["full", "minimal"]) for (const run of [1, 2]) rows.push(...read("frames-" + mode + "-" + run + ".json"));
} else {
  const parts = new Map();
  for (const filename of readdirSync(directory, { recursive: true })) {
    if (!/logcat-bay\.app\.(ForegroundTest|MotionTest)-.*\.txt$/.test(filename)) continue;
    for (const line of readFileSync(join(directory, filename), "utf8").split(/\r?\n/)) {
      const part = motion ? line.match(/BAY_MOTION (\w+) (\d+) (.*)$/) : line.match(/BAY_BENCH_CHUNK ([\w-]+) (\d+) (.*)$/);
      if (part) {
        const [, id, index, chunk] = part;
        const chunks = parts.get(id) ?? [];
        assert.equal(chunks.length, Number(index), "Missing or duplicate log chunk for " + id);
        chunks.push(chunk);
        parts.set(id, chunks);
      } else if (!motion) {
        const match = line.match(/BAY_BENCH (\{.+\})$/);
        if (match) rows.push(JSON.parse(match[1]));
      }
    }
  }
  for (const chunks of parts.values()) rows.push(JSON.parse(chunks.join("")));
}
const hash = createHash("sha256");
for (const file of binary) hash.update(readFileSync(file));
const build = hash.digest("hex").slice(0, 16);
for (const row of rows) {
  assert.equal(row.platform, platform);
  row.build = build;
}
assert.equal(rows.length, motion ? 4 : 32, "Incomplete suite. Use results from one successful lab run on one device.");
assert.deepEqual(new Set(rows.map((r) => r.scenario)), new Set(scenarios));
report(rows);
process.stdout.write(JSON.stringify(rows) + "\n");
