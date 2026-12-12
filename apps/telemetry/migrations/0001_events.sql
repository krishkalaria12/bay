CREATE TABLE events (
  uuid TEXT PRIMARY KEY, day TEXT NOT NULL, ts INTEGER NOT NULL, event TEXT NOT NULL,
  install_id TEXT, session_id TEXT, source TEXT NOT NULL, app_version TEXT, channel TEXT,
  os TEXT, arch TEXT, env TEXT NOT NULL, country TEXT, ingest TEXT NOT NULL,
  props TEXT NOT NULL CHECK(json_valid(props))
) WITHOUT ROWID;
CREATE INDEX events_by_kind ON events(event,day);

CREATE TABLE logs (
  uuid TEXT PRIMARY KEY, day TEXT NOT NULL, ts INTEGER NOT NULL, level TEXT NOT NULL,
  message TEXT NOT NULL, install_id TEXT, session_id TEXT, source TEXT NOT NULL,
  app_version TEXT, channel TEXT, os TEXT, arch TEXT, env TEXT NOT NULL,
  country TEXT, ingest TEXT NOT NULL, props TEXT NOT NULL CHECK(json_valid(props))
) WITHOUT ROWID;

CREATE TABLE daily_active (
  day TEXT, version TEXT, channel TEXT, os TEXT, os_major INTEGER, arch TEXT,
  first INTEGER, weekly INTEGER, monthly INTEGER, count INTEGER NOT NULL,
  PRIMARY KEY(day,version,channel,os,os_major,arch,first,weekly,monthly)
) WITHOUT ROWID;

CREATE TABLE usage_daily (
  day TEXT, app_version TEXT, os TEXT, channel TEXT, field TEXT,
  total INTEGER NOT NULL, installs INTEGER NOT NULL,
  PRIMARY KEY(day,app_version,os,channel,field)
) WITHOUT ROWID;

CREATE TABLE perf_daily (
  day TEXT, app_version TEXT, os TEXT, metric TEXT, bucket TEXT, n INTEGER NOT NULL,
  PRIMARY KEY(day,app_version,os,metric,bucket)
) WITHOUT ROWID;

CREATE TABLE frame_symbols (
  image_uuid TEXT, offset INTEGER, symbol TEXT NOT NULL,
  PRIMARY KEY(image_uuid,offset)
) WITHOUT ROWID;

CREATE TABLE pending_days(day TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TRIGGER mark_pending AFTER INSERT ON events
WHEN NEW.event IN ('usage_counts','perf_summary') AND NEW.env='production'
BEGIN
  INSERT OR IGNORE INTO pending_days VALUES(NEW.day);
END;
CREATE VIEW histogram_buckets AS
 SELECT value AS bucket FROM json_each('["under_17","under_33","under_50","under_100","over_100","250_500","500_1000","1000_2000","2000_5000","5000_10000","over_10000"]');
