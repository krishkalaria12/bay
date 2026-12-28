#!/usr/bin/env bash
# Puts Bay's own Chromium code into the tree: engine/chromium/src mirrors paths under
# chromium/src, and the directories apply.py owns there are ours alone.
# The hooks that make Chromium build it are patches in engine/patches (`series`:
# cef-bay-layer.patch links it into CEF's libcef_static, chromium-bay-layer.patch into
# Chrome's framework for NNCore). Idempotent; never touches args.gn.
#
# The convention, shared with engine/nncore: engine/<layer>/src mirrors the tree, engine/<layer>/apply.sh
# copies it in (`--check` exits 1 when the tree differs), and the repo copy is the only one to edit.
#
#   engine/chromium/apply.sh            copy
#   engine/chromium/apply.sh --check    exit 1 if the tree differs from the repo
exec python3 "$(dirname "$0")/apply.py" "$@"
