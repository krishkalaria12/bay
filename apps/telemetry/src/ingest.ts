import { properties, uuid, version, type Attributes, type Scalar } from "./schema";
import { day } from "./rollup";

const MAX_BYTES = 512 * 1024;
const limit = 100;

function check(condition: unknown): asserts condition {
  if (!condition) throw new Error("invalid batch");
}
function object(value: unknown): Record<string, unknown> {
  check(value && typeof value === "object" && !Array.isArray(value));
  return value as Record<string, unknown>;
}
function list(value: unknown): unknown[] {
  check(Array.isArray(value) && value.length > 0 && value.length <= limit);
  return value;
}
function attributes(value: unknown): Attributes {
  check(Array.isArray(value) && value.length <= 512);
  const out: Attributes = Object.create(null);
  for (const entry of value) {
    const { key, value: raw } = object(entry);
    check(typeof key === "string" && !Object.hasOwn(out, key));
    const v = object(raw);
    check(Object.keys(v).length === 1);
    if (typeof v.stringValue === "string") out[key] = v.stringValue;
    else if (typeof v.boolValue === "boolean") out[key] = v.boolValue;
    else if (typeof v.doubleValue === "number" && Number.isFinite(v.doubleValue)) out[key] = v.doubleValue;
    else if (
      (typeof v.intValue === "string" || typeof v.intValue === "number") &&
      /^-?\d+$/.test(String(v.intValue)) &&
      Number.isSafeInteger(Number(v.intValue))
    )
      out[key] = Number(v.intValue);
    else throw new Error("invalid attribute");
  }
  return out;
}
function match(value: Scalar | undefined, pattern: RegExp) {
  return typeof value === "string" && pattern.test(value) ? value : "";
}
function statement(db: D1Database, source: string, resource: Attributes, record: Record<string, unknown>, country: string | null, now: number) {
  const a = attributes(record.attributes);
  const event = a.event;
  check(typeof event === "string" && event.length > 0 && match(a.uuid, uuid) && event !== "feedback_submitted");
  check((source === "bay-site") === event.startsWith("site_"));
  check(typeof record.timeUnixNano === "string" && /^\d{16,20}$/.test(record.timeUnixNano));
  const ts = Math.min(Number(BigInt(record.timeUnixNano) / 1000000n), now + 300000);
  const date = day(ts);
  const props = properties(event, a);
  // The CLI key is for feedback. Retired CLI events can only be discarded.
  check(source !== "bay-cli" || !props);
  const app = match(resource.$app_version, version);
  const channel = match(resource.channel, /^(stable|nightly)$/);
  const os = match(resource.$os, /^(macos|windows|linux|ios|android)$/i);
  const arch = match(resource.arch, /^(arm64|aarch64|x86_64|x64|arm|x86|armv7|arm64-v8a)$/);
  const env = match(resource.$environment, /^(production|test|dev|selftest)$/);
  check(env);
  if (event === "daily_active") {
    check(props && app && channel && os && arch && Number.isInteger(props.os_major));
    check(a.distinct_id === undefined && a.$session_id === undefined && a.watch_report === undefined);
    const flags = [props.first, props.weekly, props.monthly];
    check(flags.every((f) => typeof f === "boolean"));
    // A non-production probe must never change the public active totals.
    if (env !== "production") return;
    return db
      .prepare(`INSERT INTO daily_active VALUES (?,?,?,?,?,?,?,?,?,1)
 ON CONFLICT DO UPDATE SET count=count+1`)
      .bind(date, app, channel, os, props.os_major, arch, ...flags.map(Number));
  }
  const site = source === "bay-site";
  const install = site ? "" : match(a.distinct_id, uuid);
  const session = site ? "" : match(a.$session_id, uuid);
  check(site || (install && session));
  // Older clients can send retired events alongside current diagnostics.
  if (!props) return;
  if (event === "usage_counts") {
    check(!["tabs", "windows", "profiles"].some((k) => Object.hasOwn(a, k)));
    if (!Object.keys(props).length) return;
  }
  if (event === "site_vital" && props.metric !== "LCP") return;
  // Once the raw rows expire, recomputing that day from an offline retry
  // would overwrite the complete aggregate with a partial sample.
  const retention = ["$exception", "app_freeze", "log"].includes(event) ? 90 : 14;
  if (date < day(now - retention * 86400000)) return;
  if (event === "app_launched" && source === "bay-desktop") check(props.previous_session);
  if (event === "app_session_ended") check(typeof props.duration_minutes === "number");
  if (!site) {
    const watch = match(a.watch_report, /^FB-[A-F0-9]{16}$/);
    if (watch) props.watch_report = watch;
    for (const key of ["$app_build", "$os_version", "engine_version"]) {
      const value = match(resource[key], version);
      if (value) props[key] = value;
    }
  }
  const common = [install, session, source, app, channel, os, arch, env, resource.$geoip_disable === true ? null : country, source + "-v1"];
  if (event === "log") {
    const { level, message, ...rest } = props;
    check(level && message);
    return db
      .prepare("INSERT OR IGNORE INTO logs VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
      .bind(a.uuid, date, ts, level, message, ...common, JSON.stringify(rest));
  }
  return db.prepare("INSERT OR IGNORE INTO events VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)").bind(a.uuid, date, ts, event, ...common, JSON.stringify(props));
}
export async function ingest(request: Request, db: D1Database, source: string) {
  if (request.method !== "POST") return new Response(null, { status: 405, headers: { Allow: "POST" } });
  const tooLarge = () => new Response(null, { status: 413 });
  if (Number(request.headers.get("content-length")) > MAX_BYTES) return tooLarge();
  const batch: D1PreparedStatement[] = [];
  let count = 0;
  let probe: D1PreparedStatement | undefined;
  const now = Date.now();
  const country = typeof request.cf?.country === "string" && /^[A-Z]{2}$/.test(request.cf.country) ? request.cf.country : null;
  try {
    const reader = request.body?.getReader();
    check(reader);
    let bytes = 0;
    const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });
    let text = "";
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      bytes += value.byteLength;
      if (bytes > MAX_BYTES) {
        void reader.cancel();
        return tooLarge();
      }
      text += decoder.decode(value, { stream: true });
    }
    const data = object(JSON.parse(text + decoder.decode()));
    for (const logs of list(data.resourceLogs)) {
      const { resource, scopeLogs } = object(logs);
      const attrs = attributes(object(resource).attributes);
      check(attrs["service.name"] === source);
      for (const scope of list(scopeLogs)) {
        for (const record of list(object(scope).logRecords)) {
          check(++count <= limit);
          const item = object(record);
          const insert = statement(db, source, attrs, item, country, now);
          if (!insert) continue;
          batch.push(insert);
          if (source === "bay-desktop" && attrs.$environment === "selftest" && attrs.$geoip_disable === true) {
            const fields = attributes(item.attributes);
            if (fields.event === "app_launched") {
              // Read back only the synthetic request's own ID. No general read API or CI database credential.
              probe = db
                .prepare(
                  "SELECT uuid FROM events WHERE uuid=? AND session_id=? AND install_id=? AND env='selftest' AND event='app_launched' AND country IS NULL",
                )
                .bind(fields.uuid, fields.$session_id, fields.distinct_id);
            }
          }
        }
      }
    }
  } catch {
    return new Response(null, { status: 400 });
  }
  try {
    if (probe && count === 1) {
      const [, readback] = await db.batch([...batch, probe]);
      if (!readback?.results.length) throw new Error("Missing release probe");
      return Response.json(readback.results[0]);
    }
    if (batch.length) await db.batch(batch);
    return Response.json({});
  } catch {
    return new Response(null, { status: 503, headers: { "Retry-After": "60" } });
  }
}
