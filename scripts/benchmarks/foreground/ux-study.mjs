// One anonymous row per consenting participant, collected at invited follow-up.
// The row has no join key. Refuse extra columns instead of echoing raw input.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

export const goals = {
  import: "Bring the Field Notes folder from the previous browser and open the tide chart.",
  retrieve: "Find the ferry schedule you left open in Work. Keep your place in Personal.",
  recover: "Continue Friday’s draft and reopen the two different documents from that evening.",
  compare: "Compare the link with the original article. Then go back to the same paragraph.",
  resume: "Continue the article on the phone from the laptop’s position without losing your local copy.",
};

function exact(row, fields) {
  assert(
    row && typeof row === "object" && !Array.isArray(row) && Object.keys(row).length === fields.length && fields.every((f) => Object.hasOwn(row, f)),
    "Unexpected columns",
  );
}
function interval(yes, n) {
  if (!n) return null;
  const z = 1.96,
    p = yes / n,
    scale = 1 + (z * z) / n,
    center = (p + (z * z) / (2 * n)) / scale;
  const half = (z * Math.sqrt((p * (1 - p)) / n + (z * z) / (4 * n * n))) / scale;
  return { yes, n, proportion: p, lower95: Math.max(0, center - half), upper95: Math.min(1, center + half) };
}
export function report(rows) {
  for (const row of rows) {
    exact(row, ["variant", "cohort", "setup", "sharing", "returned", "tasks"]);
    assert(["baseline", "candidate"].includes(row.variant));
    assert(["new", "heavy", "keyboard"].includes(row.cohort));
    assert(["skip", "import"].includes(row.setup));
    assert(typeof row.sharing === "boolean" && [true, false, null].includes(row.returned));
    exact(row.tasks, Object.keys(goals));
    for (const result of Object.values(row.tasks)) {
      exact(result, ["complete", "seconds", "help", "wrong", "lost"]);
      assert([result.complete, result.help, result.lost].every((v) => typeof v === "boolean"));
      assert(Number.isFinite(result.seconds) && result.seconds >= 0 && Number.isSafeInteger(result.wrong) && result.wrong >= 0);
    }
  }
  return ["baseline", "candidate"].map((variant) => {
    const group = rows.filter((row) => row.variant === variant);
    const known = group.filter((row) => row.returned !== null);
    const returned = known.filter((row) => row.returned).length;
    const tasks = Object.fromEntries(
      Object.keys(goals).map((goal) => {
        const results = group.map((row) => row.tasks[goal]);
        const times = results.map((r) => r.seconds).sort((a, b) => a - b);
        return [
          goal,
          {
            independent: interval(results.filter((r) => r.complete && !r.help && !r.lost).length, group.length),
            medianSeconds: times[Math.ceil(times.length / 2) - 1] ?? null,
            help: results.filter((r) => r.help).length,
            wrong: results.reduce((sum, r) => sum + r.wrong, 0),
            lost: results.filter((r) => r.lost).length,
          },
        ];
      }),
    );
    return {
      variant,
      eligible: group.length,
      missing: group.length - known.length,
      returned: interval(returned, known.length),
      returnBounds: group.length ? [returned / group.length, (returned + group.length - known.length) / group.length] : null,
      skipped: group.filter((r) => r.setup === "skip").length,
      declinedSharing: group.filter((r) => !r.sharing).length,
      tasks,
    };
  });
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (!process.argv[2]) console.log(Object.values(goals).join("\n"));
  else {
    try {
      const rows = readFileSync(process.argv[2], "utf8")
        .split(/\r?\n/)
        .filter(Boolean)
        .map((s) => JSON.parse(s));
      console.log(JSON.stringify(report(rows), null, 2));
    } catch {
      console.error("Expected anonymous study rows matching the foreground benchmark guide.");
      process.exitCode = 1;
    }
  }
}
