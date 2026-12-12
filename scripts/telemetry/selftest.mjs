// Release gate. Never read the operator's profile or forward the D1 token to Bay.
import { randomUUID } from "node:crypto";
import assert from "node:assert/strict";
const { CLOUDFLARE_ACCOUNT_ID: account, TELEMETRY_D1_ID: database, TELEMETRY_D1_TOKEN: token } = process.env;
if (!/^[a-f0-9]{32}$/i.test(account ?? "") || !/^[a-f0-9-]{36}$/i.test(database ?? "") || !token)
  throw new Error("Set CLOUDFLARE_ACCOUNT_ID, TELEMETRY_D1_ID and TELEMETRY_D1_TOKEN");
const uuid = randomUUID();
const fields = (obj) => Object.entries(obj).map(([key, v]) => ({ key, value: typeof v === "boolean" ? { boolValue: v } : { stringValue: v } }));
const resource = {
  attributes: fields({
    "service.name": "bay-desktop",
    $environment: "selftest",
    $geoip_disable: true,
    $os: "macOS",
    channel: "nightly",
    arch: "arm64",
    $app_version: "0",
  }),
};
const attributes = fields({ uuid, distinct_id: randomUUID(), $session_id: randomUUID(), event: "app_launched", previous_session: "none" });
const record = { timeUnixNano: Date.now() + "000000", attributes, body: { stringValue: "app_launched" } };
const response = await fetch("https://baybrowser.in/otel/v1/logs", {
  method: "POST",
  redirect: "error",
  signal: AbortSignal.timeout(20000),
  headers: { "X-Bay-Key": "bay-desktop-v1", "Content-Type": "application/json" },
  body: JSON.stringify({ resourceLogs: [{ resource, scopeLogs: [{ logRecords: [record] }] }] }),
});
assert.equal(response.status, 200, "Telemetry ingest failed");
const check = await fetch(`https://api.cloudflare.com/client/v4/accounts/${account}/d1/database/${database}/query`, {
  method: "POST",
  redirect: "error",
  signal: AbortSignal.timeout(20000),
  headers: { Authorization: "Bearer " + token, "Content-Type": "application/json" },
  body: JSON.stringify({ sql: "SELECT uuid FROM events WHERE uuid=? AND env='selftest' AND event='app_launched' AND country IS NULL", params: [uuid] }),
});
assert.equal(check.status, 200, "D1 read failed");
assert.deepEqual((await check.json()).result[0].results, [{ uuid }]);
console.log("Telemetry self-test passed");
