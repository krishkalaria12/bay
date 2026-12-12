import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { readQuery } from "./telemetry-env.mjs";

test("D1 reader accepts one bounded SELECT or WITH", () => {
  const db = new DatabaseSync(":memory:");
  assert.equal(db.prepare(readQuery("select 1 AS x;")).get().x, 1);
  assert.equal(db.prepare(readQuery("WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<700) SELECT x FROM c")).all().length, 500);
  for (const invalid of [
    "",
    "pragma table_info(events)",
    "WITH x as (SELECT 1) DELETE FROM events",
    "SELECT 1; DELETE FROM events",
    "SELECT 1) LIMIT 600 --",
    "SELECT 1/*",
    "SELECT load_extension('test')",
    "SELECT 1\0",
  ]) {
    assert.throws(() => readQuery(invalid), /read-only/);
  }
  db.close();
});
