#!/usr/bin/env bash
# Install BayEngine's macOS integration before the Chromium patch series.
set -euo pipefail
exec python3 "$(dirname "$0")/hooks.py" "$@"
