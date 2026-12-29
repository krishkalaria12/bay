# Shared environment for macOS BayEngine incremental builds.
export NN_REPO="${NN_REPO:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)}"
if [[ -z "${CB:-}" ]]; then
  CB=$(python3 "$NN_REPO/scripts/mac_engine.py" --print-root) || return 1
fi
export CB
export DEPOT_TOOLS_UPDATE=0
export CHROMIUM_SRC="${CHROMIUM_SRC:-$CB/chromium_git/chromium/src}"
export NN_SERIES_BASE="${NN_SERIES_BASE:-$CB/series-base}"
export PATH="$CB/depot_tools:$PATH"
export GN_OUT_CONFIGS=Release_GN_arm64
export DEPOT_TOOLS_METRICS=0
