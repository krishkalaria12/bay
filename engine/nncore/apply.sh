#!/usr/bin/env bash
# Install BayEngine's macOS layer after apply-hooks.sh and the patch series.
# The framework links //bay/core. ChromeMain creates the host delegate and
# the remaining hooks connect Chromium UI, history, extensions and idle work.
# Idempotent. Never touches args.gn; the next autoninja re-runs gn by itself.
#
#   engine/nncore/apply.sh            copy + hook
#   engine/nncore/apply.sh --check    exit 1 if the tree differs from the repo
#
# Build (holding the chromium lock):
#   scripts/agent/locked chromium -- autoninja -C out/Release_GN_arm64 chrome_framework
exec python3 "$(dirname "$0")/apply.py" "$@"
