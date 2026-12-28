#!/usr/bin/env bash
# Puts the code every Bay engine shares into the tree: engine/shared/src mirrors paths under chromium/src, and the
# directories apply.py owns there are ours alone. Today that is //bay/filter, the content blocker's request and
# cookie filters, which desktop's //bay/core and Android's //bay/mobile both build on (scripts/android/engine.py
# copies the same directory into Android's tree). Idempotent; never touches args.gn.
#
# The convention, shared with engine/chromium and engine/nncore: engine/<layer>/src mirrors the tree,
# engine/<layer>/apply.sh copies it in (`--check` exits 1 when the tree differs), and the repo copy is the only one
# to edit.
#
#   engine/shared/apply.sh            copy
#   engine/shared/apply.sh --check    exit 1 if the tree differs from the repo
exec python3 "$(dirname "$0")/apply.py" "$@"
