"""Rehearse an aggregate-only export and restore using isolated local D1 databases."""

import argparse
import gzip
import json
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


def run(folder):
    def wrangler(*args, restore=False):
        root = folder / ("restore" if restore else "source")
        root.mkdir(exist_ok=True)
        config = root / "wrangler.json"
        config.write_text(json.dumps({
            "name": DATABASE,
            "compatibility_date": "2026-08-22",
            "d1_databases": [{"binding": "DB", "database_name": DATABASE, "database_id": "local"}],
        }), encoding="utf-8")
        return subprocess.check_output(
            ["node", WRANGLER, *args, "--config", config, "--local"],
            cwd=root, stdin=subprocess.DEVNULL, text=True,
        )

    for migration in sorted((WORKER / "migrations").glob("*.sql")):
        wrangler("d1", "execute", DATABASE, "--file", migration)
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
    with gzip.open(archive, "rt", encoding="utf-8") as data:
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
    print("Local D1 → D1 restore passed. Only aggregate tables were present.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--local", action="store_true", required=True, help="run an isolated restore test")
    parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="bay-backup-") as temp:
        run(Path(temp))
