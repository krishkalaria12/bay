import assert from "node:assert/strict";
import test from "node:test";
import { downloadPlatform, pageCategory, siteRequest } from "./telemetry.ts";

test("website routes and downloads reduce to fixed categories", () => {
  assert.equal(pageCategory("/mac/release-notes/2.7/"), "release_notes");
  assert.equal(pageCategory("/share/"), "share");
  assert.equal(pageCategory("/user@example.org"), "other");
  assert.equal(downloadPlatform("/downloads/"), undefined);
  assert.equal(downloadPlatform("/nightly"), "macos");
  assert.equal(downloadPlatform("/krishkalaria12/bay/releases/download/linux-v1.0/Bay.AppImage"), "linux");
});

test("site requests have no cookie, referrer or stable identity", () => {
  const request = () => siteRequest({ event: "site_page_view", page: pageCategory("/a@example.org") });
  const first = request();
  assert.equal(first.credentials, "omit");
  assert.equal(first.referrerPolicy, "no-referrer");
  assert.equal(first.redirect, "error");
  assert.equal(new Headers(first.headers).get("X-Bay-Key"), "bay-site-v1");
  const body = String(first.body);
  assert.doesNotMatch(body, /example|distinct_id|session|referrer/i);
  const record = (text: string) => JSON.parse(text).resourceLogs[0].scopeLogs[0].logRecords[0].attributes;
  const uuid = (text: string) => record(text).find((entry: { key: string }) => entry.key === "uuid").value.stringValue;
  assert.deepEqual(
    record(body).map((entry: { key: string }) => entry.key),
    ["event", "page", "uuid"],
  );
  assert.notEqual(uuid(body), uuid(String(request().body)));
});
