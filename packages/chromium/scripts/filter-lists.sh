#!/usr/bin/env bash
# The filter lists the app bundles: the content blocker's default lists (filter_lists.json, those on by default for
# every language), downloaded into packages/chromium/vendor/filter-lists for scripts/gpui/build-app.sh to copy into
# Resources/FilterLists. A new install blocks with them from its first page, offline too, and updates them from the
# network soon after (NNCoreContentBlocker.mm). A copy younger than FILTER_LISTS_MAX_AGE_DAYS (default 3) is kept;
# a list that can't be downloaded keeps its older copy.
#
#   packages/chromium/scripts/filter-lists.sh [--strict]   --strict: fail unless every default list is there (releases)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
nncore=$(cd "$here/.." && pwd)
dest="$nncore/vendor/filter-lists"
max_age_days=${FILTER_LISTS_MAX_AGE_DAYS:-3}
strict=""
[ "${1:-}" = --strict ] && strict=1
mkdir -p "$dest"

catalogue=$(mktemp)
trap 'rm -f "$catalogue"' EXIT
python3 -I -c '
import json, sys
for l in json.load(open(sys.argv[1]))["lists"]:
    if l.get("defaultOn") and not l.get("lang"):
        print(l["id"] + "\t" + " ".join(l["urls"]))
' "$nncore/macos/filter_lists.json" >"$catalogue"

# Apply the security feeds' runtime checks (bay-lists) to offline first launches too.
usable_list() {
  [ -s "$1" ] && [ "$(head -c 1 "$1")" != "<" ] || return 1
  case "$id" in
    curben-phishing|urlhaus-1)
      python3 -I - "$id" "$1" "$file" <<'PY'
import re, sys
from pathlib import Path

def timestamp(path):
    limit = 64 if sys.argv[1] == "urlhaus-1" else 32
    if not path.is_file() or path.stat().st_size > limit * 1024 * 1024:
        return None
    with path.open("rb") as feed:
        head = feed.read(4096)
        updated = re.search(rb"(?m)^! Updated: (\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z)\r?$", head)
        if not updated or head.lstrip().startswith(b"<"):
            return None
        feed.seek(0)
        if any(line.startswith(b"||") and b"." in line for line in feed):
            return updated[1]

candidate, cached = map(Path, sys.argv[2:])
stamp = timestamp(candidate)
sys.exit(0 if stamp and (candidate == cached or stamp >= (timestamp(cached) or b"")) else 1)
PY
      ;;
  esac
}

missing=0
while IFS=$'\t' read -r id urls; do
  urls=${urls%$'\r'}  # Python on Windows ends its lines with CRLF.
  file="$dest/$id.txt"
  if usable_list "$file" && [ -z "$(find "$file" -mtime +"$max_age_days" 2>/dev/null)" ]; then continue; fi
  got=""
  for url in $urls; do
    if curl -fsSL --retry 2 --max-time 120 -o "$file.part" "$url" && usable_list "$file.part"; then
      mv "$file.part" "$file"
      got=1
      break
    fi
  done
  rm -f "$file.part"
  if [ -z "$got" ]; then
    if usable_list "$file"; then echo "warning: $id didn't download; bundling the copy from $(date -r "$file" +%F)" >&2
    else echo "warning: $id didn't download; the app downloads it at first launch" >&2; missing=$((missing + 1)); fi
  fi
done <"$catalogue"

if [ -n "$strict" ] && [ "$missing" -gt 0 ]; then
  echo "error: $missing default filter lists are missing from $dest" >&2
  exit 1
fi
