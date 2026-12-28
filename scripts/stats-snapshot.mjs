#!/usr/bin/env node
// One snapshot of GitHub downloads, opt-in health, daily counts and cookie-free
// site traffic. Site numbers count events, never inferred unique visitors.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { downloads } from "./lib/release-downloads.mjs";
import { d1 } from "./telemetry-env.mjs";
const REPO = "krishkalaria12/bay";

const gh = async (path) => JSON.parse((await promisify(execFile)("gh", ["api", path])).stdout);
const problems = [];

const attempt = async (name, fn) => {
  try {
    return await fn();
  } catch (error) {
    problems.push(
      `${name}: ${String(error.message ?? error)
        .split("\n")[0]
        .slice(0, 160)}`,
    );

    return null;
  }
};

const github = attempt("github", async () => {
  const [repo, releases] = await Promise.all([gh(`repos/${REPO}`), gh(`repos/${REPO}/releases?per_page=100`)]);
  const latest = releases.find((r) => !r.draft && !r.prerelease && /^v\d+\.\d+\.\d+$/.test(r.tag_name));

  return {
    stars: repo.stargazers_count,
    forks: repo.forks_count,
    openIssues: repo.open_issues_count,
    dmg: releases.reduce((sum, r) => sum + downloads(r, ".dmg"), 0),
    zips: releases.reduce((sum, r) => sum + downloads(r, ".zip"), 0),
    latest: latest && { version: latest.tag_name.replace(/^v/, ""), dmg: downloads(latest, ".dmg"), published: latest.published_at },
  };
});

const telemetry = await attempt("telemetry", async () => {
  const [row] = await d1(`WITH active AS (
    SELECT day,sum(count) AS copies,sum(count*first) AS launches FROM daily_active
    WHERE day >= date('now','-1 day') GROUP BY day
  ), traffic AS (
    SELECT CAST(ts / 3600000 AS INTEGER) AS hour,
      sum(event = 'site_page_view') AS views, sum(event = 'site_download') AS clicks
    FROM events WHERE event IN ('site_page_view','site_download') AND source='bay-site'
      AND env='production' AND day>=date('now','-1 day') AND ts>=unixepoch('now','-24 hours')*1000
    GROUP BY hour
  ), errors AS (
    SELECT source, app_version AS version, json_extract(props,'$.crash_type') AS type,
       count(*) AS count, max(ts) AS last
    FROM events WHERE event='$exception' AND env='production' AND day>=date('now','-1 day')
      AND ts>=unixepoch('now','-24 hours')*1000 GROUP BY source,app_version,type ORDER BY last DESC LIMIT 6
  )
  SELECT (SELECT json_group_array(json_object('day',day,'active',copies,'firsts',launches)) FROM active) AS copies,
    (SELECT json_group_array(json_object('hour',hour,'views',views,'clicks',clicks)) FROM traffic) AS traffic,
    (SELECT json_group_array(json_object('source',source,'version',version,'type',type,'count',count,'last',last)) FROM errors) AS errors,
    count(DISTINCT CASE WHEN day=date('now') THEN install_id END) AS today,
    count(DISTINCT install_id) AS week FROM events
    WHERE event='app_launched' AND day>=date('now','-6 days') AND env='production' AND install_id<>''`);
  const traffic = JSON.parse(row.traffic);
  const current = Math.floor(Date.now() / 3600000);
  return {
    copies: JSON.parse(row.copies),
    appUsers: { today: row.today, week: row.week },
    exceptions: JSON.parse(row.errors),
    site: { views24h: traffic.reduce((sum, t) => sum + t.views, 0), clicks24h: traffic.reduce((sum, t) => sum + t.clicks, 0) },
    hourly: Array.from({ length: 24 }, (_, i) => traffic.find((t) => t.hour === current - 23 + i)?.views ?? 0),
  };
});

console.log(JSON.stringify({ at: Date.now(), github: await github, ...telemetry, problems }));
