"""Resolve new app and Chromium frames using their exact release UUIDs.

Only image UUIDs and offsets leave D1. dSYMs stay in Actions and the engine
comes from the release pinned by prebuilt-engines.tsv, never a running app.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.request

PENDING = """WITH frames AS (
 SELECT upper(f.value->>'$.image_uuid') AS image_uuid, f.value->>'$.offset' AS offset, e.ts
 FROM events e, json_each(coalesce(e.props->>'$.frames',e.props->>'$.samples','[]')) f
 WHERE e.event IN ('$exception','app_freeze') AND e.day>=date('now','-89 days')
 AND e.env='production'
)
SELECT f.image_uuid, f.offset FROM frames f
LEFT JOIN frame_symbols s USING(image_uuid,offset)
WHERE s.symbol IS NULL GROUP BY f.image_uuid,f.offset ORDER BY max(f.ts) DESC LIMIT 500"""
UUID = r"[A-F0-9]{8}(?:-[A-F0-9]{4}){3}-[A-F0-9]{12}"
INDEX = re.compile(rf"dsyms-({UUID})-({UUID})-([0-9a-f]{{40}})")
BASE = 0x100000000


def query(sql, params=()):
    account = os.environ["CLOUDFLARE_ACCOUNT_ID"]
    database = os.environ["TELEMETRY_D1_ID"]
    url = f"https://api.cloudflare.com/client/v4/accounts/{account}/d1/database/{database}/query"
    req = urllib.request.Request(
        url, json.dumps({"sql": sql, "params": params}).encode(),
        headers={"Content-Type": "application/json", "Authorization": "Bearer " + os.environ["TELEMETRY_D1_TOKEN"]},
    )
    with urllib.request.urlopen(req, timeout=60) as response:
        payload = json.load(response)
    if not payload["success"] or not payload["result"][0]["success"]:
        raise RuntimeError("D1 query failed")
    return payload["result"][0]["results"]


def run(*args):
    env = os.environ.copy()
    env.pop("TELEMETRY_D1_TOKEN", None)
    return subprocess.check_output(args, env=env, text=True, timeout=180).strip()


def engine(tree, folder):
    for line in Path("packages/chromium/prebuilt-engines.tsv").read_text().splitlines():
        if line.split()[:1] == [tree]:
            _, tag, expected = line.split()[:3]
            break
    else:
        raise ValueError("No published engine for release")
    file = folder / f"NNCore-{tree[:12]}.tar.xz"
    run("gh", "release", "download", tag, "--pattern", file.name, "--dir", folder)
    digest = hashlib.sha256()
    with file.open("rb") as stream:
        while block := stream.read(1 << 20):
            digest.update(block)
    if digest.hexdigest() != expected:
        raise ValueError("Engine digest differs from the published release")
    run("tar", "-xJf", file, "-C", folder)
    return folder / "Chromium Framework.framework/Versions/Current/Chromium Framework"


def application(run_id, name, folder):
    run("gh", "run", "download", str(run_id), "--name", name, "--dir", folder)
    archive, = folder.glob("Bay-*-dSYMs.zip")
    run("ditto", "-x", "-k", archive, folder)
    return folder / "dSYMs/Bay.app.dSYM/Contents/Resources/DWARF/Bay"


def resolve(binary, image, offsets):
    identity = run("dwarfdump", "--uuid", binary).upper()
    if f"UUID: {image} (ARM64)" not in identity:
        raise ValueError("Refusing to resolve a different image")
    lines = run("atos", "-arch", "arm64", "-o", binary, "-l", hex(BASE),
                *(hex(BASE + offset) for offset in offsets)).splitlines()
    if len(lines) != len(offsets):
        raise ValueError("Unexpected symbol count")
    for offset, text in zip(offsets, lines):
        symbol = text.partition(" (in ")[0].strip()
        if symbol and not symbol.startswith("0x") and "/" not in symbol:
            yield image, offset, symbol[:500]


def published_images():
    repo = os.environ["GITHUB_REPOSITORY"]
    # Only accept names produced by the release workflow on this repository's main branch.
    path = f"repos/{repo}/actions/workflows/release.yml/runs?branch=main&status=success&per_page=100"
    runs = json.loads(run("gh", "api", path))["workflow_runs"]
    trusted = {r["id"] for r in runs if r["head_repository"] and r["head_repository"]["full_name"] == repo}
    for page in range(1, 11):
        items = json.loads(run("gh", "api", f"repos/{repo}/actions/artifacts?per_page=100&page={page}"))["artifacts"]
        for item in items:
            match = INDEX.fullmatch(item["name"])
            if not match or item["expired"]:
                continue
            run_id = item["workflow_run"]["id"]
            if run_id in trusted:
                app, chromium, tree = match.groups()
                yield app, chromium, tree, run_id, item["name"]
        if len(items) < 100:
            break


def main():
    pending = {}
    for row in query(PENDING):
        image, offset = row["image_uuid"], row["offset"]
        if re.fullmatch(UUID, image or "") and isinstance(offset, int) and 0 <= offset < 2**32:
            pending.setdefault(image, []).append(offset)
    if not pending:
        print("No unresolved frames.")
        return
    written = 0
    for app, chromium, tree, run_id, name in published_images():
        for image in (app, chromium):
            offsets = pending.pop(image, None)
            if not offsets:
                continue
            with tempfile.TemporaryDirectory() as tmp:
                folder = Path(tmp)
                binary = application(run_id, name, folder) if image == app else engine(tree, folder)
                rows = list(resolve(binary, image, offsets))
            for start in range(0, len(rows), 30):
                chunk = rows[start:start + 30]
                query("INSERT OR IGNORE INTO frame_symbols VALUES " + ",".join(["(?,?,?)"] * len(chunk)),
                      [v for row in chunk for v in row])
                written += len(chunk)
        if not pending:
            break
    print(f"Resolved {written} frames. {len(pending)} images have no matching artifact.")


if __name__ == "__main__":
    main()
