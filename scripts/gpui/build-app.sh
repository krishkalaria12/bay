#!/bin/bash
# Builds the GPUI app (crates/ui/bay-app) into a macOS app bundle:
#
#   <out>/Bay GPUI.app/Contents/{MacOS/bay, Frameworks/Chromium Framework.framework, Resources/…, Info.plist}
#
# The framework is the staged NNCore one (packages/chromium/scripts/stage-framework.sh; NNCORE_FRAMEWORK names
# another), cloned into the bundle (APFS clone, no new disk). The bundle is signed ad hoc, so it runs only with a
# scratch data folder: BAY_DATA_DIR=<folder> "<out>/Bay GPUI.app/Contents/MacOS/bay". A spike build: its own bundle
# id (in.krishkalaria.bay.gpui), never the installed Bay's data.
#
#   scripts/gpui/build-app.sh [--release|--distribution] [--out <dir>]     (default out: target/gpui)
# Development and --release bundles have the dev harness (bay-app's `harness` feature), which tests, films and
# benchmarks drive the app with.
# --distribution builds Bay.app with the shipping identity and without the harness; requires BAY_VERSION, BAY_BUILD and
# BAY_UPDATE_CHANNEL. It stays ad-hoc signed until release.sh signs the private archive.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
workspace="$repo"
profile=dev
distribution=0
out="$workspace/target/gpui"
while (($#)); do
  case "$1" in
    --release) profile=app ;;
    --distribution) profile=app; distribution=1 ;;
    --out) out=$2; shift ;;
    *) echo "build-app: unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done

# rustup's toolchain (rust-toolchain.toml) ahead of any system Rust on PATH.
export PATH="$HOME/.cargo/bin:$PATH"

default_framework="$repo/target/nncore/NNCoreFramework/Chromium Framework.framework"
framework=${NNCORE_FRAMEWORK:-$default_framework}
if [[ -z "${NNCORE_FRAMEWORK:-}" ]]; then
  NNCORE_STAGE_DIR="$repo/target/nncore/NNCoreFramework" "$repo/packages/chromium/scripts/stage-framework.sh"
fi
[[ -x "$framework/Chromium Framework" ]] || { echo "build-app: no NNCore framework at $framework" >&2; exit 1; }
# Keep NNCORE_FRAMEWORK unset when using the default staged path so bay-engine/build.rs keeps the same
# `rerun-if-env-changed=NNCORE_FRAMEWORK` fingerprint across `pnpm start`, `cargo test`, `clippy`, and `pre-push`.
if [[ "$framework" == "$default_framework" ]]; then
  unset NNCORE_FRAMEWORK
else
  export NNCORE_FRAMEWORK="$framework"
fi

if [ "$distribution" = 1 ]; then
  : "${BAY_VERSION:?distribution builds require BAY_VERSION}"
  : "${BAY_BUILD:?distribution builds require BAY_BUILD}"
  : "${BAY_UPDATE_CHANNEL:?distribution builds require BAY_UPDATE_CHANNEL}"
  export BAY_DISTRIBUTION=1
  if [[ -z "${SPARKLE_FRAMEWORK:-}" ]]; then
    sparkle_dir=$("$here/fetch-sparkle.sh")
    sparkle="$sparkle_dir/Sparkle.framework"
  else
    sparkle="$SPARKLE_FRAMEWORK"
  fi
  [[ -f "$sparkle/Sparkle" ]] || { echo "build-app: distribution requires Sparkle.framework" >&2; exit 1; }
  export SPARKLE_FRAMEWORK="$sparkle"
else
  unset BAY_DISTRIBUTION
fi
# The trusted plugin broker goes in the bundle. Never look for a command on PATH.
if [ "$distribution" = 0 ]; then
  (cd "$workspace" && cargo build -p bay-plugin-network --bin bay-plugin-network -p bay-app --bin bay-gpui \
    --features bay-app/harness --profile "$profile" --locked)
else
  (cd "$workspace" && cargo build -p bay-plugin-network --bin bay-plugin-network --profile "$profile" --locked)
  # Rust runs dsymutil before its temporary native archive paths disappear.
  (cd "$workspace" && cargo rustc -p bay-app --bin bay-gpui --profile "$profile" --locked \
    --config 'profile.app.strip="none"' --config 'profile.app.debug=1' -- -C split-debuginfo=packed)
