#!/usr/bin/env bash
# Fetches and verifies the pinned Sparkle 2.9.6 release archive (Sparkle.framework + bin/)
# into packages/rust/target/sparkle (or $SPARKLE_DIR) and prints the unpacked directory path.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
repo="$(cd "$here/../.." && pwd -P)"
dest="${SPARKLE_DIR:-$repo/packages/rust/target/sparkle}"
version="2.9.6"
sha256="52bf9e88cdd972fc0c81501377a880e90d47031bd8ca5462488f843e2609e192"
url="https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz"

if [[ -f "$dest/Sparkle.framework/Sparkle" && -x "$dest/bin/generate_keys" && -f "$dest/.version" ]] \
  && [[ "$(cat "$dest/.version")" == "$version" ]]; then
  echo "$dest"
  exit 0
fi

tmp="$(mktemp -d "${TMPDIR:-/tmp}/bay-sparkle.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
tarball="$tmp/Sparkle-$version.tar.xz"
curl -fsSL --retry 3 -o "$tarball" "$url"
actual="$(shasum -a 256 "$tarball" | awk '{ print $1 }')"
if [[ "$actual" != "$sha256" ]]; then
  echo "fetch-sparkle: Sparkle-$version.tar.xz SHA-256 mismatch (got $actual)" >&2
  exit 1
fi
mkdir -p "$tmp/unpack"
tar -xJf "$tarball" -C "$tmp/unpack" Sparkle.framework bin
printf '%s\n' "$version" >"$tmp/unpack/.version"
mkdir -p "$(dirname "$dest")"
rm -rf "$dest"
mv "$tmp/unpack" "$dest"
echo "$dest"
