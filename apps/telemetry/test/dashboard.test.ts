import { applyD1Migrations, type D1Migration } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { beforeAll, expect, test, vi } from "vitest";
import { exportJWK, generateKeyPair, SignJWT } from "jose";
import { dashboard } from "../src/dashboard";
import { queries } from "../src/dashboard-queries";
import type { Env } from "../src/env";

const bindings = env as unknown as Env & { TEST_MIGRATIONS: D1Migration[] };
beforeAll(() => applyD1Migrations(bindings.DB, bindings.TEST_MIGRATIONS));
const config = { ...bindings, ACCESS_TEAM_DOMAIN: "bay.cloudflareaccess.com", ACCESS_AUD: "private-dashboard" };
const get = (path: string, token = "") =>
  dashboard(
    new Request("https://baybrowser.in/dash" + path, {
      headers: { "Cf-Access-Jwt-Assertion": token },
    }),
    config,
  );

test("all routes require a verified Cloudflare Access application token", async () => {
  for (const path of ["", "/api/people", "/files/FB-1122334455667788/a.zip"]) {
    expect((await get(path)).status).toBe(403);
    expect((await get(path, "abc.def.ghi")).status).toBe(403);
  }
  const { privateKey, publicKey } = await generateKeyPair("RS256");
  const issue = (aud: string, exp: string) =>
    new SignJWT({ email: "admin@example.org" })
      .setProtectedHeader({ alg: "RS256", kid: "one" })
      .setIssuer("https://bay.cloudflareaccess.com")
      .setSubject("user")
      .setAudience(aud)
      .setExpirationTime(exp)
      .sign(privateKey);
  const key = { ...(await exportJWK(publicKey)), kid: "one" };
  vi.stubGlobal("fetch", async (url: string) => {
    expect(url.toString()).toBe("https://bay.cloudflareaccess.com/cdn-cgi/access/certs");
    return Response.json({ keys: [key] });
  });
  try {
    const token = await issue(config.ACCESS_AUD, "1m");
    expect((await get("", await issue("different-app", "1m"))).status).toBe(403);
    expect((await get("", await issue(config.ACCESS_AUD, "-1m"))).status).toBe(403);
    const page = await get("", token);
    expect(page.status).toBe(200);
    expect(page.headers.get("cache-control")).toContain("no-store");
    expect(page.headers.get("content-security-policy")).toContain("script-src 'nonce-");
    expect((await get("/api/constructor", token)).status).toBe(404);
    expect((await get("/api/timeline?id=invalid", token)).status).toBe(400);
    expect((await get("/api/health", token)).status).toBe(200);
  } finally {
    vi.unstubAllGlobals();
  }
});

test("all reports execute on D1, exclude test data and resolve named frames", async () => {
  const db = bindings.DB;
  const id = crypto.randomUUID();
  const image = crypto.randomUUID().toUpperCase();
  await db.prepare("INSERT INTO frame_symbols VALUES(?,42,'render')").bind(image).run();
  const record = (event: string, environment: string, props: object, version = "1") =>
    db
      .prepare(`INSERT INTO events
    (uuid,day,ts,event,install_id,session_id,source,app_version,channel,os,env,ingest,props)
    VALUES (?,date('now'),?,?,?,?, 'bay-desktop',?,'nightly','macOS',?,'key',?)`)
      .bind(crypto.randomUUID(), version === "1" ? 1 : 2, event, id, id, version, environment, JSON.stringify(props));
  await db.batch([
    record("app_launched", "selftest", { previous_session: "unclean" }),
    record("app_launched", "production", { previous_session: "clean" }),
    record("perf_summary", "production", { memory_total_mb: 64, blocker_panics_caught: 1, plugin_panics_caught: 2 }),
    record("perf_summary", "production", { memory_total_mb: 96, history_queries: 4, history_query_us: 2400, blocker_scriptlet_lookups: 0 }, "2"),
    record("$exception", "production", { signature: "test", frames: JSON.stringify([{ image_uuid: image, offset: 42 }]) }),
    record("app_freeze", "production", { signature: "slow" }),
    record("settings_snapshot", "production", { setting_sync: true }),
  ]);
  for (const [name, sql] of Object.entries(queries)) {
    const stmt = db.prepare(sql);
    const { results } = await (name === "timeline" ? stmt.bind(id) : stmt).all();
    if (name === "health") expect(results[0]).toMatchObject({ launches: 1, unclean_pct: 0, crash_free_pct: 0 });
    if (name === "errors") expect(results[0]).toMatchObject({ signature: "test", latest_stack: "render" });
    if (name === "performance") {
      expect(results).toContainEqual(expect.objectContaining({ metric: "blocker_panics_caught", peak: 1 }));
      expect(results).toContainEqual(expect.objectContaining({ metric: "plugin_panics_caught", peak: 2 }));
      expect(results).toContainEqual(expect.objectContaining({ metric: "history_queries", peak: 4 }));
      expect(results).toContainEqual(expect.objectContaining({ metric: "history_query_us", peak: 2400 }));
      expect(results).toContainEqual(expect.objectContaining({ metric: "blocker_scriptlet_lookups", peak: 0 }));
    }
    if (name === "regressions") expect(results[0]).toMatchObject({ trend: "Worse", change_pct: 50 });
    if (name === "timeline") expect(results).toHaveLength(6);
  }
});

test("usage keeps rare failures ahead of frequent actions at the row limit", async () => {
  const db = bindings.DB;
  await db
    .prepare(`INSERT INTO usage_daily
    WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<250)
    SELECT date('now'),'1','macOS','nightly','action_'||i,i+10,1 FROM n`)
    .run();
  const failures = ["a_failed", "b_refused", "c_not_imported", "d_gone"];
  for (const field of failures) {
    await db.prepare("INSERT INTO usage_daily VALUES(date('now'),'1','macOS','nightly',?,1,1)").bind(field).run();
  }
  const { results } = await db.prepare(queries.usage).all();
  expect(results).toHaveLength(250);
  expect(
    results
      .slice(0, 4)
      .map((row) => row.field)
      .sort(),
  ).toEqual(failures);
  expect(results[4]).toMatchObject({ field: "action_250" });
});
