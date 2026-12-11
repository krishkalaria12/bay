#!/usr/bin/env bash
# Make the GPUI archive consumed by release.sh's existing export/sign/notarize steps.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd -P)"
archive="${1:?usage: gpui-archive.sh <Bay.xcarchive> <version> <build> <channel> <CLI checksum>}"
version="${2:?}"
build="${3:?}"
channel="${4:?}"
checksum="${5:?}"
case "$channel" in stable | nightly) ;; *) echo "channel must be stable or nightly, got '$channel'" >&2; exit 1 ;; esac
[ ! -e "$archive" ] || { echo "archive already exists: $archive" >&2; exit 1; }
mkdir -p "$archive/Products/Applications"
BAY_VERSION="$version" BAY_BUILD="$build" BAY_UPDATE_CHANNEL="$channel" BAY_CLI_SHA256_FILE="$checksum" \
  "$root/scripts/gpui/build-app.sh" --distribution --out "$archive/Products/Applications"
mv "$archive/Products/Applications/dSYMs" "$archive/dSYMs"
python3 - "$archive" "$version" "$build" <<'PY'
import datetime
import plistlib
import sys
from pathlib import Path
archive, version, build = sys.argv[1:]
info = {
    "ArchiveVersion": 2,
    "CreationDate": datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None),
    "Name": "Bay",
    "SchemeName": "Bay GPUI",
    "ApplicationProperties": {
        "ApplicationPath": "Applications/Bay.app",
        "CFBundleIdentifier": "in.krishkalaria.bay",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": build,
    },
}
with (Path(archive) / "Info.plist").open("wb") as file:
    plistlib.dump(info, file)
PY
