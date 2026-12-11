#!/bin/bash
# Builds the bay CLI: a standalone compiled executable from packages/rust/bay-cli.
#
#   apps/cli/scripts/build.sh [version] [out dir]
#
set -euo pipefail

cli_dir=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$cli_dir/../.." && pwd)
workspace="$repo/packages/rust"

version="${1:-0.1.0}"
out_dir="${2:-$cli_dir/dist}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$ ]] || { echo "invalid CLI version: $version" >&2; exit 1; }

mkdir -p "$out_dir"
out_dir=$(cd "$out_dir" && pwd)
stage=$(mktemp -d "${TMPDIR:-/tmp}/bay-cli-build.XXXXXX")
trap 'rm -rf "$stage"' EXIT

# rustup's toolchain (packages/rust/rust-toolchain.toml) ahead of any system Rust on PATH.
export PATH="$HOME/.cargo/bin:$PATH"
export BAY_CLI_VERSION="$version"
cd "$workspace"
cargo build --locked --profile release -p bay-cli --target aarch64-apple-darwin --manifest-path "$workspace/Cargo.toml"

install -m 0755 "$workspace/target/aarch64-apple-darwin/release/bay" "$out_dir/bay"

package="bay-cli-$version"
mkdir -p "$stage/$package/bin"
install -m 0755 "$out_dir/bay" "$stage/$package/bin/bay"
archive="$package-macos-arm64.tar.gz"
COPYFILE_DISABLE=1 tar -czf "$out_dir/$archive" -C "$stage" "$package"
(cd "$out_dir" && shasum -a 256 "$archive" >"$archive.sha256")

echo "Built $out_dir/bay and $out_dir/$archive (version $version)"
