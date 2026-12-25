#!/bin/bash
# Pack the tarball already produced by release.sh. CI can retry this optional step independently.
set -euo pipefail
version=${1:?usage: pack-snap.sh VERSION RELEASE_DIR}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "version must be X.Y.Z" >&2; exit 2; }
output=$(cd "${2:?missing release directory}" && pwd)
repo=$(cd "$(dirname "$0")/../.." && pwd)
packaging="$repo/packaging/linux"
snapcraft=${SNAPCRAFT:-snapcraft}
snap="bay-browser_${version}_amd64.snap"
project=$(mktemp -d)
cleanup() {
  # The hosted runner packs with sudo and leaves root-owned parts.
  if [[ "$snapcraft" == "sudo "* ]]; then sudo rm -rf "$project"; else rm -rf "$project"; fi
}
trap cleanup EXIT
mkdir -p "$project/snap/gui" "$project/snap/local"
sed "s/@VERSION@/$version/g" "$packaging/snap/snapcraft.yaml.in" >"$project/snap/snapcraft.yaml"
install -m 0755 "$packaging/snap/local/bay" "$project/snap/local/bay"
cp "$repo/packaging/macos/Assets.xcassets/AppIcon.appiconset/icon_256x256_1x.png" "$project/snap/gui/bay.png"
cp "$output/bay-$version-linux-x64.tar.xz" "$project/"
# CI packs on Ubuntu 24.04 to match core24. Elsewhere Snapcraft packs in its own container.
# shellcheck disable=SC2086
(cd "$project" && $snapcraft pack ${BAY_SNAPCRAFT_ARGS:-} --output "$snap")
mv "$project/$snap" "$output/$snap"
