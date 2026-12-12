// The public ingest key is checked at the router. Only possession of the
// per-report random bearer token grants access to an upload or completion.
import { createHash, timingSafeEqual } from "node:crypto";
import type { Env } from "./env";

const day = 86_400_000;
const fileName = /^[a-z0-9][a-z0-9_.-]{0,79}$/i;
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const sizes = new Map([
  ["recording", 100],
  ["trace", 50],
  ["events", 10],
  ["crash", 10],
  ["other", 10],
]);
type Attachment = { name: string; kind: string; bytes: number };
type Report = {
  id: string;
  created_at: number;
  completed_at: number | null;
  install_id: string | null;
  kind: string;
  attachments: string;
  token_hash: string;
  issue_number: number | null;
  issue_claimed_at: number | null;
  watch_until: number | null;
};

const reply = (value: unknown, status = 200) => Response.json(value, { status, headers: { "Cache-Control": "no-store" } });
const fail = (status: number, error: string, message: string) => reply({ error, message }, status);
const unavailable = () => fail(503, "storage", "Temporarily unavailable. Retry this request.");
const digest = (token: string) => createHash("sha256").update(token).digest();

function displayName(value: string) {
  // UUIDv7 starts with a timestamp. The random suffix distinguishes installations.
  const id = value.slice(-6);
  const word = ["Amber", "Bright", "Calm", "Daring", "Gentle", "Merry", "Quiet", "Swift"];
  const animal = ["Badger", "Finch", "Fox", "Heron", "Lynx", "Otter", "Panda", "Seal"];
  return word[parseInt(id.slice(0, 2), 16) % 8] + " " + animal[parseInt(id.slice(2, 4), 16) % 8];
}

function text(value: unknown, max: number): value is string {
  return typeof value === "string" && value.trim().length > 0 && Array.from(value).length <= max;
}

function attachments(input: unknown): Attachment[] | null {
  if (!Array.isArray(input) || input.length > 8) return null;
  const files: Attachment[] = [];
  for (const file of input) {
    if (
      !file ||
      typeof file.name !== "string" ||
      !fileName.test(file.name) ||
      files.some((f) => f.name === file.name) ||
      !Number.isSafeInteger(file.bytes) ||
      file.bytes < 1 ||
      file.bytes > (sizes.get(file.kind) ?? 0) * 1_000_000
    )
      return null;
    files.push({ name: file.name, kind: file.kind, bytes: file.bytes });
  }
  return files;
}

async function create(request: Request, env: Env) {
  const length = Number(request.headers.get("content-length"));
  if (!length) return fail(411, "length_required", "Supply Content-Length.");
  if (length > 65_536) return fail(413, "too_large", "Report metadata exceeds 64 KiB.");
  const data = await request.json<Record<string, unknown>>().catch(() => null);
  const files = attachments(data?.attachments ?? []);
  if (
    !data ||
    !files ||
    !text(data.title, 67) ||
    !text(data.description, 4000) ||
    typeof data.kind !== "string" ||
    !["bug", "slow", "idea", "other"].includes(data.kind) ||
    (data.contact != null && data.contact !== "" && !text(data.contact, 200)) ||
    (data.install_id != null && (typeof data.install_id !== "string" || !uuid.test(data.install_id))) ||
    (data.watch != null && typeof data.watch !== "boolean")
  )
    return fail(400, "invalid_report", "Invalid kind, title, description, contact, identity or attachment list.");
  const now = Date.now();
  const id = "FB-" + crypto.randomUUID().replaceAll("-", "").slice(0, 16).toUpperCase();
  const token = crypto.randomUUID() + crypto.randomUUID();
  await env.DB.prepare(`INSERT INTO feedback (id,created_at,install_id,kind,title,description,contact,attachments,watch_until,token_hash)
    VALUES (?,?,?,?,?,?,?,?,?,?)`)
    .bind(
      id,
      now,
      data.install_id ?? null,
      data.kind,
      data.title.trim(),
      data.description.trim(),
      data.contact || null,
      JSON.stringify(files),
      data.watch ? now + 14 * day : null,
      digest(token).toString("hex"),
    )
    .run();
  return reply(
    {
      id,
      name: displayName(data.install_id ?? id.slice(3)),
      upload_token: token,
      upload_urls: Object.fromEntries(files.map(({ name }) => [name, `/api/feedback/${id}/files/${name}`])),
      expires_at: new Date(now + day).toISOString(),
    },
    201,
  );
}

