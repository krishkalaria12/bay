"""Weekly D1 aggregate backup, with a local D1 → R2 → D1 restore check."""

import argparse
from datetime import datetime, timezone
import gzip
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

WORKER = Path(__file__).resolve().parents[2] / "apps" / "telemetry"
WRANGLER = WORKER / "node_modules/wrangler/bin/wrangler.js"
TABLES = {
    "daily_active": "day version channel os os_major arch first weekly monthly count",
    "usage_daily": "day app_version os channel field total installs",
    "perf_daily": "day app_version os metric bucket n",
}
BUCKET = "bay-telemetry-reports"
DATABASE = "bay-telemetry"


def validate_and_pack(source, archive):
    # Fail closed on schema drift, even if a future migration adds private fields
    # to an aggregate table. Re-serialize only validated SQLite rows and schemas.
    db = sqlite3.connect(":memory:")
    try:
        db.executescript(source.read_text(encoding="utf-8"))
        names = {name for (name,) in db.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
        if names != TABLES.keys():
            raise ValueError("Unexpected tables in aggregate export")
        for name, columns in TABLES.items():
            if [row[1] for row in db.execute(f"PRAGMA table_xinfo({name})")] != columns.split():
                raise ValueError(f"Unexpected columns in {name}")
        if db.execute("SELECT 1 FROM sqlite_schema WHERE type IN ('view','trigger','index') AND sql IS NOT NULL").fetchone():
            raise ValueError("Unexpected additional schema in export")
        with gzip.open(archive, "wt", encoding="utf-8") as out:
            for line in db.iterdump():
                if line not in ("BEGIN TRANSACTION;", "COMMIT;"):
                    out.write(line + "\n")
    finally:
        db.close()


def run(folder, local):
    database_id = "local" if local else os.environ["TELEMETRY_D1_ID"]
    if not local and not all(os.environ.get(key) for key in ("TELEMETRY_D1_ID", "CLOUDFLARE_ACCOUNT_ID", "CLOUDFLARE_API_TOKEN")):
        raise RuntimeError("Missing telemetry backup configuration")

    def wrangler(*args, restore=False):
        root = folder / ("restore" if restore else "source")
        root.mkdir(exist_ok=True)
        config = root / "wrangler.json"
        config.write_text(json.dumps({
            "name": DATABASE,
            "compatibility_date": "2026-08-22",
            "d1_databases": [{"binding": "DB", "database_name": DATABASE, "database_id": database_id}],
        }), encoding="utf-8")
        return subprocess.check_output(
            ["node", WRANGLER, *args, "--config", config, "--local" if local else "--remote"],
            cwd=root, stdin=subprocess.DEVNULL, text=True,
        )

    if local:
        wrangler("d1", "execute", DATABASE, "--file", WORKER / "migrations/0001_events.sql")
        wrangler("d1", "execute", DATABASE, "--file", WORKER / "migrations/0002_feedback.sql")
        wrangler("d1", "execute", DATABASE, "--command", """
            INSERT INTO daily_active VALUES ('2026-12-01','1','stable','macos',15,'arm64',0,0,0,7);
            INSERT INTO usage_daily VALUES ('2026-12-01','1','macos','stable','tabs_opened',3,2);
            INSERT INTO perf_daily VALUES ('2026-12-01','1','macos','frame','under_17',19);
            INSERT INTO feedback(id,created_at,kind,title,description,contact,attachments,token_hash)
              VALUES ('FB-TEST',0,'bug','Test','private-report','private@example.org','[]','private-token');
            INSERT INTO events(uuid,day,ts,event,source,env,ingest,props)
              VALUES ('private-uuid','2026-12-01',0,'app_launched','bay-desktop','test','desktop','{}');
        """)

    sql = folder / "export.sql"
    archive = folder / "aggregates.sql.gz"
    tables = [arg for table in TABLES for arg in ("--table", table)]
    wrangler("d1", "export", DATABASE, "--skip-confirmation", "--output", sql, *tables)
    validate_and_pack(sql, archive)
    # Four rotating weekly slots bound object count even on manual reruns.
    # The bucket's expiration rule handles missed runs and disabled schedules.
    week = (datetime.now(timezone.utc).date().toordinal() - 1) // 7
    key = f"{BUCKET}/backups/aggregates/week-{week % 4}.sql.gz"
    wrangler("r2", "object", "put", key, "--file", archive, "--content-type", "application/gzip", "--force")
    if local:
        downloaded = folder / "download.sql.gz"
        wrangler("r2", "object", "get", key, "--file", downloaded)
        with gzip.open(downloaded, "rt", encoding="utf-8") as data:
            body = data.read()
        if "private-" in body or "private@" in body:
            raise ValueError("Non-aggregate data in the backup")
        sql.write_text(body, encoding="utf-8")
        wrangler("d1", "execute", DATABASE, "--file", sql, restore=True)
        restored = wrangler("d1", "execute", DATABASE, "--json", "--command",
                            "SELECT (SELECT count FROM daily_active) AS active,"
                            "(SELECT total FROM usage_daily) AS uses,(SELECT n FROM perf_daily) AS samples",
                            restore=True)
        if json.loads(restored)[0]["results"] != [{"active": 7, "uses": 3, "samples": 19}]:
            raise ValueError("Restored totals differ from the fixtures")
        print("Local D1 → R2 → D1 restore passed. Only aggregate tables were present.")
    else:
        print(f"Saved weekly aggregate backup to {key}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--local", action="store_true", help="run an isolated restore test")
    target.add_argument("--remote", action="store_true", help="back up the configured database")
    with tempfile.TemporaryDirectory(prefix="bay-backup-") as temp:
        run(Path(temp), parser.parse_args().local)
