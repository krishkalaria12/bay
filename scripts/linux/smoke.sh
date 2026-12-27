#!/bin/bash
# Starts Bay on an isolated X display and checks startup, native clicks, tab closing, and that closing the last window
# or crashing leaves a Bay that opens its window again.
# CI runs it under xvfb-run with Node, xdotool, xclip, curl and jq.
#
#   scripts/linux/smoke.sh PATH [STARTUP_SECONDS]
#
# The sandbox's AppArmor setup, GPU and video decoding still need a real desktop.
set -uo pipefail

app=$(readlink -f "$1")
startup=${2:-30}
here=$(dirname "$(readlink -f "$0")")
data=$(mktemp -d -t bay-smoke-XXXXXX)
log="$data/chrome_debug.log"
[[ -x "$app" ]] || { echo "not executable: $app" >&2; exit 2; }
[[ -n "${DISPLAY:-}" ]] || { echo "no X display; run under xvfb-run" >&2; exit 2; }

failure=""
# Skip the onboarding overlay. Launch without a URL, like opening the AppImage from the desktop.
mkdir -p "$data/BayDocuments"
echo '{"version":1,"completedAt":1}' > "$data/BayDocuments/onboarding.json"

# Starts Bay on the smoke profile and waits for a visible window: sets pid and window, or failure.
launch() {
  BAY_DATA_DIR="$data" BAY_BACKGROUND=1 "$app" --user-data-dir="$data" --enable-logging --log-file="$log" --no-first-run \
    --remote-debugging-port=0 &
  pid=$!
  window=""
  for ((i = 0; i < startup * 4; i++)); do
    sleep 0.25
    if ! kill -0 "$pid" 2>/dev/null; then
      wait "$pid"
      failure="Bay exited during $1 with code $?"
      return
    fi
    window=$(xdotool search --onlyvisible --class '^Bay$' 2>/dev/null || true)
    [[ -n "$window" ]] && return
  done
  failure="Bay did not show a window in $startup seconds during $1"
}

# Waits for Bay to exit by itself.
exited() {
  for ((i = 0; i < 80; i++)); do
    kill -0 "$pid" 2>/dev/null || return 0
    sleep 0.25
  done
  return 1
}

# AppImages deliberately exclude the development harness. Test the CLI from this exact image,
# with control enabled only in the disposable profile. Local harness builds keep their accessibility checks.
unset BAY_SMOKE_CLI
if [[ "$app" == *.AppImage ]]; then
  (cd "$data" && env -u APPIMAGE_EXTRACT_AND_RUN "$app" --appimage-extract opt/bay/bay-cli/bay) || exit 1
  export BAY_SMOKE_CLI="$data/squashfs-root/opt/bay/bay-cli/bay"
  [[ -x "$BAY_SMOKE_CLI" ]] || { echo "::error::AppImage has no executable bay CLI"; exit 1; }
  echo '{"version":2,"settings":{"cliControl":true,"showControlPill":false,"searchSuggestions":false,"warnBeforeClosingWindow":false}}' > "$data/BayDocuments/session.json"
fi

exercise() {
  if [[ -n "${BAY_SMOKE_CLI:-}" ]]; then
    node "$here/smoke-package.mjs" "$data" "$@"
  else
    node "$here/smoke-$1.mjs" "$data" "${@:2}"
  fi
}

# The first window's id, from the running Bay.
first_window() {
  if [[ -n "${BAY_SMOKE_CLI:-}" ]]; then
    exercise first
    return
  fi
  node --input-type=module -e '
    const { gpuiRequest } = await import(process.argv[1]);
    console.log((await gpuiRequest(process.argv[2], { get: "windows" }))[0]?.id ?? "");
  ' "$here/../gpui/desktop-platform.mjs" "$data"
}

launch startup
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
    elif ! exercise input "${windows[0]}"; then
      failure="Bay failed the startup and click checks"
    fi
  fi
fi

# The ad blocker writes its compiled rules once it has started.
if [[ -z "$failure" ]]; then
  for ((i = 0; i < 120; i++)); do [[ -s "$data/Content Blocker/engine.dat" ]] && break; sleep 0.25; done
  [[ -s "$data/Content Blocker/engine.dat" ]] || failure="Bay's ad blocker didn't start"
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

# Bay has no icon left to reopen it from once its last window closes, so it must quit, and the next launch must bring
# the same window back. The same goes for a launch after a crash.
if [[ -z "$failure" ]]; then
  if ! before=$(exercise windows); then
    failure="Bay failed the window checks"
  elif ! exited; then
    failure="Bay kept running with no window after its last window closed"
  else
    wait "$pid"
    code=$?
    (( code == 0 )) || failure="Bay exited with code $code when its last window closed"
  fi
fi
if [[ -z "$failure" ]]; then
  launch "a relaunch after closing the last window"
fi
if [[ -z "$failure" ]]; then
  sleep 5
  after=$(first_window)
  [[ -n "$before" && "$after" == "$before" ]] || failure="Bay didn't restore the window it closed with"
fi
if [[ -z "$failure" ]]; then
  # The lock names the browser process, which may be a child of the AppImage's runtime.
  lock=$(readlink "$data/SingletonLock")
  kill -ABRT "${lock##*-}"
  if exited; then
    wait "$pid" 2>/dev/null
    launch "a relaunch after a crash"
    if [[ -z "$failure" && -n "${BAY_SMOKE_CLI:-}" ]]; then
      # Wait for a live app, not just the native window created before session hydration.
      recovered=""
      for ((i = 0; i < 40; i++)); do
        if recovered=$(first_window 2>/dev/null) && [[ -n "$recovered" ]]; then break; fi
        sleep 0.25
      done
      [[ "$recovered" == "$before" ]] || failure="Bay didn't recover its window after crashing"
    fi
  else
    failure="Bay survived an abort"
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
echo "Bay opened one window, handled native clicks, closed a tab, and came back after closing and crashing"
