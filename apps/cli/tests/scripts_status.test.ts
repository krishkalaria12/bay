import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Store } from "../src/scriptsStore.ts";
import { profileLines } from "../src/scriptsCli.ts";

test("script status keeps removal, disabled and error results across disk parsing", () => {
  const root = mkdtempSync(join(tmpdir(), "bay-script-status-"));

  try {
    const expected = { generation: 7, profiles: { removed: { removed: true }, disabled: { disabled: true }, failed: { error: "fixture failure" } } };
    mkdirSync(join(root, "Scripts"));
    writeFileSync(join(root, "Scripts", "status.json"), JSON.stringify(expected));
    const status = new Store(root).status();
    expect(status).toEqual(expected);
    expect(profileLines(status ?? {})).toEqual([
      ["removed: removed", "disabled: turned off in Extensions, so the scripts don't run there", "failed: error fixture failure"],
      true,
    ]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