fi
cargo_target=$(cd "$workspace" && cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
target_dir=$([[ $profile == dev ]] && echo debug || echo "$profile")
binary="$cargo_target/$target_dir/bay-gpui"

app_name="Bay GPUI"
executable=bay
bundle_id=in.krishkalaria.bay.gpui
if [ "$distribution" = 1 ]; then
  app_name=Bay
  executable=Bay
  bundle_id=in.krishkalaria.bay
fi
app="$out/$app_name.app"
contents="$app/Contents"
rm -rf "$app"
mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Resources"
cp "$binary" "$contents/MacOS/$executable"
# A concurrent workspace test can replace the dev binary with the engine stub.
otool -L "$contents/MacOS/$executable" | grep -F 'Chromium Framework.framework/' >/dev/null || {
  echo "build-app: the copied executable does not link NNCore" >&2
  exit 1
}
# The harness is named by its request file. grep reads the file itself: a pipe into grep -q fails under pipefail.
if LC_ALL=C grep -aq 'dev-eval\.js' "$contents/MacOS/$executable"; then harness=1; else harness=0; fi
if [ "$distribution" = 1 ] && [ "$harness" = 1 ]; then
  echo "build-app: the distribution executable contains the dev harness (dev-eval.js)" >&2
  exit 1
elif [ "$distribution" = 0 ] && [ "$harness" = 0 ]; then
  echo "build-app: the copied executable has no dev harness (dev-eval.js); another cargo build may have replaced it, run this again" >&2
  exit 1
fi
cp "$cargo_target/$target_dir/bay-plugin-network" "$contents/MacOS/"
if [[ "$distribution" = 0 && "$framework" != "$default_framework" ]]; then
  # A raw GN output lacks the sealed resources macOS expects. Sign a private
  # copy just as we do for the default build, leaving the original untouched.
  NNCORE_STAGE_DIR="$contents/Frameworks" "$repo/packages/chromium/scripts/stage-framework.sh"
  rm -f "$contents/Frameworks/.stamp"
else
  cp -cR "$framework" "$contents/Frameworks/" 2>/dev/null || cp -R "$framework" "$contents/Frameworks/"
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$workspace/crates/ui/bay-app/Cargo.toml" | head -1)
build=$(git -C "$repo" rev-list --count HEAD 2>/dev/null || echo 1)
if [ "$distribution" = 1 ]; then
  version=$BAY_VERSION
  build=$BAY_BUILD
  python3 "$here/bundle-info.py" "$contents/Info.plist" --version "$version" --build "$build" --channel "$BAY_UPDATE_CHANNEL"
  cp -cR "$sparkle" "$contents/Frameworks/" 2>/dev/null || cp -R "$sparkle" "$contents/Frameworks/"
  # The installed app loads its own Sparkle, never the build checkout's copy.
  install_name_tool -delete_rpath "$(dirname "$sparkle")" "$contents/MacOS/$executable"
  symbols="$cargo_target/$target_dir/bay-gpui.dSYM"
  [[ -d "$symbols" ]] || { echo "build-app: distribution has no packed dSYM" >&2; exit 1; }
  mkdir -p "$out/dSYMs"
  rm -rf "$out/dSYMs/Bay.app.dSYM"
  cp -RL "$symbols" "$out/dSYMs/Bay.app.dSYM"
  if [ -f "$out/dSYMs/Bay.app.dSYM/Contents/Resources/DWARF/bay-gpui" ]; then
    mv "$out/dSYMs/Bay.app.dSYM/Contents/Resources/DWARF/bay-gpui" "$out/dSYMs/Bay.app.dSYM/Contents/Resources/DWARF/Bay"
  fi
  binary_uuid=$(dwarfdump --uuid "$contents/MacOS/$executable" | awk '{print $2, $3}')
  symbols_uuid=$(dwarfdump --uuid "$out/dSYMs/Bay.app.dSYM" | awk '{print $2, $3}')
  [[ -n "$binary_uuid" && "$binary_uuid" = "$symbols_uuid" ]] || { echo "build-app: executable and dSYM UUIDs differ" >&2; exit 1; }
else
  sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build/" "$workspace/crates/ui/bay-app/resources/Info.plist" >"$contents/Info.plist"
fi
plutil -lint "$contents/Info.plist" >/dev/null
printf 'APPL????' >"$contents/PkgInfo"

# What the host glue reads from the bundle: the page script and the content blocker's lists and resources.
glue="$repo/packages/chromium/macos"
cp "$glue/page_script.js" "$glue/filter_lists.json" "$contents/Resources/"
cp "$repo/packaging/macos/Bay.sdef" "$contents/Resources/"
# The Dock tile uses the same artwork as Settings, even after the app quits.
art="$repo/packaging/macos/Assets.xcassets"
cp "$art/AppIcon.appiconset/icon_512x512_1x.png" "$contents/Resources/AppIcon.png"
for icon in Navy Coral Noir Cobalt Bridge; do
  lower=$(printf '%s' "$icon" | tr '[:upper:]' '[:lower:]')
  cp "$art/AppIcon$icon.imageset/$lower.png" "$contents/Resources/AppIcon$icon.png"
done
if [ "$distribution" = 1 ]; then
  iconset="$out/AppIcon.iconset"
  mkdir -p "$iconset"
  for size in 16 32 128 256 512; do
    cp "$art/AppIcon.appiconset/icon_${size}x${size}_1x.png" "$iconset/icon_${size}x${size}.png"
    cp "$art/AppIcon.appiconset/icon_${size}x${size}_2x.png" "$iconset/icon_${size}x${size}@2x.png"
  done
  iconutil -c icns "$iconset" -o "$contents/Resources/AppIcon.icns"
  rm -rf "$iconset"
fi
TARGET_BUILD_DIR="$out" PLUGINS_FOLDER_PATH="$app_name.app/Contents/PlugIns" \
  DERIVED_FILE_DIR="$workspace/target/gpui-dock" PRODUCT_BUNDLE_IDENTIFIER="$bundle_id" \
  MARKETING_VERSION="$version" CURRENT_PROJECT_VERSION="$build" "$repo/packages/desktop/docktile/build.sh"
"$repo/packages/chromium/scripts/filter-lists.sh"
"$repo/packages/chromium/scripts/blocker-resources.sh"
mkdir -p "$contents/Resources/FilterLists" "$contents/Resources/ContentBlocker"
rsync -a --include '*.txt' --exclude '*' "$repo/packages/chromium/vendor/filter-lists/" "$contents/Resources/FilterLists/"
rsync -a "$repo/packages/chromium/vendor/blocker-resources/" "$contents/Resources/ContentBlocker/"
# An engine of those lists, already compiled: a new profile blocks with it while its own compiles.
# Cache by input hash so dev rebuilds skip recompiling filter lists when neither the lists nor the blocker changed.
stand_in_cache="$workspace/target/gpui-stand-in"
stand_in_key=$(
  {
    shasum -a 256 "$glue/filter_lists.json"
    shasum -a 256 "$workspace/crates/core/bay-lists/examples/stand-in-engine.rs"
    shasum -a 256 "$contents/Resources/FilterLists"/*.txt
    (cd "$workspace" && find crates/core/bay-lists/src crates/core/bay-adblock/src -type f -name '*.rs' | sort | xargs shasum -a 256)
  } | shasum -a 256 | awk '{print $1}'
)
if [[ -f "$stand_in_cache/$stand_in_key/engine.dat" && -f "$stand_in_cache/$stand_in_key/engine.json" ]]; then
  cp "$stand_in_cache/$stand_in_key/engine.dat" "$stand_in_cache/$stand_in_key/engine.json" "$contents/Resources/FilterLists/"
else
  (cd "$workspace" && cargo run -p bay-lists --example stand-in-engine --profile "$profile" --locked -- \
    "$contents/Resources/FilterLists" "$glue/filter_lists.json")
  rm -rf "$stand_in_cache"
  mkdir -p "$stand_in_cache/$stand_in_key"
  cp "$contents/Resources/FilterLists/engine.dat" "$contents/Resources/FilterLists/engine.json" "$stand_in_cache/$stand_in_key/"
fi

# The bay command's installer (packages/desktop/scripts/bundle-cli-installer.sh): a release build pins its CLI checksum;
# a development build has none, so its Install says there's no verified release.
install -m 0644 "$repo/apps/cli/install.sh" "$contents/Resources/bay-cli-install.sh"
if [ -n "${BAY_CLI_SHA256_FILE:-}" ]; then
  install -m 0644 "$BAY_CLI_SHA256_FILE" "$contents/Resources/bay-cli.sha256"
else
  rm -f "$contents/Resources/bay-cli.sha256"
fi

codesign --force --sign - "$contents/MacOS/bay-plugin-network"
codesign --force --sign - "$contents/MacOS/$executable"
codesign --force --sign - "$app"
if [[ "$distribution" = 0 ]]; then
  codesign --verify --deep --strict "$app"
fi
echo "$app"
