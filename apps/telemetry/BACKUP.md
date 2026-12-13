# D1 recovery

Production uses D1 Time Travel. There is no scheduled export or separate storage service. On the Free plan the recovery window is seven days. A restore affects the entire database, including feedback, pending upload credentials and consent-related records.

1. Pause ingest, feedback writes and the scheduled rollup before recovering production. Record the current bookmark and the last known good UTC timestamp.
2. Inspect the recovery point with `cf d1 time-travel info` using the database ID from `wrangler.jsonc`. Confirm the target and expected loss of newer writes with the operator before restoring.
3. Restore through the database's Time Travel panel. Record the undo bookmark. Check migrations, daily totals and feedback chunk counts. Reapply expiry and any deletions made since the recovered snapshot before reopening access.

## Local rehearsal

From the repository root, after installing the Worker dependencies, run `python3 -I scripts/telemetry/backup.py --local`. It seeds temporary D1 storage, validates an aggregate-only export and restores it into another isolated database. It checks totals and rejects unexpected schema or private data. All test files are temporary. This checks the aggregate schema and restore path without changing production.
