#!/bin/bash
# Packs a staged Linux app (scripts/linux/build-app.py) for release: the /opt/bay tree with its desktop integration, as
# a .tar.xz, .deb, .rpm, AppImage (with zsync updates) and the AUR bay-browser-bin PKGBUILD, plus SHA256SUMS.
#
#   scripts/linux/release.sh --app dist/linux-app --version 1.4.0 [--output dist/linux-release] [--formats tar,deb,...]
#
# Formats default to tar,deb,rpm,appimage,aur; add nix for a NixOS closure. flatpak writes the Flathub repository's files
# and nixpkgs the nixpkgs package for this release; snap packs the Snap Store's .snap. aur, nix, flatpak, nixpkgs and
# snap need tar.
# Set BAY_GPG_KEY to sign every artifact and
# SHA256SUMS with detached ASCII signatures. scripts/linux/publish.sh publishes them.
set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
packaging="$repo/packaging/linux"
app="" version="" output="$repo/dist/linux-release" formats="tar,deb,rpm,appimage,aur"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --app) app=$2; shift 2 ;;
    --version) version=$2; shift 2 ;;
    --output) output=$2; shift 2 ;;
    --formats) formats=$2; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[[ -n "$app" && -n "$version" ]] || { echo "usage: $0 --app DIR --version X.Y.Z [--output DIR] [--formats LIST]" >&2; exit 2; }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "version must be X.Y.Z: $version" >&2; exit 2; }
want() { [[ ",$formats," == *",$1,"* ]]; }
# makepkg --printsrcinfo's layout for this PKGBUILD's fields, so the AUR copy can be made where makepkg isn't installed.
srcinfo() (
  # shellcheck source=/dev/null
  source "$1"
  printf 'pkgbase = %s\n\tpkgdesc = %s\n\tpkgver = %s\n\tpkgrel = %s\n\turl = %s\n' "$pkgname" "$pkgdesc" "$pkgver" "$pkgrel" "$url"
  for field in arch license depends optdepends provides conflicts options source sha256sums; do
    eval 'values=("${'"$field"'[@]}")'
    for value in "${values[@]}"; do printf '\t%s = %s\n' "$field" "$value"; done
  done
  printf '\npkgname = %s\n' "$pkgname"
)
need() { command -v "$1" >/dev/null || { echo "$2 needs $1 on PATH" >&2; exit 1; }; }
want aur && ! want tar && { echo "the aur format needs tar" >&2; exit 2; }
want nix && ! want tar && { echo "the nix format needs tar" >&2; exit 2; }
for format in flatpak nixpkgs snap; do
  want $format && ! want tar && { echo "the $format format needs tar" >&2; exit 2; }
done
snapcraft=${SNAPCRAFT:-snapcraft}
want snap && need "${snapcraft%% *}" snap
want deb && need dpkg-deb deb
want rpm && need rpmbuild rpm
want appimage && need appimagetool appimage && need zsyncmake appimage
want nix && need nix-build nix && need nix-store nix && need zstd nix
[[ -n "${BAY_GPG_KEY:-}" ]] && need gpg signing

python3 "$repo/scripts/linux/build-app.py" --verify "$app" >/dev/null
# A GPUI build (build-app.py --runtime gpui) keeps every package's identity, wrapper, sandbox and update policy, and adds
# the libraries its renderer and windows need that Chrome's own list doesn't: xkbcommon-x11, fontconfig and FreeType,
# which it links, and Wayland's client, cursor and EGL libraries and the system EGL, which it opens at run time, as it
# does a Vulkan driver. The Vulkan loader ships beside the executable.
runtime=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1])).get("runtime", "webui"))' "$app/app-manifest.json")
deb_gpui="" rpm_gpui=() aur_gpui=""
if [[ "$runtime" == gpui ]]; then
  deb_gpui=", libegl1, libfontconfig1, libfreetype6, libwayland-client0, libwayland-cursor0, libwayland-egl1, libxkbcommon-x11-0"
  rpm_gpui=(--define "bay_gpui 1")
  aur_gpui=" fontconfig freetype2 libglvnd libxkbcommon-x11 wayland"
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$output"
output=$(cd "$output" && pwd)
artifacts=()

