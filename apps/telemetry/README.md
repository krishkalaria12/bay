# Bay telemetry

The Worker owns the OTLP endpoint, private dashboard, report uploads and daily maintenance. It requires a D1 database and private R2 bucket. Use the standalone pnpm workspace here. All local commands below use simulated storage.

```sh
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test
pnpm migrate
pnpm dev
```

Run `node scripts/telemetry/contract.mjs` from the repository root to send synthetic Rust events to a fresh local Worker and verify D1 rows. Add the relative path to a development executable under `target` as an argument to run the desktop migration, freeze, quit, dry-run and opt-out checks as well. Use [the local collector](FEEDBACK.md) for interactive testing. Point a scratch build at its printed URL using `BAY_TEST_TELEMETRY_ENDPOINT` and a separate `BAY_DATA_DIR`. The test endpoint must be loopback. Development copies without an endpoint simulate success without sending traffic.

## Cutover

Every request needs a registered public app key. For OTLP the key is the exact `service.name` followed by `-v1`. Registered services are `bay-desktop`, `bay-cli`, `bay-site`, `bay-ios` and `bay-android`. The key labels the sender and is public. It grants no read access. The Worker rejects missing keys, unknown events and legacy batches. Upgraded clients retain valid saved consent and discard the old queue. Older binaries can keep retrying until upgraded. Deploy the Worker before releasing clients.

The schema in `crates/core/bay-telemetry/events.json` feeds the Rust sanitizer, disclosure UI and Worker. Event UUIDs deduplicate delivery. Daily counts deliberately have no persistent key and can overcount when acknowledgements are lost. The limiter uses the connecting address transiently. The application stores no address. Keep request logging disabled and review zone-level logging separately.

## Provisioning

From this folder, authenticate with Wrangler and select the Bay account. Create resources once. If they exist, verify their names and lifecycle rules first.

```sh
pnpm exec wrangler login
pnpm exec wrangler d1 create bay-telemetry
pnpm exec wrangler r2 bucket create bay-telemetry-reports
pnpm exec wrangler r2 bucket lifecycle add bay-telemetry-reports expire-reports feedback/ --expire-days 180 --abort-multipart-days 2
```

Replace the local placeholder in `wrangler.jsonc` with the returned D1 ID. Configure [Cloudflare Access and symbol resolution](DASHBOARD.md). Set the dashboard team domain and audience via Wrangler secrets or deployment variables. Leave GitHub issue creation disabled unless you intend to create public issues for submissions. See [feedback uploads](FEEDBACK.md). Keep workers.dev, preview URLs and public bucket access disabled.

```sh
pnpm exec wrangler d1 migrations apply bay-telemetry --remote
pnpm exec wrangler deploy --dry-run
pnpm exec wrangler deploy
```

Run `node scripts/telemetry/selftest.mjs` from the repository root with the account, database ID and scoped token documented in DASHBOARD.md. It posts a synthetic launch with a fresh UUID and checks D1 for the same row. The release job runs this check on main after the database variable is configured. Verify dashboard denial without Access and check the nightly for 24 hours before promoting to stable.

## Maintenance

At 00:30 UTC the Worker recomputes affected daily aggregates and removes expired data. The raw window is 14 days, with 90 days for logs, exceptions and freezes. Report text and anonymous daily aggregates persist. R2 expires attachments independently. Use D1 Time Travel for short-term recovery. Configure [weekly backups to R2](BACKUP.md). Keep archival backups restricted to anonymous aggregates so they never extend raw event or contact retention. Restore into an isolated database first, validate totals and reapply expiry before connecting a Worker.

For an ingest outage, roll back to the previous compatible Worker or temporarily respond with 503. Do not point clients at an older schema. Monitor 429 and 503 responses, storage and daily row quotas. A malformed batch receives 400 and is discarded, so test both halves of a schema change together.
