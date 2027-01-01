// Raw event views only cover the retention window. Long-range views use the
// daily counter and materialized tables, never per-person history.
const recent = "day >= date('now','-13 days') AND env = 'production'";
const measured = `
  SELECT e.channel, e.app_version, e.os, e.event, p.key AS metric, p.value, e.ts
  FROM events e, json_each(e.props) p
  WHERE e.event IN ('app_launched','perf_summary') AND ${recent}
    AND p.type IN ('integer','real')
    AND (p.key GLOB '*_ms' OR p.key GLOB '*_mb' OR p.key GLOB '*_pct'
      OR p.key IN ('blocker_panics_caught','plugin_panics_caught','blocker_scriptlet_lookups','history_queries','history_query_us')
      OR p.key GLOB 'frame_*' OR p.key GLOB 'journey_*' OR p.key GLOB 'stall_*')`;
const incidents = (event: "$exception" | "app_freeze") => `
  WITH grouped AS (
    SELECT app_version, os, coalesce(props->>'$.signature',props->>'$.crash_type',props->>'$.mobile_reason',props->>'$.source','unknown') AS signature,
      count(*) AS incidents, count(DISTINCT install_id) AS installs, max(ts) AS latest, props
    FROM events WHERE event='${event}' AND ${recent}
    GROUP BY app_version,os,signature ORDER BY latest DESC LIMIT 100
  )
  SELECT signature,app_version,os,incidents,installs,datetime(latest/1000,'unixepoch') AS last_seen,
    coalesce(props->>'$.activity',props->>'$.crash_process') AS context,
    (SELECT group_concat(coalesce(s.symbol, (f.value->>'$.image_uuid') || '+' || (f.value->>'$.offset')), char(10))
     FROM json_each(coalesce(props->>'$.frames',props->>'$.samples','[]')) f
     LEFT JOIN frame_symbols s ON s.image_uuid = upper(f.value->>'$.image_uuid') AND s.offset = f.value->>'$.offset') AS latest_stack
  FROM grouped ORDER BY latest DESC`;

