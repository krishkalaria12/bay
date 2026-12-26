#!/usr/bin/env bash
# Checks that a Chromium Framework was built from this checkout's own Chromium code: NNCore's (engine/nncore), the
# filters every engine shares (engine/shared) and the services it calls (engine/chromium). Each apply.py puts its copy
# in the tree and gives a changed file a new mtime. The patches in engine/patches
# are checked separately at build time.
#
#   scripts/lib/engine-fresh.sh <Chromium Framework.framework> <chromium src>
set -euo pipefail

usage="usage: scripts/lib/engine-fresh.sh <Chromium Framework.framework> <chromium src>"
framework_src="${1:?$usage}"
chromium_src="${2:?$usage}"
root="$(cd "$(dirname "$0")/../.." && pwd -P)"
die() { echo "error: $*" >&2; exit 1; }

for layer in shared nncore chromium; do
  CHROMIUM_SRC="$chromium_src" python3 "$root/engine/$layer/apply.py" --check \
    || die "the Chromium tree differs from engine/$layer: run engine/$layer/apply.py and rebuild chrome_framework"
done
# The Windows/Linux GPUI host is copied on every platform. Changes there
# leave chrome_framework up to date, so its binary keeps the old mtime.
newest="$(find "$chromium_src/bay" "$chromium_src/chrome/browser/bay" -type f \
  ! -path "$chromium_src/chrome/browser/bay/gpui/*" \
  ! -path "$chromium_src/bay/core/nn_main_delegate_desktop.cc" \
  ! -path "$chromium_src/bay/core/public/nncore_gpui_host.h" \
  -newer "$framework_src/Versions/Current/Chromium Framework" -print -quit)"
[ -z "$newest" ] || die "$newest is newer than the framework: rebuild chrome_framework"
