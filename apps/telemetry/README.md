# Bay telemetry

The Worker owns the OTLP endpoint, private dashboard, report uploads and daily maintenance. All telemetry data, including report attachments, lives in the same D1 database. Use the standalone pnpm workspace here. All local commands below use simulated storage.

```sh
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test
pnpm migrate
pnpm dev
```

Run `node scripts/telemetry/contract.mjs` from the repository root to send synthetic Rust events to a fresh local Worker and verify D1 rows. Add the relative path to a development executable under `target` as an argument to run the desktop migration, freeze, quit, dry-run and opt-out checks as well. Use [the local collector](FEEDBACK.md) for interactive testing. Point a scratch build at its printed URL using `BAY_TEST_TELEMETRY_ENDPOINT` and a separate `BAY_DATA_DIR`. The test endpoint must be loopback. Development copies without an endpoint simulate success without sending traffic.

## Cutover

Every request needs a registered public app key. For OTLP the key is the exact `service.name` followed by `-v1`. Registered services are `bay-desktop`, `bay-cli`, `bay-site`, `bay-ios` and `bay-android`. The key labels the sender and is public. It grants no read access. The Worker rejects missing keys and malformed batches. It validates every record, including those it skips. Unregistered events, usage summaries with no recognized counters and obsolete website timings are skipped so valid records in the same batch still reach D1. Skipped records count toward the 100-record limit. A valid batch returns 200 even if every record was skipped.

The CLI key supports explicit feedback. Old command and computer-action events are acknowledged and discarded. The CLI cannot write OTLP events. Deploy the Worker before releasing clients.

The schema in `crates/core/bay-telemetry/events.json` feeds the Rust sanitizer, disclosure UI and Worker. Event UUIDs deduplicate delivery. Daily counts deliberately have no persistent key and can overcount when acknowledgements are lost. The limiter uses the connecting address transiently. The application stores no address. Keep request logging disabled and review zone-level logging separately.

## Deployment

The production database ID for `bay-telemetry` is set in `wrangler.jsonc` under the `DB` binding. Cloudflare Access protects the dashboard and its files. Confirm the account, database ID and [Access application settings](DASHBOARD.md) before deploying. Keep workers.dev and preview URLs disabled. Public GitHub issue creation is optional and off unless configured. See [feedback uploads](FEEDBACK.md).

From this folder, authenticate with Wrangler and apply outstanding migrations before deploying the Worker.

```sh
pnpm exec wrangler login
pnpm exec wrangler d1 info bay-telemetry
pnpm exec wrangler d1 migrations apply bay-telemetry --remote
pnpm exec wrangler deploy --dry-run
pnpm exec wrangler deploy
```

Run `node scripts/telemetry/selftest.mjs` from the repository root without credentials. It posts a synthetic launch with a fresh UUID and checks D1 for the same row. The release job requires the Worker to return the UUID read from D1 on every main release. Verify dashboard denial without Access and check the nightly for 24 hours before promoting to stable.

## Maintenance

At 00:30 UTC the Worker recomputes affected daily aggregates and removes expired data. The raw window is 14 days, with 90 days for logs, exceptions and freezes. Report text and anonymous daily aggregates persist. Pending reports expire after 24 hours. Completed reports retain attachments for 180 days. The 150 MB budget covers all encoded attachment data, including pending uploads. When it fills, people can still submit reports without files.

Use [D1 Time Travel for production recovery](BACKUP.md). Check the target time and pause writers before a restore. Verify totals and reapply expiry before resuming traffic. To rehearse a restore with synthetic aggregate data, run `python3 -I scripts/telemetry/backup.py --local` from the repository root. It uses temporary local databases and checks that only daily aggregates survive the export. This rehearsal creates no production backup.

For an ingest outage, roll back to the previous compatible Worker or temporarily respond with 503. Do not point clients at an older schema. Monitor 429 and 503 responses, storage and daily row quotas. A malformed batch receives 400 and is discarded, so test both halves of a schema change together.