# The installed tree, shared by every format.
root="$work/root"
mkdir -p "$root/opt/bay" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/metainfo" \
  "$root/etc/apparmor.d" "$root/etc/bay/native-messaging-hosts" "$root/etc/bay/policies/managed" "$root/etc/bay/policies/recommended"
cp -a "$app/." "$root/opt/bay/"
if [[ "$runtime" == gpui ]]; then
  install -Dm 0644 "$packaging/gpui-runtime.txt" "$root/usr/share/doc/bay-browser/gpui-runtime.txt"
fi
chmod 0755 "$root/opt/bay/bay-wrapper" "$root/opt/bay/chrome-sandbox"
ln -s /opt/bay/bay-wrapper "$root/usr/bin/bay"
install -m 0644 "$packaging/bay.desktop" "$root/usr/share/applications/bay.desktop"
install -m 0644 "$packaging/apparmor/bay" "$root/etc/apparmor.d/bay"
# The release date is the Linux release notes' when they have one (release-notes/ itself is the Mac's).
notes="$repo/release-notes/linux/$version.md"
date=$( { [[ -f "$notes" ]] && sed -n 's/^date: *\([0-9-]*\)$/\1/p' "$notes"; } || true)
date=${date:-$(date -u +%Y-%m-%d)}
sed "s|</component>|  <releases>\n    <release version=\"$version\" date=\"$date\" />\n  </releases>\n</component>|" \
  "$packaging/in.baybrowser.bay.metainfo.xml" >"$root/usr/share/metainfo/in.baybrowser.bay.metainfo.xml"
# The Mac app's icon set: the small cut at 16 and 32, the full mark above (README › The icon).
icons="$repo/apps/browser/macos/Bay-macOS/Assets.xcassets/AppIcon.appiconset"
for pair in 16:icon_16x16_1x 32:icon_32x32_1x 64:icon_32x32_2x 128:icon_128x128_1x 256:icon_256x256_1x 512:icon_512x512_1x; do
  install -Dm 0644 "$icons/${pair#*:}.png" "$root/usr/share/icons/hicolor/${pair%%:*}x${pair%%:*}/apps/bay.png"
done
install -Dm 0644 "$repo/apps/browser/assets/app-icon.svg" "$root/usr/share/icons/hicolor/scalable/apps/bay.svg"

if want tar; then
  # Unpacks to bay-<version>/ holding opt/, usr/ and etc/: copy it to / or run opt/bay/bay-wrapper where it is. The
  # sandbox isn't setuid here; the AUR package sets it as root.
  tarball="$output/bay-$version-linux-x64.tar.xz"
  mv "$root" "$work/bay-$version"
  tar --sort=name --owner=0 --group=0 --numeric-owner -C "$work" -cJf "$tarball" "bay-$version"
  mv "$work/bay-$version" "$root"
  artifacts+=("$tarball")
fi

if want deb; then
  deb="$work/deb"
  cp -a "$root" "$deb"
  chmod 4755 "$deb/opt/bay/chrome-sandbox"
  mkdir -p "$deb/DEBIAN"
  install -m 0755 "$packaging/deb/postinst" "$packaging/deb/prerm" "$deb/DEBIAN/"
  echo /etc/apparmor.d/bay >"$deb/DEBIAN/conffiles"
  # Chrome's own .deb dependencies, unversioned until the engine's glibc floor is measured (engine-lock.json).
  cat >"$deb/DEBIAN/control" <<EOF
