# Private telemetry dashboard

Create a self-hosted Cloudflare Access application for `baybrowser.in/dash` and its subpaths, including `/dash/api/*` and `/dash/files/*`. Allow only the operator accounts. Set these Worker variables before deploying.

| Variable | Value |
| --- | --- |
| `ACCESS_TEAM_DOMAIN` | Bare hostname such as `team.cloudflareaccess.com` |
| `ACCESS_AUD` | Audience tag for this Access application |

The Worker verifies the signed application token against the [team's rotating public keys](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/). It denies access if either variable is absent. Keep the dashboard and private attachments out of cache rules. Check in a signed-out browser that the page, named queries and files all require authentication.

The dashboard uses UTC, production events and completed reports. Daily, ISO weekly and monthly counters are anonymous. A retry after a lost acknowledgement can increase these counters. Retention uses opted-in launches only. Performance means are averages across received summaries. Storage writes are estimates by event date. Check Cloudflare analytics for billable counts.

The performance report includes stalls, memory, CPU, frame totals, caught blocker and plugin panics, and counts and 95th-percentile timings for tab switches, new tabs, navigation and suggestions. The usage report puts fields ending in `_failed`, `_refused`, `_not_imported` or `_gone` first, then sorts each group by action count before limiting the result to 250 rows. The website report shows page views, download clicks, script errors and mean Largest Contentful Paint (LCP) in milliseconds.

## Local and terminal checks

From the repository root, run `node --test scripts/telemetry-sql.test.mjs`. After installing the Worker's dependencies and applying its local migrations, run the following.

```sh
BAY_D1_LOCAL=1 node scripts/telemetry-sql.mjs "SELECT event,count(*) FROM events GROUP BY event"
BAY_D1_LOCAL=1 node scripts/stats-snapshot.mjs
BAY_D1_LOCAL=1 node scripts/update-checks.mjs 14
```

Omit `BAY_D1_LOCAL` for production with a Wrangler login. The query script wraps a single SELECT or WITH statement and returns up to 500 rows. Use it only with trusted operators. The underlying Wrangler session still has its own account permissions. The web dashboard has no SQL input.

## Crash and freeze symbols

Set the Actions variables `CLOUDFLARE_ACCOUNT_ID` and `TELEMETRY_D1_ID`, and secret `TELEMETRY_D1_TOKEN` with D1 query and write access for telemetry. Restrict that credential to the smallest scope the account supports. The scheduled workflow stays off until the variables exist. Run `python3 -I scripts/test_telemetry_symbols.py` on an arm64 Mac with Xcode for a real dSYM round trip.

Each macOS release indexes its app dSYM artifact by both image UUIDs and the engine tree. Every 30 minutes the resolver fetches up to 500 distinct unresolved image offsets, looks up successful main release runs, checks Chromium against the published SHA-256, and verifies each Mach-O UUID before invoking atos. Symbols are stored once per image and offset. The resolver handles the arm64 app and Chromium framework. Frames from unsupported images, expired artifacts and builds predating the index remain offsets. The page shows the latest stack for each signature.
