#!/usr/bin/env bash
# Builds the GPUI app (build-app.sh) and runs it from the bundle, in the foreground, its log in the terminal. Arguments go
# to the app (Chromium switches included). It uses its own scratch data folder unless BAY_DATA_DIR names one.
#
#   pnpm gpui                      # build and run
#   BAY_SPIKE_ENGINE_CHECK=1 pnpm gpui   # build, check the engine interface, quit
set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
out="$repo/target/gpui"
# A fresh ad hoc signature can trigger another macOS folder prompt. Keep
# both the running bundle and its working directory outside Desktop.
if [[ "$repo" == "$HOME/Desktop/"* ]]; then
  checkout=$(printf '%s' "$repo" | shasum -a 256 | cut -c1-16)
  out="$HOME/Library/Caches/in.krishkalaria.bay.gpui/$checkout"
fi
"$repo/scripts/gpui/build-app.sh" --out "$out"
if [[ "$out" != "$repo/target/gpui" ]]; then
  # Keep relative profile and download overrides relative to the caller.
  if [[ -n "${BAY_DATA_DIR:-}" && "$BAY_DATA_DIR" != /* ]]; then export BAY_DATA_DIR="$PWD/$BAY_DATA_DIR"; fi
  if [[ -n "${BAY_DOWNLOADS_DIR:-}" && "$BAY_DOWNLOADS_DIR" != /* ]]; then export BAY_DOWNLOADS_DIR="$PWD/$BAY_DOWNLOADS_DIR"; fi
  cd "$out"
fi
exec "$out/Bay GPUI.app/Contents/MacOS/bay" "$@"
