// The Worker reads back the synthetic launch in the same D1 transaction.
import { randomUUID } from "node:crypto";
import assert from "node:assert/strict";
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
assert.deepEqual(await response.json(), { uuid });
console.log("Telemetry self-test passed");
