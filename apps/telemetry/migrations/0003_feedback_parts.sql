-- Initial multipart bookkeeping, superseded by the chunk store in 0004.
CREATE TABLE feedback_parts (
  report_id TEXT NOT NULL REFERENCES feedback(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  upload_id TEXT NOT NULL,
  etags TEXT NOT NULL DEFAULT '{}',
  PRIMARY KEY(report_id, name)
) WITHOUT ROWID;
