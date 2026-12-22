#!/bin/bash
# Starts Bay on an isolated X display and checks startup, native clicks and tab closing.
# CI runs it under xvfb-run with Node, xdotool, curl and jq.
#
#   scripts/linux/smoke.sh PATH [STARTUP_SECONDS]
#
# The sandbox's AppArmor setup, GPU and video decoding still need a real desktop.
set -uo pipefail

app=$(readlink -f "$1")
startup=${2:-30}
data=$(mktemp -d -t bay-smoke-XXXXXX)
log="$data/chrome_debug.log"
[[ -x "$app" ]] || { echo "not executable: $app" >&2; exit 2; }
[[ -n "${DISPLAY:-}" ]] || { echo "no X display; run under xvfb-run" >&2; exit 2; }

failure=""
# Skip the onboarding overlay. Launch without a URL, like opening the AppImage from the desktop.
mkdir -p "$data/BayDocuments"
echo '{"version":1,"completedAt":1}' > "$data/BayDocuments/onboarding.json"
BAY_DATA_DIR="$data" BAY_BACKGROUND=1 "$app" --user-data-dir="$data" --enable-logging --log-file="$log" --no-first-run \
  --remote-debugging-port=0 &
pid=$!

window=""
for ((i = 0; i < startup * 4; i++)); do
  sleep 0.25
  if ! kill -0 "$pid" 2>/dev/null; then
    wait "$pid"
    failure="Bay exited during startup with code $?"
    break
  fi
  window=$(xdotool search --onlyvisible --class '^Bay$' 2>/dev/null || true)
  [[ -n "$window" ]] && break
done
if [[ -z "$failure" && -z "$window" ]]; then
  failure="Bay did not create a window in $startup seconds"
fi
if [[ -z "$failure" ]]; then
  # Time for the UI and its coordinator to start, publish and fail if they will.
  sleep 10
  ui_errors=$(grep -c ':ERROR:CONSOLE.*source: chrome://bay' "$log" 2>/dev/null) || true
  if ! kill -0 "$pid" 2>/dev/null; then
    wait "$pid"
    failure="Bay exited after creating its window: $?"
  elif (( ${ui_errors:-0} > 0 )); then
    failure="Bay's UI logged $ui_errors errors; they are listed below"
  else
    # The unwanted Chromium startup window can stay unmapped under Xvfb.
    mapfile -t windows < <(xdotool search --class '^Bay$')
    if (( ${#windows[@]} != 1 )); then
      failure="Expected one native Bay window after startup, found ${#windows[@]}"
    elif [[ $(xdotool search --onlyvisible --class '^Bay$') != "${windows[0]}" ]]; then
      failure="The Bay window is no longer visible"
    elif ! node "$(dirname "$0")/smoke-input.mjs" "$data" "${windows[0]}"; then
      failure="Bay failed the startup and click checks"
    fi
  fi
fi

# A tab's observers outliving what they observe crash the browser when the tab closes (Chromium 158's popup blocker).
if [[ -z "$failure" ]]; then
  devtools="http://127.0.0.1:$(head -1 "$data/DevToolsActivePort" 2>/dev/null)/json"
  tab=$(curl -fsS -m 10 -X PUT "$devtools/new?about:blank" | jq -r .id)
  if [[ -z "$tab" || "$tab" == null ]]; then
    failure="Bay didn't open a tab over DevTools"
  else
    sleep 3
    curl -fsS -m 10 "$devtools/close/$tab" >/dev/null || true
    sleep 3
    if ! kill -0 "$pid" 2>/dev/null; then
      wait "$pid"
      failure="Bay exited when a tab closed: $?"
    elif ! tabs=$(curl -fsS -m 10 "$devtools/list"); then
      failure="Bay stopped answering when a tab closed"
    elif jq -e --arg id "$tab" 'any(.[]; .id == $id)' <<<"$tabs" >/dev/null; then
      failure="Bay didn't close a tab"
    fi
  fi
fi

if kill -0 "$pid" 2>/dev/null; then
  kill -TERM "$pid" 2>/dev/null
  for ((i = 0; i < 20; i++)); do kill -0 "$pid" 2>/dev/null || break; sleep 0.25; done
  kill -KILL "$pid" 2>/dev/null || true
fi
wait "$pid" 2>/dev/null || true
# An AppImage's runtime starts Bay as a child; stop whatever still uses this profile.
pkill -KILL -f -- "--user-data-dir=$data" 2>/dev/null || true

if [[ -f "$log" ]]; then
  echo "Bay's logged errors and console messages (first 200):"
  grep -E 'CONSOLE|:ERROR:|:FATAL:' "$log" | head -200
fi
echo "Smoke profile: $data"
if [[ -n "$failure" ]]; then
  echo "::error::$failure"
  exit 1
fi
echo "Bay opened one window, handled native clicks and closed a tab"