// Deliberately construct public text solely from generated and enumerated
// fields. No redactor can reliably identify every secret in a free-form report.
export function publicIssue(id: string, kind: string) {
  return { title: `Bay feedback ${id} (${kind})`, body: `Maintainers can review report ${id} in the private feedback inbox.` };
}

async function issueNumber(env: Env, row: Report) {
  if (row.issue_number || !env.GITHUB_TOKEN || !env.GITHUB_REPO) return row.issue_number;
  const now = Date.now();
  const claim = await env.DB.prepare(`UPDATE feedback SET issue_claimed_at=? WHERE id=? AND issue_number IS NULL
    AND (issue_claimed_at IS NULL OR issue_claimed_at<?) RETURNING id`)
    .bind(now, row.id, now - 300_000)
    .first();
  if (!claim) throw new Error("Issue creation already in progress");
  const headers = { Authorization: `Bearer ${env.GITHUB_TOKEN}`, "User-Agent": "bay-telemetry", "Content-Type": "application/json" };
  const issue = publicIssue(row.id, row.kind);
  // A lost response or failed database write can leave an issue on GitHub.
  // Reconcile by reference before reissuing a previously claimed request.
  if (row.issue_claimed_at !== null) {
    const search = await fetch("https://api.github.com/search/issues?q=" + encodeURIComponent(`repo:${env.GITHUB_REPO} is:issue in:title "${row.id}"`), {
      headers,
    });
    if (!search.ok) throw new Error("Issue lookup failed");
    const existing = (await search.json<{ items: { title: string; number: number }[] }>()).items.find((item) => item.title === issue.title);
    if (existing) return existing.number;
  }
  const response = await fetch(`https://api.github.com/repos/${env.GITHUB_REPO}/issues`, { method: "POST", headers, body: JSON.stringify(issue) });
  if (!response.ok) {
    // A definitive rejection can be retried at once. A transport failure
    // instead leaves the lease in place for reconciliation on the next try.
    await env.DB.prepare("UPDATE feedback SET issue_claimed_at=NULL WHERE id=? AND issue_claimed_at=?").bind(row.id, now).run();
    throw new Error("Issue creation failed");
  }
  return (await response.json<{ number: number }>()).number;
}

const partSize = 5 * 1024 * 1024;
type Parts = { upload_id: string; etags: string };

function parts(env: Env, id: string, file: string) {
  return env.DB.prepare("SELECT upload_id,etags FROM feedback_parts WHERE report_id=? AND name=?").bind(id, file).first<Parts>();
}

async function uploadPart(env: Env, id: string, file: Attachment, number: number, request: Request) {
  const size = Math.min(partSize, file.bytes - (number - 1) * partSize);
  if (
    file.bytes <= partSize ||
    !Number.isSafeInteger(number) ||
    number < 1 ||
    size <= 0 ||
    !request.body ||
    Number(request.headers.get("content-length")) !== size
  )
    return fail(400, "invalid_part", "Supply a valid part number and the exact part length.");
  const key = `feedback/${id}/${file.name}`;
  let state = await parts(env, id, file.name);
  if (!state) {
    const started = await env.REPORTS.createMultipartUpload(key);
    try {
      await env.DB.prepare("INSERT OR IGNORE INTO feedback_parts(report_id,name,upload_id) VALUES (?,?,?)").bind(id, file.name, started.uploadId).run();
      state = await parts(env, id, file.name);
    } finally {
      if (state?.upload_id !== started.uploadId) await started.abort();
    }
  }
  if (!state) return unavailable();
  if (!Object.hasOwn(JSON.parse(state.etags), number)) {
    const upload = env.REPORTS.resumeMultipartUpload(key, state.upload_id);
    const { etag } = await upload.uploadPart(number, request.body);
    await env.DB.prepare("UPDATE feedback_parts SET etags=json_set(etags,?,?) WHERE report_id=? AND name=?").bind(`$."${number}"`, etag, id, file.name).run();
  }
  return reply({ ok: true });
}

