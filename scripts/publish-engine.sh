#!/usr/bin/env bash
# Publishes this checkout's arm64 engine for CI releases, which can't build Chromium: packs the local Chromium
# Framework as built (unstripped: release.sh strips the app's copy, and this stays the symbols' copy), uploads it to
# the GitHub prerelease engine-<engine tree:12> (never latest, so the feed and the download links never move to it)
# and appends the tree's line to packages/chromium/prebuilt-engines.tsv. Run it after building an engine whose engine/
# changed, then commit and push that line: a release whose engine/ tree has no line fails its build at once.
#
#   scripts/publish-engine.sh [--dry-run] [<Chromium Framework.framework>]
#
# The framework defaults to the standard build, falling back to the optimized build when needed. It must
# be fresh (scripts/lib/engine-fresh.sh) and engine/ committed and pushed. --dry-run packs into dist/engine-<tree:12>
# and prints the gh commands and the table line, publishing nothing.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd -P)"
# Keep the freshness check, build metadata and archive on the same build.
if [ "${BAY_PACK_LOCKED:-}" != 1 ]; then
  BAY_PACK_LOCKED=1 exec "$root/scripts/agent/locked" chromium --wait 500 -- "$root/scripts/publish-engine.sh" "$@"
fi
repo="krishkalaria12/bay"
table="$root/packages/chromium/prebuilt-engines.tsv"
source "$root/engine/patches/build/env.sh"
chromium_src="$CHROMIUM_SRC"
die() { echo "error: $*" >&2; exit 1; }
dry=0 framework=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry=1 ;;
    -*) die "unknown option $1" ;;
    *) framework="$1" ;;
  esac
  shift
done
framework=${framework:-$(python3 "$root/scripts/mac_engine.py" --print-framework "$chromium_src")}
problem() { if [ "$dry" = 1 ]; then echo "warning: $*" >&2; else die "$*"; fi; }
run() {
  printf '+'; printf ' %q' "$@"; echo
  [ "$dry" = 1 ] || "$@"
}

[ -f "$framework/Versions/Current/Chromium Framework" ] || die "no Chromium Framework at $framework"
[[ " $(lipo "$framework/Versions/Current/Chromium Framework" -archs) " == *" arm64 "* ]] || die "$framework has no arm64 slice"
[ "$chromium_src" = "$CB/chromium_git/chromium/src" ] || die "CHROMIUM_SRC and CB disagree"
python3 "$root/scripts/mac_engine.py" --verify || die "wrong BayEngine source or incomplete preparation"
tree="$(git -C "$root" rev-parse HEAD:engine)"
short="${tree:0:12}"
tag="engine-$short"
commit="$(git -C "$root" rev-parse HEAD)"
[ -z "$(git -C "$root" status --porcelain -- engine)" ] || problem "engine/ has uncommitted changes: the engine would be published under a tree it wasn't built from"
"$root/scripts/lib/engine-fresh.sh" "$framework" "$chromium_src" || problem "the framework isn't built from this checkout's engine/ (above)"
git -C "$root" fetch -q origin main || problem "couldn't fetch origin"
git -C "$root" merge-base --is-ancestor "$commit" origin/main || problem "HEAD ($commit) isn't on origin/main: push it first, the tag $tag points at it"
existing="$(awk -v t="$tree" '$1 == t { print $2; exit }' "$table" 2>/dev/null || true)"
[ -z "$existing" ] || problem "prebuilt-engines.tsv already lists this engine tree under $existing"

out="$root/dist/$tag"
mkdir -p "$out"
out="$(mktemp -d "$out/pack.XXXXXX")"
archive="$out/NNCore-$short.tar.xz"
echo "==> Pack"
[ "$(basename "$framework")" = "Chromium Framework.framework" ] || die "unexpected framework name"
chromium="$(git -C "$chromium_src" rev-parse HEAD)"
args="$(shasum -a 256 "$(dirname "$framework")/args.gn" | awk '{print $1}')"
binary="$(shasum -a 256 "$framework/Versions/Current/Chromium Framework" | awk '{print $1}')"
COPYFILE_DISABLE=1 tar --no-mac-metadata -cf - -C "$(dirname "$framework")" "Chromium Framework.framework" | xz -T0 -9 >"$archive"
tar -tJf "$archive" >/dev/null
sha="$(shasum -a 256 "$archive" | awk '{ print $1 }')"
echo "$sha  $(basename "$archive")" >"$archive.sha256"
line="$(printf '%s\t%s\t%s\t%s\t%s\t%s\t%s' "$tree" "$tag" "$sha" "$commit" "$chromium" "$args" "$binary")"

echo "==> Publish"
notes="Bay's engine (BayEngine's Chromium Framework, unstripped) for engine/ tree $tree (commit $commit), for release builds without a Chromium tree (packages/chromium/scripts/fetch-engine.sh). Not an app release."
if [ "$dry" = 1 ] || ! gh release view "$tag" -R "$repo" >/dev/null 2>&1; then
  run gh release create "$tag" -R "$repo" --prerelease --latest=false --target "$commit" --title "Engine $short" --notes "$notes"
fi
run gh release upload "$tag" -R "$repo" --clobber "$archive" "$archive.sha256"
if [ "$dry" = 1 ]; then
  echo "dry run: nothing published. The table line would be:"
  echo "$line"
else
  [ "$(gh release view "$tag" -R "$repo" --json isPrerelease -q .isPrerelease)" = true ] || die "$tag isn't a prerelease"
  printf '%s\n' "$line" >>"$table"
  echo "Published $tag. Commit and push packages/chromium/prebuilt-engines.tsv (appended: $line)."
fi
du -sh "$archive"