export const queries = {
  health: `WITH sessions AS (
    SELECT day, session_id, max(event='app_launched') AS launched,
      max(CASE WHEN event='app_launched' AND props->>'$.previous_session'='unclean' THEN 1 ELSE 0 END) AS unclean,
      max(event='$exception') AS crashed
    FROM events WHERE event IN ('app_launched','$exception') AND ${recent} AND session_id<>''
    GROUP BY day,session_id
  )
  SELECT day,sum(launched) AS launches,round(100.0*sum(unclean)/sum(launched),2) AS unclean_pct,
    round(100.0*sum(1-crashed)/count(*),2) AS crash_free_pct
  FROM sessions GROUP BY day ORDER BY day DESC`,
  errors: incidents("$exception"),
  freezes: incidents("app_freeze"),
  processes: `SELECT app_version,os,props->>'$.process' AS process,props->>'$.reason' AS reason,count(*) AS exits
    FROM events WHERE event='page_process_gone' AND ${recent} GROUP BY 1,2,3,4 ORDER BY exits DESC LIMIT 100`,
  logs: `SELECT datetime(ts/1000,'unixepoch') AS time,level,app_version,os,message FROM logs WHERE ${recent} ORDER BY ts DESC LIMIT 100`,
  performance: `WITH measurements AS (${measured})
    SELECT metric,channel,app_version,os,round(avg(value),2) AS mean,max(value) AS peak,count(*) AS samples
    FROM measurements GROUP BY metric,channel,app_version,os ORDER BY metric,channel,max(ts) DESC LIMIT 500`,
  regressions: `WITH measurements AS (${measured}),
    versions AS (SELECT channel,os,app_version,
       row_number() OVER (PARTITION BY channel,os ORDER BY min(ts) DESC,app_version DESC) AS position
      FROM measurements GROUP BY channel,os,app_version),
    means AS (SELECT metric,channel,os,app_version,position,avg(value) AS mean,count(*) AS samples
      FROM measurements JOIN versions USING(channel,os,app_version)
      WHERE position<=2 AND (metric GLOB '*_ms' OR metric GLOB '*_mb' OR metric GLOB '*_pct' OR metric IN ('frame_late','frame_dropped'))
      GROUP BY metric,channel,os,app_version,position)
    SELECT a.metric,a.channel,a.os,b.app_version AS previous,a.app_version AS current,
      round(b.mean,2) AS before,round(a.mean,2) AS after,a.samples,
      round(100.0*(a.mean-b.mean)/nullif(b.mean,0),1) AS change_pct,
      CASE WHEN a.mean>b.mean THEN 'Worse' WHEN a.mean<b.mean THEN 'Better' ELSE 'Unchanged' END AS trend
    FROM means a JOIN means b USING(metric,channel,os)
    WHERE a.position=1 AND b.position=2 ORDER BY a.mean>b.mean DESC,change_pct DESC LIMIT 250`,
  users: `WITH days AS (
    SELECT day,sum(count) AS active,sum(count*first) AS new,sum(count*weekly) AS weekly_first,sum(count*monthly) AS monthly_first
    FROM daily_active WHERE day>=date('now','-89 days') GROUP BY day)
    SELECT day,active,new,active-new AS returning_copies,
     sum(weekly_first) OVER (PARTITION BY date(day,'weekday 0') ORDER BY day) AS week_to_date,
     sum(monthly_first) OVER (PARTITION BY substr(day,1,7) ORDER BY day) AS month_to_date
    FROM days ORDER BY day DESC LIMIT 60`,
  retention: `WITH activity AS (
    SELECT DISTINCT day, install_id FROM events WHERE event='app_launched' AND ${recent} AND install_id<>''
  )
  SELECT a.day,count(*) AS installs,count(b.install_id) AS back_after_week,
    round(100.0*count(b.install_id)/count(*),1) AS retained_pct
  FROM activity a LEFT JOIN activity b ON b.install_id=a.install_id AND b.day=date(a.day,'+7 days')
  WHERE a.day<date('now','-7 days') GROUP BY a.day ORDER BY a.day DESC`,
  people: `WITH people AS (
    SELECT install_id,app_version,channel,os,sum(event='$exception') AS crashes,max(ts) AS latest FROM events
    WHERE event IN ('app_launched','$exception','app_session_ended','report_sent') AND ${recent} AND install_id<>''
    GROUP BY install_id ORDER BY latest DESC LIMIT 100
  ), reports AS (SELECT install_id,count(*) AS n FROM feedback WHERE completed_at IS NOT NULL GROUP BY install_id)
    SELECT p.install_id,p.app_version,p.channel,p.os,p.crashes,coalesce(r.n,0) AS reports,datetime(p.latest/1000,'unixepoch') AS last_seen
    FROM people p LEFT JOIN reports r USING(install_id) ORDER BY p.latest DESC`,
  timeline: `SELECT datetime(ts/1000,'unixepoch') AS time,session_id,app_version,event,props
    FROM events WHERE install_id=?1 AND ${recent} ORDER BY ts DESC LIMIT 250`,
  feedback: `SELECT id,status,datetime(completed_at/1000,'unixepoch') AS submitted,kind,title,description,install_id,issue_number,attachments
    FROM feedback WHERE completed_at IS NOT NULL ORDER BY completed_at DESC LIMIT 100`,
  settings: `WITH latest AS (
    SELECT install_id, max(ts),props FROM events WHERE event='settings_snapshot' AND ${recent}
    AND install_id<>'' GROUP BY install_id)
    SELECT p.key AS setting,p.value AS choice,count(*) AS installs FROM latest,json_each(latest.props) p
    WHERE p.key GLOB 'setting_*' GROUP BY p.key,p.value ORDER BY p.key,installs DESC LIMIT 250`,
  usage: `SELECT field,channel,app_version,os,sum(total) AS actions,sum(installs) AS install_days
    FROM usage_daily WHERE day>=date('now','-90 days') GROUP BY field,channel,app_version,os
    ORDER BY (field GLOB '*_failed' OR field GLOB '*_refused' OR field GLOB '*_not_imported' OR field GLOB '*_gone') DESC,
      actions DESC LIMIT 250`,
  buckets: `SELECT metric,app_version,os,bucket,sum(n) AS samples
    FROM perf_daily WHERE day>=date('now','-90 days') GROUP BY metric,app_version,os,bucket ORDER BY metric,app_version,os,bucket LIMIT 500`,
  website: `SELECT day,sum(event='site_page_view') AS views,sum(event='site_download') AS downloads,
    sum(event='site_error') AS errors,round(avg(CASE WHEN event='site_vital' AND props->>'$.metric'='LCP' THEN props->>'$.value' END),1) AS mean_lcp_ms
    FROM events WHERE event IN ('site_page_view','site_download','site_error','site_vital') AND source='bay-site' AND ${recent}
    GROUP BY day ORDER BY day DESC`,
  capacity: `SELECT (SELECT count(*)*2 FROM events WHERE day=date('now') AND env='production') +
    (SELECT count(*) FROM logs WHERE day=date('now') AND env='production') +
    (SELECT coalesce(sum(count),0) FROM daily_active WHERE day=date('now')) AS estimated_ingest_writes,100000 AS daily_write_limit`,
};
