import { applyD1Migrations, type D1Migration } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { beforeAll, beforeEach, expect, test, vi } from "vitest";
import type { Env } from "../src/env";
import worker from "../src/index";
import { rollup } from "../src/rollup";
import { siteRequest } from "../../web/src/lib/telemetry";

const bindings = env as unknown as Env & { TEST_MIGRATIONS: D1Migration[] };
const db = bindings.DB;
beforeAll(() => applyD1Migrations(db, bindings.TEST_MIGRATIONS));
beforeEach(async () => {
  await db.prepare("DELETE FROM events").run();
});
const url = "https://baybrowser.in/otel/v1/logs";
const key = "bay-desktop-v1";
const now = Date.now();
const yesterday = now - 86400000;
const install = crypto.randomUUID();
const session = crypto.randomUUID();
const attrs = (obj: Record<string, unknown>) =>
  Object.entries(obj).map(([key, v]) => ({
    key,
    value: typeof v === "number" ? { intValue: String(v) } : typeof v === "boolean" ? { boolValue: v } : { stringValue: v },
  }));
function record(event: string, props: Record<string, unknown>, ms = yesterday) {
  return {
    timeUnixNano: ms + "000000",
    attributes: attrs({ uuid: crypto.randomUUID(), event, ...(event === "daily_active" ? {} : { distinct_id: install, $session_id: session }), ...props }),
  };
}
function payload(records: unknown[], resource = {}) {
  return JSON.stringify({
    resourceLogs: [
      {
        resource: {
          attributes: attrs({
            "service.name": "bay-desktop",
            $environment: "production",
            $app_version: "1.7.0",
            $os: "macOS",
            arch: "arm64",
            channel: "nightly",
            $geoip_disable: true,
            ...resource,
          }),
        },
        scopeLogs: [{ logRecords: records }],
      },
    ],
  });
}
// Exercise the quota response separately so unrelated requests don't exhaust a shared local limit.
const unlimited = { ...bindings, LIMITER: { limit: async () => ({ success: true }) } };
const post = (body: string, token = key, env: Env = unlimited) =>
  worker.fetch(new Request(url, { method: "POST", headers: { "X-Bay-Key": token }, body }), env);
test("invalid keys and malformed records reject the entire batch", async () => {
  const launch = record("app_launched", { previous_session: "none" });
  for (const token of ["", "unknown", "bay-site-v1"]) expect((await post(payload([launch]), token)).status).toBe(token === "bay-site-v1" ? 400 : 403);
  expect((await post("x".repeat(600000))).status).toBe(413);
  for (const invalid of [
    record("app_launched", { previous_session: "first" }),
    record("usage_counts", { tabs: 5, profiles: 1, windows: 2 }),
    record("retired_event", { uuid: "bad" }),
    record("retired_event", { distinct_id: "bad" }),
    { ...record("retired_event", {}), timeUnixNano: "bad" },
    record("site_retired", {}),
    record("feedback_submitted", {}),
    record("", {}),
    record("app_session_ended", { duration_minutes: 1, $session_id: "" }),
  ]) {
    expect((await post(payload([launch, invalid]))).status).toBe(400);
  }
  expect(await db.prepare("SELECT uuid FROM events WHERE event='app_launched'").first()).toBeNull();
});
test("retired events and empty usage summaries do not discard crashes", async () => {
  const retired = record("retired_event", {});
  const usage = record("usage_counts", { retired_counter: 3 });
  expect((await post(payload([usage]))).status).toBe(200);
  expect((await post(payload([retired, record("constructor", {}), usage, record("$exception", {})]))).status).toBe(200);
  expect((await db.prepare("SELECT event FROM events").all()).results).toEqual([{ event: "$exception" }]);
  expect((await post(payload([retired], { $environment: "bad" }))).status).toBe(400);
  const data = JSON.parse(payload(Array(51).fill(retired)));
  data.resourceLogs.push(data.resourceLogs[0]);
  expect((await post(JSON.stringify(data))).status).toBe(400);
});

test("old CLI telemetry is acknowledged without allowing other writes", async () => {
  const cli = (...names: string[]) =>
    post(
      payload(
        names.map((name) => record(name, {})),
        { "service.name": "bay-cli" },
      ),
      "bay-cli-v1",
    );
  expect((await cli("cli_command", "computer_action")).status).toBe(200);
  expect((await cli("$exception")).status).toBe(400);
  expect((await cli("daily_active")).status).toBe(400);
  expect(await db.prepare("SELECT * FROM events").first()).toBeNull();
});

