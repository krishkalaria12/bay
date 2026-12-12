import { applyD1Migrations, type D1Migration } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { beforeAll, expect, test, vi } from "vitest";
import { feedback, publicIssue } from "../src/feedback";
import type { Env } from "../src/env";

const bindings = env as unknown as Env & { TEST_MIGRATIONS: D1Migration[] };
beforeAll(() => applyD1Migrations(bindings.DB, bindings.TEST_MIGRATIONS));
function send(path: string, body?: string, token?: string, method = "POST") {
  const headers = new Headers({ "X-Bay-Key": "bay-cli-v1" });
  if (body) headers.set("Content-Length", String(new TextEncoder().encode(body).length));
  if (token) headers.set("Authorization", "Bearer " + token);
  const init: RequestInit = { method, body, headers };
  return feedback(new Request("https://baybrowser.in/api/feedback" + path, init), bindings);
}
const report = {
  kind: "bug",
  title: "private /Users/jo/test",
  description: "https://example.org/path?q=secret",
  contact: "name@example.org",
  install_id: "0a0706ab-f048-46ef-baa9-72aef3caf07f",
  watch: true,
};
const file = { name: "recording.mp4", kind: "recording", bytes: 4 };

test("reject malformed or oversized attachments before storing a report", async () => {
  for (const attachments of [
    [{ ...file, name: "../outside" }],
    [{ ...file, bytes: 100_000_001 }],
    [file, file],
    [{ ...file, bytes: -1 }],
    [{ ...file, kind: "unknown" }],
  ]) {
    expect((await send("", JSON.stringify({ ...report, attachments }))).status).toBe(400);
  }
  expect((await send("", JSON.stringify({ ...report, title: "a".repeat(68) }))).status).toBe(400);
  expect((await send("", "a".repeat(65_537))).status).toBe(413);
});

test("one private R2 object and one receipt survive retries", async () => {
  const created = await send("", JSON.stringify({ ...report, attachments: [file] }));
  expect(created.status).toBe(201);
  const {
    id,
    name,
    upload_token: token,
    upload_urls,
  } = await created.json<{ id: string; name: string; upload_token: string; upload_urls: Record<string, string> }>();
  expect(name).toBe("Calm Badger");
  const path = "/" + id + "/files/" + file.name;
  expect(upload_urls[file.name]).toBe("/api/feedback" + path);
  const complete = () => send("/" + id + "/complete", undefined, token);
  expect((await complete()).status).toBe(409);
  expect((await send(path, "abcd", "a".repeat(72), "PUT")).status).toBe(403);
  expect((await send(path, "abc", token, "PUT")).status).toBe(400);
  expect((await send(path, "abcd", token, "PUT")).status).toBe(200);
  expect((await send(path, "new!", token, "PUT")).status).toBe(200);
  expect(await (await bindings.REPORTS.get("feedback" + path.replace("/files/", "/")))?.text()).toBe("abcd");
  expect((await complete()).status).toBe(200);
  expect((await complete()).status).toBe(200);
  expect((await send(path, "abcd", token, "PUT")).status).toBe(409);
  const receipt = await bindings.DB.prepare("SELECT props FROM events WHERE uuid=?").bind(id).all();
  expect(receipt.results).toHaveLength(1);
  const publicData = JSON.stringify([receipt.results, publicIssue(id, report.kind)]);
  for (const secret of [report.description, report.title, report.contact, file.name, token]) expect(publicData).not.toContain(secret);
  await bindings.DB.prepare("UPDATE feedback SET created_at=0 WHERE id=?").bind(id).run();
  expect((await complete()).status).toBe(410);
});

test("multipart recordings resume and assemble in order", async () => {
  const partSize = 5 * 1024 * 1024;
  const created = await send("", JSON.stringify({ ...report, attachments: [{ ...file, bytes: partSize + 3 }] }));
  const { id, upload_token: token } = await created.json<{ id: string; upload_token: string }>();
  const path = "/" + id + "/files/" + file.name + "?part=";
  const complete = () => send("/" + id + "/complete", undefined, token);
  expect((await send(path + "3", "abc", token, "PUT")).status).toBe(400);
  expect((await send(path + "2", "abc", token, "PUT")).status).toBe(200);
  expect((await complete()).status).toBe(409);
  expect((await send(path + "2", "xyz", token, "PUT")).status).toBe(200);
  expect((await send(path + "1", "0".repeat(partSize), token, "PUT")).status).toBe(200);
  expect((await complete()).status).toBe(200);
  const object = await bindings.REPORTS.get("feedback/" + id + "/" + file.name);
  expect(object?.size).toBe(partSize + 3);
  expect((await object?.text())?.slice(-4)).toBe("0abc");
});

test("a rejected issue can be retried without exposing report contents or duplicating a published issue", async () => {
  const created = await send("", JSON.stringify(report));
  const { id, upload_token: token } = await created.json<{ id: string; upload_token: string }>();
  const configured = { ...bindings, GITHUB_REPO: "example/private", GITHUB_TOKEN: "fixture" };
  const complete = () =>
    feedback(
      new Request("https://baybrowser.in/api/feedback/" + id + "/complete", {
        method: "POST",
        headers: { "X-Bay-Key": "bay-cli-v1", Authorization: "Bearer " + token },
      }),
      configured,
    );
  const post = vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(new Response(null, { status: 429 }))
    .mockResolvedValueOnce(Response.json({ number: 43 }));
  try {
    expect((await complete()).status).toBe(503);
    expect((await complete()).status).toBe(200);
    expect((await complete()).status).toBe(200);
    expect(post).toHaveBeenCalledTimes(2);
    expect(post.mock.calls[1][1]?.body).toBe(JSON.stringify(publicIssue(id, report.kind)));
    expect(await bindings.DB.prepare("SELECT issue_number FROM feedback WHERE id=?").bind(id).first("issue_number")).toBe(43);
  } finally {
    post.mockRestore();
  }
});
