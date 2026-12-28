#!/usr/bin/env bash
# Moves `bay computer` to another release of its desktop driver, or checks the one it has: downloads both archives,
# verifies who built them, and writes version, sizes and hashes into the pin. Needs gh and cosign.
#
#   scripts/update-computer-driver.sh [version]
set -euo pipefail

cd "$(dirname "$0")/.."
pin=crates/tools/bay-cli/src/computer/driver.rs
old="$(sed -n 's/^pub const VERSION: &str = "\(.*\)";$/\1/p' "$pin")"
new="${1:-$old}"
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "error: not a version: $new" >&2; exit 64; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
gh release download "cua-driver-rs-v$new" -R trycua/cua -D "$work" \
  -p '*-linux-x86_64-cli.tar.gz*' -p '*-windows-x86_64-cli.zip*'
for archive in "cua-driver-rs-$new-linux-x86_64-cli.tar.gz" "cua-driver-rs-$new-windows-x86_64-cli.zip"; do
  cosign verify-blob --bundle "$work/$archive.sigstore.json" \
    --certificate-identity "https://github.com/trycua/cua/.github/workflows/cd-rust-cua-driver.yml@refs/tags/cua-driver-rs-v$new" \
    --certificate-oidc-issuer https://token.actions.githubusercontent.com "$work/$archive"
done
python3 -I - "$pin" "$work" "$old" "$new" <<'PY'
import hashlib, pathlib, re, sys

pin, work, old, new = sys.argv[1:]
source = pathlib.Path(pin).read_text().replace(old, new)
for archive in ("linux-x86_64-cli.tar.gz", "windows-x86_64-cli.zip"):
    name = f"cua-driver-rs-{new}-{archive}"
    data = (pathlib.Path(work) / name).read_bytes()
    fields = f'archive: "{name}",\n        bytes: {len(data):_},\n        sha256: "{hashlib.sha256(data).hexdigest()}"'
    source, count = re.subn(rf'archive: "{re.escape(name)}",\s*bytes: [\d_]+,\s*sha256: "[0-9a-f]+"', fields, source)
    if count != 1:
        sys.exit(f"error: no pin for {archive} in {pin}")
pathlib.Path(pin).write_text(source)
PY
git diff --stat -- "$pin"
