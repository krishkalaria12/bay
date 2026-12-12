#!/usr/bin/env node
// node scripts/telemetry-sql.mjs "SELECT event, count(*) FROM events GROUP BY event"
import { d1 } from "./telemetry-env.mjs";
const query = process.argv.slice(2).join(" ").trim();

if (!query) {
  console.error('usage: node scripts/telemetry-sql.mjs "<query>"');
  process.exit(2);
}
try {
  for (const row of await d1(query)) {
    console.log(
      Object.values(row)
        .map((value) =>
          typeof value === "string"
            ? value.replaceAll("\\", "\\\\").replaceAll("\t", "\\t").replaceAll("\r", "\\r").replaceAll("\n", "\\n")
            : JSON.stringify(value),
        )
        .join("\t"),
    );
  }
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
