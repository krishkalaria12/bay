#!/bin/bash
# Fetches the prebuilt engine for this checkout's engine/ tree (scripts/publish-engine.sh published it, and
# prebuilt-engines.tsv names its release and SHA-256) into target/nncore/prebuilt/<tree:12>, and prints the
# framework's path, for NNCORE_FRAMEWORK. CI's release build uses it; it fails when engine/ has no published engine.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
repo=krishkalaria12/bay
table="$here/../prebuilt-engines.tsv"
store="$root/target/nncore/prebuilt"
# Cargo's cache can restore or prune target/ independently of the engine.
if [[ "${GITHUB_ACTIONS:-}" = true ]]; then
  store="${RUNNER_TEMP:?}/bay-engine-cache"
fi
name="Chromium Framework"
die() { echo "error: $*" >&2; exit 1; }

[ -z "$(git -C "$root" status --porcelain -- engine)" ] \
  || die "engine/ has uncommitted changes, and no prebuilt has them: build the engine (BUILDING.md)"
tree=$(git -C "$root" rev-parse HEAD:engine)
entry=$(awk -v t="$tree" '$1 == t { print; exit }' "$table" 2>/dev/null || true)
[ -n "$entry" ] || die "no prebuilt engine for engine/ tree ${tree:0:12}: build it, run scripts/publish-engine.sh, and commit prebuilt-engines.tsv"
read -r tree tag sha commit chromium args binary extra <<<"$entry"
short=${tree:0:12}
[[ "$tag" = "engine-$short" && "$sha" =~ ^[a-f0-9]{64}$ ]] || die "invalid engine pin"
if [ -n "$commit" ]; then
  [[ "$commit" =~ ^[a-f0-9]{40}$ && "$chromium" =~ ^[a-f0-9]{40}$ &&
     "$args" =~ ^[a-f0-9]{64}$ && "$binary" =~ ^[a-f0-9]{64}$ && -z "$extra" ]] || die "invalid engine metadata"
  [ "$(git -C "$root" rev-parse "$commit:engine")" = "$tree" ] || die "publisher commit doesn't match engine tree (fetch full history)"
else
  echo "warning: legacy engine pin, archive digest only" >&2
fi

dest="$store/$short"
file="NNCore-$short.tar.xz"
url="https://github.com/$repo/releases/download/$tag/$file"
mkdir -p "$store"
tmp="$(mktemp -d "$store/.tmp.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
digest() { shasum -a 256 "$1" | awk '{ print $1 }'; }
# Only cache the compressed input. Never reuse mutable extracted code.
archive="$store/$sha.tar.xz"
if [ ! -f "$archive" ] || [ "$(digest "$archive")" != "$sha" ]; then
  echo "downloading the engine ($url)" >&2
  curl -fL --retry 3 --progress-bar -o "$tmp/$file" "$url" || die "couldn't download $url"
  [ "$(digest "$tmp/$file")" = "$sha" ] || die "$file doesn't match its SHA-256 in prebuilt-engines.tsv"
  mv -f "$tmp/$file" "$archive"
fi
tar -xJf "$archive" -C "$tmp" || die "couldn't unpack $file"
exe="$tmp/$name.framework/Versions/Current/$name"
[ -f "$exe" ] && lipo "$exe" -verify_arch arm64 || die "$file holds no arm64 $name.framework"
[ -z "$binary" ] || [ "$(digest "$exe")" = "$binary" ] || die "framework binary digest mismatch"
rm -rf "$dest"
mv "$tmp" "$dest"
trap - EXIT
for old in "$store"/*/ "$store"/*.tar.xz; do
  [ "${old%/}" = "$dest" ] || [ "$old" = "$archive" ] || rm -rf "${old%/}"
done
echo "$dest/$name.framework"
