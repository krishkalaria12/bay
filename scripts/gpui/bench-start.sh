#!/bin/bash
# Run a scratch benchmark instance with the caller's explicit foreground/background mode.
set -euo pipefail
[[ "${BAY_BENCH:-}" == 1 && -n "${BAY_DATA_DIR:-}" && -n "${BAY_BENCH_LIBRARIES:-}" ]] || exit 78
case "${BAY_BENCH_MODE:-}" in
  foreground) unset BAY_BACKGROUND BAY_DEV_RENDER_HIDDEN BAY_CHROMIUM_SWITCHES ;;
  background) [[ "${BAY_BACKGROUND:-}" == 1 ]] || exit 78 ;;
  *) exit 78 ;;
esac
export DYLD_INSERT_LIBRARIES="$BAY_BENCH_LIBRARIES"
unset BAY_BENCH_LIBRARIES
if [[ "$BAY_BENCH_MODE" == background ]]; then
  exec "$1" --disable-features=MacWebContentsOcclusion
fi
exec "$1"
