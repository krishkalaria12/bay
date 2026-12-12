-- Unfinished uploads are invisible to the inbox and expire after one day.
-- The upload credential itself is never stored.
CREATE TABLE feedback (
  id TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL,
  completed_at INTEGER,
  install_id TEXT,
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  contact TEXT,
  attachments TEXT NOT NULL CHECK (json_valid(attachments)),
  watch_until INTEGER,
  issue_number INTEGER,
  status TEXT NOT NULL DEFAULT 'open',
  token_hash TEXT NOT NULL,
  issue_claimed_at INTEGER
) WITHOUT ROWID;
CREATE INDEX feedback_completed ON feedback(completed_at);