test("dedupe, filtering, cross-day rollups and retention", async () => {
  const expired = payload([record("usage_counts", { tabs_opened: 33 }, now - 16 * 86400000)]);
  expect((await post(expired)).status).toBe(200);
  expect(await db.prepare("SELECT day FROM pending_days").first()).toBeNull();
  const batch = payload([
    record("usage_counts", { tabs_opened: 4, website: "https://private.test", ip: "1.2.3.4" }),
    record("perf_summary", { stall_250_500: 2, stall_500_1000: 1 }),
    record("log", { level: "warn", message: "private@secret.test" }),
    record("app_freeze", { freeze_ms: 500 }),
  ]);
  for (let i = 0; i < 2; i++) expect((await post(batch)).status).toBe(200);
  const row = await db.prepare("SELECT count(*) AS n,props,country FROM events WHERE event='usage_counts'").first();
  expect(row).toEqual({ n: 1, props: '{"tabs_opened":4}', country: null });
  expect(await db.prepare("SELECT message FROM logs").first("message")).toBe("<redacted>");
  await rollup(db, now);
  await rollup(db, now);
  expect(await db.prepare("SELECT total,installs FROM usage_daily").first()).toEqual({ total: 4, installs: 1 });
  expect(await db.prepare("SELECT sum(n) FROM perf_daily").first("sum(n)")).toBe(3);
  await post(payload([record("usage_counts", { tabs_opened: 3 })]));
  await rollup(db, now + 86400000);
  expect(await db.prepare("SELECT total FROM usage_daily").first("total")).toBe(7);
  await rollup(db, now + 15 * 86400000);
  expect(await db.prepare("SELECT group_concat(event) AS events FROM events").first("events")).toBe("app_freeze");
  await rollup(db, now + 91 * 86400000);
  expect(await db.prepare("SELECT * FROM logs").first()).toBeNull();
  expect(await db.prepare("SELECT * FROM events").first()).toBeNull();
});
test("daily counts are anonymous and isolated from test builds", async () => {
  const flags = { os_major: 15, first: true, weekly: true, monthly: true };
  const ping = record("daily_active", flags);
  expect((await post(payload([ping]))).status).toBe(200);
  expect((await post(payload([ping], { $environment: "test" }))).status).toBe(200);
  expect((await post(payload([record("daily_active", { ...flags, distinct_id: install })]))).status).toBe(400);
  expect(await db.prepare("SELECT sum(count) AS n FROM daily_active").first("n")).toBe(1);
  expect(await db.prepare("SELECT uuid FROM events WHERE event='daily_active'").first()).toBeNull();
});
test("the site emits valid records without persistent identifiers", async () => {
  const old = record("site_vital", { metric: "CLS", value: 1 });
  expect((await post(payload([old], { "service.name": "bay-site" }), "bay-site-v1")).status).toBe(200);
  expect(await db.prepare("SELECT * FROM events").first()).toBeNull();
  const init = siteRequest({ event: "site_vital", metric: "LCP", value: 123 });
  expect((await worker.fetch(new Request(url, { body: init.body, method: init.method, headers: init.headers }), bindings)).status).toBe(200);
  expect(await db.prepare("SELECT install_id,session_id,props FROM events WHERE event='site_vital'").first()).toEqual({
    install_id: "",
    session_id: "",
    props: '{"value":123,"metric":"LCP"}',
  });
});
test("quota and D1 failures return retryable statuses", async () => {
  const batch = payload([record("app_launched", { previous_session: "clean" })]);
  expect((await post(batch, key, { ...bindings, LIMITER: { limit: async () => ({ success: false }) } })).status).toBe(429);
  const fail = vi.spyOn(db, "batch").mockRejectedValueOnce(new Error("offline"));
  try {
    expect((await post(batch)).status).toBe(503);
  } finally {
    fail.mockRestore();
  }
});

test("release readback is bound to the submitted synthetic session", async () => {
  const uuid = crypto.randomUUID();
  const probe = (sessionId: string) =>
    post(payload([record("app_launched", { uuid, previous_session: "none", $session_id: sessionId })], { $environment: "selftest" }));
  expect(await (await probe(session)).json()).toEqual({ uuid });
  expect((await probe(crypto.randomUUID())).status).toBe(503);
});