Package: bay-browser
Version: $version
Architecture: amd64
Maintainer: Krish Kalaria <https://github.com/krishkalaria12>
Installed-Size: $(du -sk "$deb" | cut -f1)
Depends: ca-certificates, fonts-liberation, libasound2, libatk-bridge2.0-0, libatk1.0-0, libatspi2.0-0, libc6, libcairo2, libcups2, libdbus-1-3, libdrm2, libexpat1, libgbm1, libglib2.0-0, libgtk-3-0 | libgtk-4-1, libnspr4, libnss3, libpango-1.0-0, libsecret-1-0, libudev1, libvulkan1, libx11-6, libxcb1, libxcomposite1, libxdamage1, libxext6, libxfixes3, libxkbcommon0, libxrandr2, xdg-utils$deb_gpui
${deb_gpui:+Recommends: mesa-vulkan-drivers | vulkan-icd
}Provides: www-browser, gnome-www-browser
Section: web
Priority: optional
Homepage: https://baybrowser.in
Description: A fast browser with your tabs in a sidebar
 Bay is a browser built around a sidebar, on Chromium: spaces, pinned tabs and
 folders, Peek and Split View, a command bar, and built-in ad blocking.
EOF
  dpkg-deb --root-owner-group -Zxz --build "$deb" "$output/bay-browser_${version}_amd64.deb" >/dev/null
  artifacts+=("$output/bay-browser_${version}_amd64.deb")
fi

if want rpm; then
  sed "s/@VERSION@/$version/" "$packaging/rpm/bay.spec.in" >"$work/bay.spec"
  rpmbuild -bb --quiet --define "_topdir $work/rpmbuild" --define "_rpmdir $work/rpms" --define "bay_root $root" ${rpm_gpui[@]+"${rpm_gpui[@]}"} \
    --define "_build_name_fmt %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm" "$work/bay.spec"
  cp "$work/rpms/bay-browser-$version-1.x86_64.rpm" "$output/"
  artifacts+=("$output/bay-browser-$version-1.x86_64.rpm")
fi

if want appimage; then
  # AppRun starts opt/bay/bay-wrapper inside the image; the image's name starts "Bay" so AppRun's AppArmor profile
  # (/tmp/.mount_Bay*) matches its mount.
  appdir="$work/Bay.AppDir"
  mkdir -p "$appdir"
  cp -a "$root/opt" "$root/usr" "$appdir/"
  rm "$appdir/usr/bin/bay"
  install -m 0755 "$packaging/AppRun" "$appdir/AppRun"
  sed -e 's|^Exec=/usr/bin/bay|Exec=bay|' -e '/^TryExec=/d' "$packaging/bay.desktop" >"$appdir/bay.desktop"
  cp "$root/usr/share/icons/hicolor/256x256/apps/bay.png" "$appdir/bay.png"
  ln -s bay.png "$appdir/.DirIcon"
  image="$output/Bay-$version-x86_64.AppImage"
  # Updates read one fixed file, which scripts/linux/publish.sh points at each release's image, so they don't depend on
  # GitHub's latest release, which is the Mac app's.
  (cd "$output" && ARCH=x86_64 appimagetool --no-appstream -u "zsync|https://baybrowser.in/linux/Bay-x86_64.AppImage.zsync" \
    "$appdir" "$image" >/dev/null)
  artifacts+=("$image" "$image.zsync")
fi

if want aur; then
  mkdir -p "$output/aur"
  sed -e "s/@VERSION@/$version/" -e "s/@SHA256@/$(sha256sum "$tarball" | cut -d' ' -f1)/" -e "s/@GPUI_DEPENDS@/$aur_gpui/" \
    "$packaging/aur/PKGBUILD.in" >"$output/aur/PKGBUILD"
  srcinfo "$output/aur/PKGBUILD" >"$output/aur/.SRCINFO"
fi

if want flatpak; then
  # The tarball's release URL and checksum, with the files the manifest names: flathub/in.baybrowser.bay's contents.
  mkdir -p "$output/flatpak"
  sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$(sha256sum "$tarball" | cut -d' ' -f1)/" \
    "$packaging/flatpak/in.baybrowser.bay.yaml.in" >"$output/flatpak/in.baybrowser.bay.yaml"
  cp "$packaging/flatpak/bay.sh" "$packaging/flatpak/cobalt.ini" "$packaging/flatpak/flathub.json" "$output/flatpak/"
fi

