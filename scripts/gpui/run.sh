#!/usr/bin/env bash
# Builds the GPUI app (build-app.sh) and runs it from the bundle, in the foreground, its log in the terminal. Arguments go
# to the app (Chromium switches included). It uses its own scratch data folder unless BAY_DATA_DIR names one.
#
#   pnpm gpui                      # build and run
#   BAY_SPIKE_ENGINE_CHECK=1 pnpm gpui   # build, check the engine interface, quit
set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
"$repo/scripts/gpui/build-app.sh"
exec "$repo/packages/rust/target/gpui/Bay GPUI.app/Contents/MacOS/bay" "$@"