async function fileReady(env: Env, id: string, file: Attachment) {
  const key = `feedback/${id}/${file.name}`;
  const head = await env.REPORTS.head(key);
  if (head) return head.size === file.bytes;
  const state = await parts(env, id, file.name);
  if (!state) return false;
  const etags = JSON.parse(state.etags);
  const ordered = Array.from({ length: Math.ceil(file.bytes / partSize) }, (_, i) => ({ partNumber: i + 1, etag: etags[i + 1] }));
  if (ordered.some((part) => !part.etag)) return false;
  const object = await env.REPORTS.resumeMultipartUpload(key, state.upload_id).complete(ordered);
  return object.size === file.bytes;
}

async function complete(env: Env, row: Report, files: Attachment[], source: string) {
  const { id } = row;
  const name = displayName(row.install_id ?? id.slice(3));
  if (row.completed_at !== null) return reply({ id, name, issue_number: row.issue_number });
  for (const file of files) {
    if (!(await fileReady(env, id, file))) return fail(409, "missing_file", "Upload every declared attachment before completing.");
  }
  const issue = await issueNumber(env, row);
  const now = Date.now();
  const props = {
    kind: row.kind,
    attachments: files.length,
    bytes: files.reduce((n, f) => n + f.bytes, 0),
    watch: row.watch_until !== null,
    issue_number: issue,
  };
  // The event never duplicates the private description or contact details.
  await env.DB.batch([
    env.DB.prepare("DELETE FROM feedback_parts WHERE report_id=?").bind(id),
    env.DB.prepare("UPDATE feedback SET completed_at=?, issue_number=? WHERE id=? AND completed_at IS NULL").bind(now, issue, id),
    env.DB.prepare(`INSERT OR IGNORE INTO events
      (uuid,day,ts,event,install_id,session_id,source,app_version,channel,os,arch,env,country,ingest,props)
      VALUES (?,?,?,'feedback_submitted',?,'',?,'','','','','production',NULL,'feedback',?)`).bind(
      id,
      new Date(now).toISOString().slice(0, 10),
      now,
      row.install_id ?? "",
      source,
      JSON.stringify(props),
    ),
  ]);
  return reply({ id, name, issue_number: issue });
}

export async function feedback(request: Request, env: Env): Promise<Response> {
  const path = new URL(request.url).pathname;
  try {
    if (path === "/api/feedback" && request.method === "POST") return await create(request, env);
    const route = /^\/api\/feedback\/(FB-[0-9A-F]{16})\/(?:complete|files\/([^/]+))$/.exec(path);
    if (!route) return fail(404, "not_found", "Unknown feedback route.");
    const [, id, file] = route;
    if (request.method !== (file ? "PUT" : "POST")) return fail(405, "method", "Incorrect method.");
    const token = /^Bearer ([0-9a-f-]{72})$/.exec(request.headers.get("authorization") ?? "")?.[1];
    if (!token) return fail(401, "unauthorized", "Supply the upload token.");
    const row = await env.DB.prepare("SELECT * FROM feedback WHERE id=?").bind(id).first<Report>();
    if (!row || !timingSafeEqual(digest(token), Buffer.from(row.token_hash, "hex"))) return fail(403, "forbidden", "Invalid upload token.");
    if (Date.now() >= row.created_at + day) return fail(410, "expired", "The upload token expired.");
    const files: Attachment[] = JSON.parse(row.attachments);
    if (!file) return await complete(env, row, files, (request.headers.get("X-Bay-Key") ?? "").replace(/-v1$/, ""));
    if (row.completed_at !== null) return fail(409, "completed", "This report is complete.");
    const declared = files.find((f) => f.name === file);
    const part = new URL(request.url).searchParams.get("part");
    if (declared && part !== null) return await uploadPart(env, id, declared, Number(part), request);
    if (!declared || !request.body || Number(request.headers.get("content-length")) !== declared.bytes)
      return fail(400, "invalid_file", "Supply a declared file and its exact byte length.");
    // Stream directly to R2. Conditional writes keep retries from replacing a
    // previously accepted file while a concurrent completion is in flight.
    await env.REPORTS.put(`feedback/${id}/${file}`, request.body, { onlyIf: { etagDoesNotMatch: "*" } });
    return reply({ ok: true });
  } catch {
    return unavailable();
  }
}
