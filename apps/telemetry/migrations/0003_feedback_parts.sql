-- The desktop transport can carry one 5 MiB R2 part per request.
-- Unfinished reports are pruned by cron, abandoned uploads by R2.
CREATE TABLE feedback_parts (
  report_id TEXT NOT NULL REFERENCES feedback(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  upload_id TEXT NOT NULL,
  etags TEXT NOT NULL DEFAULT '{}',
  PRIMARY KEY(report_id, name)
) WITHOUT ROWID;
