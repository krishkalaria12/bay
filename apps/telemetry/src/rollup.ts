export function day(ms: number) {
  return new Date(ms).toISOString().slice(0, 10);
}

const DAY = 86400000;

// Rebuild only days that received late batches, including offline quit summaries.
// Replace absolute totals so interrupted or repeated scheduled runs are harmless.
export async function rollup(db: D1Database, now: number) {
  const today = day(now);
  const cutoff = day(now - 14 * DAY);
  const diagnostics = day(now - 90 * DAY);
  await db.batch([
    db
      .prepare(`INSERT OR REPLACE INTO usage_daily
 SELECT day,app_version,os,channel,p.key,sum(p.value),count(DISTINCT install_id)
 FROM events e,json_each(e.props) p WHERE event='usage_counts' AND day IN (SELECT day FROM pending_days WHERE day < ?)
 AND env='production' AND p.type IN ('real','integer') AND p.key != 'period_minutes'
 GROUP BY day,app_version,os,channel,p.key`)
      .bind(today),
    db
      .prepare(`INSERT OR REPLACE INTO perf_daily
 SELECT day,app_version,os,substr(p.key,1,length(p.key)-length(b.bucket)-1),b.bucket,sum(p.value)
 FROM events e,json_each(e.props) p JOIN histogram_buckets b ON substr(p.key,-length(b.bucket)-1)='_'||b.bucket
 WHERE event='perf_summary' AND day IN (SELECT day FROM pending_days WHERE day < ?)
 AND env='production' AND p.type='integer'
 GROUP BY 1,2,3,4,5`)
      .bind(today),
    db.prepare("DELETE FROM pending_days WHERE day < ?").bind(today),
    db.prepare("DELETE FROM events WHERE day < ? AND (event NOT IN ('$exception','app_freeze') OR day < ?)").bind(cutoff, diagnostics),
    db.prepare("DELETE FROM logs WHERE day < ?").bind(diagnostics),
    db.prepare("DELETE FROM feedback_chunks WHERE report_id IN (SELECT id FROM feedback WHERE completed_at < ?)").bind(now - 180 * DAY),
    db.prepare("DELETE FROM feedback WHERE completed_at IS NULL AND created_at < ?").bind(now - DAY),
  ]);
}
