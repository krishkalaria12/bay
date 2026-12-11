#!/usr/bin/env bash
# A distribution check's own hidden process; every writable path belongs to its scratch folder.
set -euo pipefail
app="${1:?usage: test-start.sh <Bay.app> <scratch data> <offscreen.dylib>}"
data="${2:?}"
offscreen="${3:?}"
[ -d "$data" ] && [ -f "$offscreen" ] || { echo "missing scratch data or offscreen guard" >&2; exit 1; }
export BAY_BACKGROUND=1 BAY_DATA_DIR="$data" BAY_DEV_RENDER_HIDDEN=1 DYLD_INSERT_LIBRARIES="$offscreen"
export BAY_DEV_CLIPBOARD="$(dirname "$data")/clipboard.log" BAY_DOWNLOADS_DIR="$(dirname "$data")/downloads"
exec "$app/Contents/MacOS/Bay"
