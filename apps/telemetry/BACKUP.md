# Weekly aggregate backups

The backup job runs Mondays at 02:37 UTC after the nightly rollup. It first exercises an isolated restore with synthetic data. Wrangler exports exactly `daily_active`, `usage_daily` and `perf_daily`. The script checks the table and column lists before compressing the SQL. The archive excludes raw events, install IDs, sessions, logs, reports, attachments, contact details and symbol records. D1 Time Travel remains the recovery path for recent raw data.

## Enable

Keep `bay-telemetry-reports` private. From this directory add an expiration rule for the backup prefix. The report lifecycle rule stays separate.

```sh
pnpm exec wrangler r2 bucket lifecycle add bay-telemetry-reports expire-aggregates backups/aggregates/ --expire-days 28
```

Set repository variables `CLOUDFLARE_ACCOUNT_ID` and `TELEMETRY_D1_ID`. Add a dedicated `TELEMETRY_BACKUP_TOKEN` secret with D1 export access and permission to write the private R2 bucket. Restrict permissions to the Bay account and the relevant resources wherever supported. Set `TELEMETRY_BACKUP_ENABLED=true` only after configuring credentials and expiration. Run the backup workflow manually on main to verify production access.

Each Monday starts a new weekly slot. A manual rerun overwrites the same week's object. The four keys rotate under `backups/aggregates/week-0.sql.gz` through `week-3.sql.gz`. Inspect object modification dates when selecting a snapshot. The expiration rule also removes old objects if the schedule stops.

## Restore

Download one object and import it into an empty, isolated local D1. Run these commands from `apps/telemetry`, substituting the chosen slot.

```sh
scratch=$(mktemp -d)
pnpm exec wrangler r2 object get bay-telemetry-reports/backups/aggregates/week-0.sql.gz --remote --file "$scratch/backup.sql.gz"
gzip -dc "$scratch/backup.sql.gz" > "$scratch/backup.sql"
pnpm exec wrangler d1 execute bay-telemetry --local --persist-to "$scratch/db" --file "$scratch/backup.sql"
pnpm exec wrangler d1 execute bay-telemetry --local --persist-to "$scratch/db" --command 'SELECT day, sum(count) FROM daily_active GROUP BY day ORDER BY day DESC LIMIT 7'
```

Compare dates and totals for all three tables with the expected reporting period. Merge only missing periods into a separately migrated recovery database and verify there before switching over. The archive contains table creation statements, so importing it directly into an existing schema will fail.

For a credential-free rehearsal, install the Worker's dependencies and run `python3 -I scripts/telemetry/backup.py --local` from the repository root. It uses temporary D1 and R2 stores and checks for private canaries and expected aggregate totals after download.
