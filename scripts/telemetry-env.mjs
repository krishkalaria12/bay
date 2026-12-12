// Uses the telemetry Worker's pinned Wrangler and the operator's Wrangler login.
// The CLI guard is for accidental mutations. Treat the underlying login as privileged.
import { execFile } from "node:child_process";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const worker = fileURLToPath(new URL("../apps/telemetry/", import.meta.url));
export function readQuery(input) {
  const sql = input.trim().replace(/;$/, "").trim();
  // Only a subquery can run here. Forbid separators and comments even inside literals
  // so Wrangler and SQLite can't disagree about where the one statement ends.
  if (
    !/^(?:SELECT|WITH)\b/i.test(sql) ||
    /;|--|\/\*|\0|\b(?:insert|update|delete|replace|drop|alter|create|attach|detach|pragma|vacuum|load_extension|writefile)\b/i.test(sql)
  ) {
    throw new Error("Expected one read-only SELECT or WITH query");
  }
  return `SELECT * FROM (\n${sql}\n) LIMIT 500`;
}

export async function d1(query) {
  const command = readQuery(query);
  const { stdout } = await promisify(execFile)(
    "pnpm",
    ["exec", "wrangler", "d1", "execute", "bay-telemetry", process.env.BAY_D1_LOCAL === "1" ? "--local" : "--remote", "--json", "--command", command],
    { cwd: worker, timeout: 60_000, maxBuffer: 16 * 1024 * 1024 },
  );
  const result = JSON.parse(stdout);
  if (result.length !== 1 || !result[0].success || !Array.isArray(result[0].results)) throw new Error("Unexpected D1 response");
  return result[0].results;
}
