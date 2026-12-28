#!/usr/bin/env node
// GitHub release downloads and daily_active counts. Bay counts first launches
// without tracking an install across days or assuming a particular update cadence.
// usage: node scripts/update-checks.mjs [days=14]
import { downloads } from "./lib/release-downloads.mjs";
import { d1 } from "./telemetry-env.mjs";
const REPO = "krishkalaria12/bay";
const days = Math.min(366, Math.max(1, Math.floor(Number(process.argv[2]) || 14)));

async function github() {
  const res = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=100`, {
    headers: { Accept: "application/vnd.github+json", ...(process.env.GH_TOKEN ? { Authorization: `Bearer ${process.env.GH_TOKEN}` } : undefined) },
  });

  if (!res.ok) throw new Error(`GitHub: ${res.status} ${await res.text()}`);
  const byVersion = new Map();

  for (const release of await res.json()) {
    const version = release.tag_name.replace(/^v/, "");
    const count = (ext) => downloads(release, ext);
    byVersion.set(version, { dmg: count(".dmg"), zip: count(".zip"), feed: count("appcast.xml"), published: release.published_at ?? "" });
  }

  return byVersion;
}

const releases = await github();
let daily;
const firstByVersion = new Map();
try {
  const first = await d1("SELECT version, sum(count * first) AS launches FROM daily_active GROUP BY version ORDER BY max(day) DESC");
  for (const { version, launches } of first) firstByVersion.set(version, launches);
  daily = await d1(`SELECT day, version, sum(count) AS active, sum(count * first) AS launches
    FROM daily_active WHERE day >= date('now','-${days - 1} days') GROUP BY day,version ORDER BY day DESC,active DESC`);
} catch (error) {
  console.error("Daily counts unavailable. Check your Wrangler login.", error.message.split("\n")[0]);
}

const pad = (s, n) => String(s).padEnd(n);
const num = (s, n) => String(s).padStart(n);

console.log("Per version (all time)");

console.log(
  `${pad("version", 9)}${pad("published", 12)}${num("DMG", 7)}${num("first", 8)}${num("first/DMG", 11)}${num("updates", 9)}${num("GitHub feed", 13)}`,
);

for (const [version, r] of [...releases].sort((a, b) => b[1].published.localeCompare(a[1].published))) {
  const first = firstByVersion.get(version);
  const rate = first !== undefined && r.dmg ? `${Math.round((100 * first) / r.dmg)}%` : "";
  console.log(
    `${pad(version, 9)}${pad(r.published.slice(0, 10), 12)}${num(r.dmg, 7)}${num(first ?? "–", 8)}${num(rate, 11)}${num(r.zip, 9)}${num(r.feed, 13)}`,
  );
}

console.log("\nDMG and update counts are GitHub downloads. First launches count new installs since daily reporting began.");
console.log("GitHub feed counts requests for appcast.xml, including redirects. A dash indicates missing telemetry.");
if (daily) {
  console.log(`\nDaily active copies, last ${days} days (UTC, up to 500 version-days)`);
  console.log(`${pad("day", 12)}${pad("version", 24)}${num("active", 9)}${num("first", 9)}`);
  for (const { day, version, active, launches } of daily) console.log(`${pad(day, 12)}${pad(version, 24)}${num(active, 9)}${num(launches, 9)}`);
}