if want nixpkgs; then
  # pkgs/by-name/ba/bay-browser/package.nix, with the release tarball's SRI hash.
  mkdir -p "$output/nixpkgs"
  hash=$(python3 -c 'import base64, hashlib, sys; print("sha256-" + base64.b64encode(hashlib.sha256(open(sys.argv[1], "rb").read()).digest()).decode())' "$tarball")
  sed -e "s/@VERSION@/$version/" -e "s|@HASH@|$hash|" "$packaging/nix/package.nix" >"$output/nixpkgs/package.nix"
fi

if want snap; then
  # snapcraft packs a project folder: snap/snapcraft.yaml, its launcher and icon, and the tarball the part unpacks.
  project="$work/snap"
  mkdir -p "$project/snap/gui" "$project/snap/local"
  sed "s/@VERSION@/$version/g" "$packaging/snap/snapcraft.yaml.in" >"$project/snap/snapcraft.yaml"
  install -m 0755 "$packaging/snap/local/bay" "$project/snap/local/bay"
  cp "$root/usr/share/icons/hicolor/256x256/apps/bay.png" "$project/snap/gui/bay.png"
  cp "$tarball" "$project/"
  snap="bay-browser_${version}_amd64.snap"
  # CI packs on the runner itself (SNAPCRAFT="sudo snapcraft", BAY_SNAPCRAFT_ARGS=--destructive-mode), which needs
  # Ubuntu 24.04 to match core24; elsewhere snapcraft packs in its own container. snapcraft only writes the snap inside
  # the project.
  # shellcheck disable=SC2086
  (cd "$project" && $snapcraft pack ${BAY_SNAPCRAFT_ARGS:-} --output "$snap")
  mv "$project/$snap" "$output/$snap"
  # sudo snapcraft leaves root-owned parts behind, which the cleanup couldn't remove.
  [[ "$snapcraft" == "sudo "* ]] && sudo rm -rf "$project"
  artifacts+=("$output/$snap")
fi

if want nix; then
  store=$(nix-build "$packaging/nix" --arg tarball "$tarball" --out-link "$work/nix-result")
  [[ "$store" =~ ^/nix/store/[a-z0-9]{32}-bay-browser-[0-9]+\.[0-9]+\.[0-9]+$ && "$store" == *-bay-browser-"$version" ]] || {
    echo "unexpected Nix output: $store" >&2; exit 1;
  }
  # Export every referenced store path, including runtime libraries, for an offline import on NixOS.
  closure=$(nix-store --query --requisites "$store")
  [[ -n "$closure" ]] || { echo "Nix returned an empty closure" >&2; exit 1; }
  paths=()
  while IFS= read -r path; do paths+=("$path"); done <<<"$closure"
  archive="$output/bay-$version-nixos-x64.nar.zst"
  nix-store --export "${paths[@]}" | zstd -T0 -3 -q -f -o "$archive"
  instructions="$output/bay-$version-nixos-x64.README"
  cat >"$instructions" <<EOF
Bay $version for x86_64 NixOS

This archive contains Bay and its complete Nix runtime closure. Importing it
needs no compiler, nixpkgs checkout or dependency downloads.

Verify the downloaded files against SHA256SUMS, then import and install:

  zstd -dc bay-$version-nixos-x64.nar.zst | sudo nix-store --import
  nix --extra-experimental-features nix-command profile install $store
  bay

The first command imports the store paths as root. The second installs Bay in
your user profile and keeps its dependencies from being garbage-collected.
The sandbox uses unprivileged user namespaces. GPU drivers and a running
desktop/keyring still come from your NixOS system.

To build from the ordinary release tarball or install declaratively instead,
see packaging/linux/nix and the NixOS section of docs/linux-building.md.
EOF
  artifacts+=("$archive" "$instructions")
fi

(cd "$output" && sha256sum "${artifacts[@]##*/}" >SHA256SUMS)
if [[ -n "${BAY_GPG_KEY:-}" ]]; then
  for file in "${artifacts[@]}" "$output/SHA256SUMS"; do
    gpg --batch --yes --local-user "$BAY_GPG_KEY" --armor --detach-sign --output "$file.asc" "$file"
  done
fi
printf '%s\n' "${artifacts[@]}" "$output/SHA256SUMS"
