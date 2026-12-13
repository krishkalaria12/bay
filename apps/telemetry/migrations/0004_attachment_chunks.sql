-- No uploads were accepted before the D1-only cutover.
DROP TABLE feedback_parts;
CREATE TABLE feedback_chunks (
  report_id TEXT NOT NULL REFERENCES feedback(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  seq INTEGER NOT NULL CHECK(seq >= 0),
  bytes INTEGER NOT NULL CHECK(bytes BETWEEN 1 AND 1048576),
  data TEXT NOT NULL,
  PRIMARY KEY(report_id,name,seq)
) WITHOUT ROWID;
-- Bound the encoded payload, leaving room for events and indexes.
CREATE TABLE attachment_budget (id INTEGER PRIMARY KEY CHECK(id=1), used INTEGER NOT NULL);
INSERT INTO attachment_budget VALUES (1,0);
CREATE TRIGGER attachment_added AFTER INSERT ON feedback_chunks BEGIN
  UPDATE attachment_budget SET used=used+length(NEW.data);
  SELECT CASE WHEN (SELECT used FROM attachment_budget)>150000000 THEN RAISE(ABORT,'attachment budget exceeded') END;
END;
CREATE TRIGGER attachment_removed AFTER DELETE ON feedback_chunks BEGIN
  UPDATE attachment_budget SET used=used-length(OLD.data);
END;
