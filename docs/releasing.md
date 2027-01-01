# Releasing

For other platforms, see [Linux](#linux), [Windows](#windows) and [mobile releases](mobile-releasing.md).

The [macOS workflow](../.github/workflows/release.yml) builds, signs, notarizes and publishes two channels.

- **Nightly**, every night at 02:30 IST, of `main`, when the app, CLI, packaging, engine or release inputs changed since
  the last release. For testers: fast, tested less. Nobody needs to do anything.
- **Stable**, only when you ask for it.

## Channels

One feed, `appcast.xml` on the latest stable GitHub release (`SUFeedURL`, `baybrowser.in/appcast.xml`, redirects
there). A stable item has no channel; a nightly's carries `<sparkle:channel>nightly</sparkle:channel>`
(`generate_appcast --channel nightly`). Sparkle skips an item on a channel the app doesn't allow and allows none by
default, so every copy on Stable, and every build shipped before channels existed, only sees stable items. A copy on
Nightly allows `nightly` (`allowedChannels(for:)` in `packages/desktop/macos/Updater.swift`) and gets the newest of both.

- **Which channel a copy is on.** Settings › General › Update channel, kept in the defaults key `NNUpdateChannel`.
  Until the user picks, it's the channel of the build that first ran (`BayUpdateChannel` in Info.plist, which
  `release.sh --channel nightly` sets through the build setting `BAY_UPDATE_CHANNEL`). It's written at the first
  launch, so a nightly copy stays on Nightly after it updates to a stable build. Switching to Stable never downgrades:
  Sparkle only offers a higher build, so the copy waits for the next stable. Channel changes are disabled while an
  update is in progress, including a downloaded update waiting to install, because Sparkle has already selected it.
- **Versions.** Sparkle compares the build number (`sparkle:version`); the version string is only shown. A nightly is
  `<next patch>-nightly.<n>` (`scripts/release/next-nightly.sh`), with build `<newest stable build>.<n>`, so
  1.5.2 (42) < 1.5.3-nightly.1 (42.1) < 1.5.3-nightly.2 (42.2) < 1.5.3 (43). Nightlies don't touch the project's
  version: they're built with `MARKETING_VERSION` and `CURRENT_PROJECT_VERSION` overridden. `release.sh` and
  `publish.sh` refuse a build that isn't above every build in the published feed.
- **Feed.** A stable release publishes the merged feed as its own asset and becomes latest. A nightly is a GitHub
  prerelease (so latest, `/download` and the feed's home stay on stable) and re-uploads the merged feed onto the latest
  stable release. `publish.sh` merges the new item onto the feed as published at that moment, keeping the newest 3
  per channel, and deletes nightly releases beyond the newest 5 (never one the feed still lists).
- **Downloads.** Stable: `baybrowser.in/download` (`Bay.dmg` on the latest release). Nightly:
  `baybrowser.in/nightly` (`apps/web/public/_redirects`), `Bay-Nightly.dmg` on the prerelease `nightly`, which
  each nightly replaces.
- **Notes.** A stable's are `release-notes/mac/<version>.md` (the site, the GitHub release and the update dialog). A
  nightly's are the `feat`, `fix` and `perf` commit subjects since the previous release
  (`scripts/release/nightly-notes.sh`), unless `release-notes/mac/<version>.md` exists.

## Shipping a stable release

1. Write `release-notes/mac/<version>.md` (`date:` and `headline:` frontmatter), set `MARKETING_VERSION` to `<version>`
   and bump `CURRENT_PROJECT_VERSION` by one in `scripts/gpui/version.env`, commit
   (`chore: prepare bay <version>`) and push to `main`.
2. If `engine/` changed since the last published engine, [publish it](#engines).
   Record native startup, browser feature and scratch-profile migration results on each platform.
   Run `python3 scripts/web-features.py checklist` and verify each item on the candidate.
3. Run it: Actions › Release › Run workflow › channel `stable`, version `<version>`, or

   ```bash
   gh workflow run release.yml -f channel=stable -f version=<version>
   ```

   `dry_run` builds and signs a candidate and publishes nothing.

Or on this Mac, as before: `bash scripts/release.sh <version>` (with
`DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`), then `scripts/release/publish.sh <version>`.

A nightly by hand: `gh workflow run release.yml` (`-f force=true` even if nothing changed), or locally
`bash scripts/release.sh "$(scripts/release/next-nightly.sh)" --channel nightly` and `publish.sh`.

## Rolling back

To stop offering a bad stable release, serve an earlier one again. Neither way downgrades a copy already on the newer
version: Sparkle, apt, dnf and pacman only offer a higher one, and an older Chromium can't safely open a newer
profile. Ship the fix forward as the next version.

- **Mac.** Mark the earlier release latest: `gh release edit v<version> --latest`. `/download` and the feed follow it,
  and its feed lists nothing newer. Nightlies keep numbering after the newest stable tag (`next-nightly.sh`, and
  `release.sh` reads that release's feed for its build), and put their item on the earlier release's feed, so Nightly
  copies keep updating. The next stable becomes latest again; `gh release edit v<newer> --latest` undoes it sooner.
- **Linux.** `gh workflow run linux-republish.yml -f version=<version>` (`publish.sh --republish`) points the APT and
  RPM repositories, the AppImage update file and the AUR back at `linux-v<version>`'s signed packages. Set
  `linuxVersion` in `apps/web/src/downloads.ts` to it and push `main`. The next Linux release replaces them all.

## GPUI distribution preparation

Check sign-in, screen readers and a signed Sparkle installation and rollback on the candidate.
Keep the version, signing, notarization, content-blocker and Sparkle signature checks enabled.

The GPUI archive uses `scripts/gpui/build-app.sh --distribution`, with the same `Bay.app`, executable `Bay`,
`in.krishkalaria.bay` identity, document handlers, URL schemes, update key and feed. Its plist comes from
`packaging/macos/Info.plist` through `scripts/gpui/bundle-info.py`. The Developer ID export supplies the existing keychain groups and provisioning profile.
The data stays in `~/Library/Application Support/in.krishkalaria.bay`, including `Chromium/Default` and `Profile <id>`.
It has no dev harness: the build and the signature checks fail if the executable contains `dev-eval.js`. Films and
benchmarks that drive the app use `scripts/gpui/build-app.sh --release` instead of a released copy.
Development bundles keep their `.gpui` identity and separate scratch data. An ad-hoc distribution still requires
`BAY_DATA_DIR`; BayEngine refuses an unsigned build access to the installed profile.

### iCloud Passwords and passkeys

After [Apple grants browser passkey access](https://developer.apple.com/contact/request/macos-browsers-passkeys/)
for `in.krishkalaria.bay`, regenerate its Developer ID profile and update `MACOS_PROVISIONING_PROFILE` in CI.
The release selects `Bay-ICloudPasskeys.entitlements` only when the profile grants
`com.apple.developer.web-browser.public-key-credential`. It checks the signed application against the embedded
profile. Without the grant, Chromium still supports a phone or security key and signed builds retain profile passkeys.

On a signed candidate with the grant, use a test account and check both paths independently.

- In Settings › Privacy & Passwords › Passwords, open iCloud Passwords in the Web Store, install Apple's extension in the selected
  space and pair it with the Mac. Check filling in Chromium and the password manager setting after disabling the extension.
- Allow passkeys in Settings, then register and sign in with a passkey in Chromium and WebKit. Cancel a request
  and check the site can offer another sign-in method. Change access in System Settings and check Bay updates on return.

### Protected playback

On macOS, Bay opens [known streaming sites](../crates/core/bay-state/src/store/engines.rs), including
MUBI and Netflix, in WebKit for FairPlay. This requires WebKit, Automatic mode and **Open streaming
sites in WebKit**. A site rule or a tab’s explicit engine choice takes precedence. Providers decide
which browsers, devices and accounts they support. [MUBI lists Safari on Mac and Chrome on Linux](https://help.mubi.com/article/1135-updating-browsers-and-widevine-cdm).

For other sites, an unsupported configuration exposes a manual option in Site Controls. A stalled
encrypted player without keys in the main frame can trigger **Move to WebKit**, **Ask** or **Stay in
Chromium**. A capability probe alone never switches engines. Embedded players can only expose manual
help. A page with keys waiting for a license should stay in its engine.

Chromium on macOS, Windows and Linux registers the Widevine component when built with support.
This build does not bundle the proprietary CDM or enable Google’s component download hosts.
[Widevine requires an agreement](https://developers.google.com/widevine/drm/overview). Windows and
Linux have no WebKit fallback. Keep provider restrictions, content protection and updater policy intact.

- Check **Settings › Advanced › Components** on fresh and existing profiles. A registered component
  at version `0.0.0.0` is missing. A failed update can leave an installed version usable. Reopen Advanced
  for a fresh check. After a component change restart Bay, particularly on Linux where Chromium
  selects the CDM at startup.
- Compare the same AVC/MP4 and VP9/WebM configurations with Widevine and Clear Key on HTTPS.
  `NotSupportedError` before key creation can mean an unavailable key system or an unsupported
  configuration. Check the codec separately with `MediaSource.isTypeSupported`. License delivery and
  output restrictions are later steps. Never collect keys, license messages, URLs or account details.
- With a macOS dev build and the Chromium source checkout, run
  `CB="$HOME/chromium-build-159" node scripts/gpui/test-protected-video.mjs target/gpui`.
  This uses Chromium’s encrypted Clear Key sample on loopback, checks seek and resume after relaunch,
  and exercises a real stall and FairPlay capability check outside the streaming list.
- On the signed candidate, play a film on MUBI and a title from a second provider with authorized test
  accounts. Confirm the engine, advancing audio and video, seek, pause and resume after relaunch. Repeat
  with a Chromium override and check the unsupported path. Record versions, engine and outcome.
  Capability and routing tests alone cannot verify a provider license.

### Local candidate

Build a local ad-hoc candidate without publishing, using a locally built BayEngine framework. The distribution builder fetches
and verifies the pinned Sparkle archive with `scripts/gpui/fetch-sparkle.sh`, or accepts `SPARKLE_FRAMEWORK`:

```bash
BAY_VERSION=1.7.1-nightly.1 BAY_BUILD=46.1 BAY_UPDATE_CHANNEL=nightly \
  scripts/gpui/build-app.sh --distribution --out target/p5-nightly-release
```

## CI

- **plan** works out the version (the next nightly, or checks a stable's against `MARKETING_VERSION`, its notes and
  that it isn't out yet), skips a nightly when nothing changed, requires a prebuilt engine for the exact `engine/`
  tree and checks [Chromium security fixes](#engines) before the build.
- **checks** covers formatting, lint, types, release shell syntax, the telemetry worker and mobile page scripts.
- **build**, on `macos-26` with the newest released Xcode, with no secrets: fetches the engine for this exact
  `engine/` tree, installs the pinned Rust toolchain, fetches Sparkle, and runs
  `scripts/release.sh <version> --channel <channel> --phase build` (the
  archive, signed ad hoc) and uploads it. Before the archive, `packages/desktop/scripts/test-updater.mjs` checks channel
  selection and the pending-install guard against that Sparkle framework.
- **sign** restores no cache and installs nothing but Sparkle's own pinned tools, so no dependency code runs next to
  the keys, and treats the build as untrusted (`.github/release/unpack-build.py`). `.github/release/signing.sh` puts
  the identity in a temporary keychain and the profile, notary and Sparkle keys in files; `release.sh --phase sign`
  exports the archive by hand (`scripts/lib/export-developer-id.sh`, Xcode's export needs a signed-in account),
  strips and signs the private exported copy of Chrome's framework, verifies, notarizes and staples the app and DMG,
  and writes the notes and appcast. The unstripped framework and matching dSYMs remain outside the app; UUIDs and
  exports are compared around `strip -x`. The DMG uses `-format ULMO -imagekey udif-chunk-size=8192`. A step written in
  the workflow removes the keychain and key files, the run fails if the checkout changed,
  and only then the launch check runs (`--phase check`: the final app opened hidden, the content blocker must block an
  ad request, the signature must survive) and `.github/release/check-sparkle.sh` checks the zip's EdDSA signature against the app's
  `SUPublicEDKey`. The dSYMs are kept as a 90-day artifact.
- **publish** runs `scripts/release/publish.sh`, which creates the tag at the built commit if it isn't there yet.

Secrets (repository secrets), set by `scripts/release/ci-secrets.sh` from `~/Documents/bay-developer-id`,
`scripts/.notary.env` and the login keychain:

| Secret | What |
|---|---|
| `MACOS_CERTIFICATE_P12` | base64 of a .p12 with the Developer ID Application certificate and its key |
| `MACOS_CERTIFICATE_PASSWORD` | that .p12's password |
| `MACOS_PROVISIONING_PROFILE` | base64 of the "Bay Developer ID" provisioning profile (the keychain groups need it) |
| `NOTARY_KEY_P8` | base64 of the App Store Connect API key `AuthKey_<id>.p8` |
| `NOTARY_KEY_ID`, `NOTARY_ISSUER` | that key's id and issuer id |
| `SPARKLE_ED_PRIVATE_KEY` | the file `generate_keys -x` writes |

A dry run without the notary secrets builds unnotarized; the others are required.

### Engines

The [Chromium security updates workflow](../.github/workflows/chromium-updates.yml) runs hourly at minute 31 UTC
and on manual dispatch from the default branch. It compares `chromium` and `ungoogledVersion` in
`engine/patches/build/engine-lock.json` with the [Apple silicon Stable rollout](https://developer.chrome.com/docs/web-platform/versionhistory/reference)
serving over half of users, [desktop Stable announcements](https://chromereleases.googleblog.com/feeds/posts/default/-/Desktop%20Update/Stable%20updates)
and the [latest ungoogled release](https://github.com/ungoogled-software/ungoogled-chromium/releases/latest).
The checker switches to `engine/patches/build/mac-engine-lock.json` when the committed engine tree
has a unique row in `packages/chromium/prebuilt-engines.tsv` with the same Chromium commit.
Until then it reports the macOS build as a candidate. Release planning uses `--gate --prebuilt` and
requires this match before allowing the macOS release.

The workflow maintains one GitHub issue, updates its severity and reopens it for later updates. A new Critical
fix or reported exploitation in the wild triggers an urgent comment mentioning the repository owner. Set the
`CHROMIUM_SECURITY_CONTACT` Actions variable to a GitHub username or `org/team` to route mentions elsewhere.
Keep the bot's tracking markers intact. The issue closes once a complete check confirms both shipping pins
cover the tracked versions. Missing data or a disappearing update leaves the issue open.

Run `python3 scripts/check_chromium.py` locally for the report (exit 1 for drift, 2 for incomplete metadata).
For local releases run `python3 scripts/check_chromium.py --gate` before packaging. Release planning runs the
same security check for nightlies, stable builds and dry runs. It compares the shipping pin with the earliest
Mac build in each recent desktop Stable announcement, even during staged rollouts. The Linux and standalone
Windows publish jobs use `--gate --platform linux` and `--gate --platform windows` to check the shared engine
lock against each platform's announced builds before publishing. A newer announcement
blocks release (exit 1) if it lists a High or Critical fix or reports exploitation in the wild. Exploitation
blocks release even with a lower rating, no rating or no CVE identifier. Routine version and ungoogled drift
are advisory. An unavailable or unreadable feed stops planning with an incomplete check (exit 2). A confirmed
blocker takes precedence (exit 1) even if another entry is unreadable. Retry after restoring access or
updating the parser. Run `python3 -m unittest scripts/test_check_chromium.py` offline.

The checker uses published release metadata. It cannot establish individual backports, platform applicability or
undisclosed fixes. Review linked announcements, validate the ungoogled patches and test the desktop builds before
updating the shipping pin.

The app links a prebuilt Chromium Framework, which a runner can't build. Build it here (BUILDING.md), then

```bash
scripts/publish-engine.sh --dry-run   # packs it and prints what it would do
scripts/publish-engine.sh
```

The publisher uploads the unstripped symbols copy to the `engine-<engine tree:12>` prerelease.
Commit and push the appended row in `packages/chromium/prebuilt-engines.tsv`. Release planning
requires a pin for the exact committed engine tree. New rows record the tree, release tag, archive
SHA-256, Bay commit, local Chromium HEAD, adjacent `args.gn` SHA-256 and unstripped framework
binary SHA-256. Preserve that GN file with the local build. Fetching requires the publisher commit
in local history, checks its engine tree, hashes even cached archives, extracts afresh and checks
the binary. Older three-column rows only authenticate the archive against the repository pin.

The publisher observes inputs at packaging time. Chromium HEAD excludes local patches and the
GN digest covers only that file, including any import statements. These observations cannot prove
which sources produced a local binary. Review the pin and build environment before merging.
The release strips and signs a private copy, so its binary digest changes.

### Verifying macOS releases

Real CI releases require GitHub artifact attestations and OIDC. The publish job signs a GitHub
build provenance statement covering the versioned DMG, ZIP, CLI archive and checksum,
`provenance.txt` and `source.spdx.json`. Attestation failure stops publication. Dry runs and manual
local releases do not generate attestations. Verify each downloaded file before relying on it,
using the versioned release assets and a recent GitHub CLI.

```bash
repo=krishkalaria12/bay
for file in "Bay-$VERSION.dmg" "Bay-$VERSION.zip" "bay-cli-$VERSION-macos-arm64.tar.gz" provenance.txt source.spdx.json; do
  gh attestation verify "$file" --repo "$repo" --signer-workflow "$repo/.github/workflows/release.yml" --source-ref refs/heads/main
done
```

Compare the verified source SHA with the release tag and the commit in `provenance.txt`.
The statement identifies the release workflow, which consumes the prebuilt engine. Syft inventories
discoverable source dependencies before installation. The SPDX file can include development and
other platform dependencies and omits components only present in external binaries such as Chromium.
Grype scans the checkout separately on pull requests, main pushes, weekly and on demand. High or
critical findings fail that check. Configure branch protection to require it if desired.

## Linux

Linux has its own versions, starting at 1.0.0, apart from the Mac's: its packages go on the release `linux-v<version>`,
which `publish.sh` creates and never marks latest (the site's `/download` and the Mac appcast follow the latest release).
Notes for it can go in `release-notes/linux/<version>.md`, whose `date:` also dates the AppStream release. One run of
`.github/workflows/linux-build.yml` builds (or reuses) the engine, packages and checks the AppImage, then its
**publish** job runs `scripts/linux/publish.sh`:

```bash
gh workflow run linux-build.yml -f version=<version> -f publish=true
```

Its **plan** job fails at once, before the engine, if the version isn't X.Y.Z, `linux-v<version>` already has its
packages or a secret below is missing. Without `publish` the run is an ordinary test build. To see what a release would
upload without uploading it, run `publish.sh --dry-run` on a run's `bay-linux-packages` with any key in `BAY_GPG_KEY`.

What a release publishes:

| Where | What |
|---|---|
| Release `linux-v<version>` | the `.deb`, signed `.rpm`, tarball, AppImage and its `.zsync`, NixOS closure, `bay-<version>-linux-SHA256SUMS`, and an `.asc` signature for each |
| Prerelease `linux-repo` | the APT repository (`InRelease`, `Release`, `Packages`), the RPM repository (`repomd.xml` and its metadata), the keys `bay.gpg` and `bay.asc`, `bay.repo`, and `Bay-x86_64.AppImage.zsync`, which points at this release's AppImage. Each release replaces them |
| AUR `bay-browser-bin` | `PKGBUILD` and `.SRCINFO`; the package downloads the release's tarball |
| Snap Store `bay-browser` | the snap, on stable, when `SNAPCRAFT_STORE_CREDENTIALS` is set |

Flathub and nixpkgs build from the release's tarball, and their bots open a pull request for each new release once the
first is in: Flathub's checks GitHub's releases every few hours and merges its own (`flathub.json`), and nixpkgs'
(r-ryantm) runs the package's update script. The run's `bay-linux-packages` holds the files for the first pull
requests: `flatpak/` and `nixpkgs/package.nix`.

The site serves both repositories at `baybrowser.in/linux/` (`apps/web/public/_redirects`): indexes and keys
redirect to `linux-repo`, and each package to its release, so `apt`, `dnf` and `zypper` download from GitHub. The
repositories list only the newest release. The redirects deploy with the site from `main`, so they have to be there
before the first Linux release. See [Installing Bay on Linux](linux-install.md) for setup instructions.

The site's download page, `baybrowser.in/downloads/`, links each Linux file by version, because a Linux release is never
GitHub's latest. After publishing, set `linuxVersion` in `apps/web/src/downloads.ts` to the new version and push `main`.

### One-time setup

1. **Signing key.** Every installed copy trusts this key from then on, so keep it backed up with the other signing files
   and never replace it lightly. RSA keeps older rpm and zypper happy; no passphrase, since the secret is the protection.

   ```bash
   gpg --batch --passphrase '' --quick-gen-key 'Bay Linux packages' rsa4096 sign 0
   key=$(gpg --list-secret-keys --with-colons 'Bay Linux packages' | awk -F: '$1 == "fpr" { print $10; exit }')
   gpg --armor --export-secret-keys "$key" >~/Documents/bay-linux-keys/bay-linux-signing-key.asc
   gh secret set LINUX_GPG_PRIVATE_KEY <~/Documents/bay-linux-keys/bay-linux-signing-key.asc
   ```

2. **AUR.** Make an account at aur.archlinux.org, then give CI a key of its own (the account takes several, one per line):

   ```bash
   ssh-keygen -t ed25519 -N '' -C bay-aur-ci -f ~/Documents/bay-linux-keys/aur-ci
   # aur.archlinux.org › My Account › SSH Public Key: add ~/Documents/bay-linux-keys/aur-ci.pub
   gh secret set AUR_SSH_PRIVATE_KEY <~/Documents/bay-linux-keys/aur-ci
   ```

   The first publish creates `bay-browser-bin`. `publish.sh` checks the AUR's published host key.

3. **Site.** Get the `/linux/` lines of `apps/web/public/_redirects` onto `main` and deployed.

After the first release:

4. **Flathub.** First add two or three screenshots of Bay on Linux to `packaging/linux/in.baybrowser.bay.metainfo.xml`
   (`<screenshots>`, with images at stable `https://baybrowser.in/...` URLs): Flathub's linter refuses an app
   without them, and the site's are the Mac app's. Then fork `flathub/flathub`, branch from `new-pr`, add the files from `bay-linux-packages/flatpak/` and open a
   pull request into `new-pr` titled "Add in.baybrowser.bay". Reviewers build it and may ask for changes; once it's
   merged, Flathub makes `flathub/in.baybrowser.bay` and you're its maintainer. For the verified badge, sign in at
   flathub.org and verify the domain `baybrowser.in`, which the app ID names.
5. **Snap Store.** Register the name (`bay` was taken, so it's `bay-browser`) and ask for the sandbox, which
   Chromium-based snaps need and the store grants by hand: a post in forum.snapcraft.io's "store-requests" asking for
   `browser-support` with `allow-sandbox` for `bay-browser`. Mention the `mpris` slot too: it's named `bay`, which isn't
   the snap's name.

   ```bash
   snapcraft register bay-browser
   snapcraft export-login --snaps=bay-browser --channels=stable --acls package_access,package_push,package_release - \
     | gh secret set SNAPCRAFT_STORE_CREDENTIALS
   ```

   The credentials last a year; export them again before they run out.

   The next release uploads it; the first one can be uploaded by hand with `snapcraft upload --release=stable`.
6. **nixpkgs.** Add yourself to `maintainers/maintainer-list.nix` and `bay-linux-packages/nixpkgs/package.nix` as
   `pkgs/by-name/ba/bay-browser/package.nix` (filling in `maintainers`), check it with `nix-build -A bay-browser`, and open the pull
   request.

The `.deb` doesn't add the APT repository on its own, so a `.deb` installed by hand doesn't update.

## Windows

Windows has its own versions, apart from the Mac's, as Linux does: its installer goes on the release
`windows-v<version>`, which `publish.py` creates and never marks latest (the site's `/download` and the Mac appcast
follow the latest release). Notes for it can go in `release-notes/windows/<version>.md`, which become the release's
notes. The installer is unsigned (Bay has no code-signing certificate yet), so its own
updater is off and it reaches people through winget, which takes unsigned installers and usually installs without the
SmartScreen prompt a downloaded installer gets. One run of `.github/workflows/windows-build.yml` builds (or reuses) the
engine and packages the installer, then its **publish** job runs `scripts/windows/publish.py`:

```bash
gh workflow run windows-build.yml -f version=<version> -f publish=true
```

Its **plan** job fails at once, before the engine, if the version isn't X.Y.Z, `windows-v<version>` already has its
installer or `WINGET_TOKEN` isn't set. A published installer is never replaced, because winget pins its checksum; to
retry a release whose winget pull request never opened, delete the installer and its `.sha256` from the release
first. A release must pass the launch check that's only advisory in a test build, and is packaged on
the stable channel. A release run has its own concurrency group, so a `windows-build-N` tag pushed meanwhile neither
cancels it nor is cancelled by it.

What a release publishes:

| Where | What |
|---|---|
| Release `windows-v<version>` | `Bay-<version>-windows-x64-setup.exe` and its `.sha256` |
| `microsoft/winget-pkgs` | a pull request adding `BayBrowser.Bay` `<version>`: the manifests from `scripts/windows/winget.py`, which point at the release's installer |

winget-pkgs' bots install the package in a sandbox and a moderator merges it, which takes a few days for the first
version; later versions of an existing package usually go faster. `publish.py` skips the pull
request when winget-pkgs already has the version. People install with
`winget install BayBrowser.Bay` (or `winget install bay`) and update with `winget upgrade BayBrowser.Bay`.

To see the manifests a release would submit without uploading anything, put an X.Y.Z installer and its `.sha256` from
`package.ps1` in a folder and run `python scripts/windows/publish.py --release <folder> --version <version> --dry-run`;
they're written to `<folder>/winget/<version>`.

### One-time setup

1. **winget token.** wingetcreate forks `microsoft/winget-pkgs` into the token's account and opens each pull request
   from there. Make a classic personal access token (github.com › Settings › Developer settings › Tokens (classic))
   with only `public_repo`, no expiry or a long one, and store it:

   ```bash
   gh secret set WINGET_TOKEN
   ```

2. **Agreement.** The first pull request asks its author to accept Microsoft's contributor license agreement in a
   comment; reply as the bot says. Later pull requests don't ask again.

### Microsoft Store

Every run of `windows-build.yml` also packs an MSIX (`package.ps1 -Msix`, `scripts/windows/msix.py`) into the
artifact `bay-windows-msix`: `Bay-<version>-windows-x64.msix` for the Store, and `-sideload.msix` with
`Bay-sideload.cer`, the same package signed by a throwaway certificate so it installs without the Store. The step is
allowed to fail without stopping the installer. The Store signs what it publishes and updates it, so the package leaves
out the in-app updater; its files stay unsigned. Submit a release run's package (version `X.Y.Z.0`): each submission's
version has to be higher than the last, and the Store refuses a last part other than 0.

To try a package before the Store has it: download `bay-windows-msix`, trust the certificate once from an
administrator PowerShell, then open the `-sideload.msix`:

```powershell
Import-Certificate -FilePath Bay-sideload.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
```

#### One-time setup

1. **Partner Center.** Enrol at storedeveloper.microsoft.com as an individual (free, with an ID check), then Apps and
   games › New product › MSIX or PWA app, and reserve the name (Bay, or Bay Browser if it's taken).
2. **Identity.** Product management › Product identity lists `Package/Identity/Name`, `Package/Identity/Publisher` and
   `Package/Properties/PublisherDisplayName`. Store them, with the name you reserved as the app's display name (Partner
   Center refuses a package whose display name isn't reserved), so the next build's package is the Store's:

   ```bash
   gh variable set BAY_MSIX_NAME --body '<Package/Identity/Name>'
   gh variable set BAY_MSIX_PUBLISHER --body '<Package/Identity/Publisher>'
   gh variable set BAY_MSIX_PUBLISHER_DISPLAY_NAME --body '<Package/Properties/PublisherDisplayName>'
   gh variable set BAY_MSIX_DISPLAY_NAME --body '<the reserved name>'
   ```

   Until then the package is `BayBrowser.Bay` by `CN=BayBrowser`, named Bay, for sideloading only.
3. **First submission.** Pricing: free. Properties: category Productivity, and the privacy policy URL `https://baybrowser.in/privacy/`, which Bay needs since it uses
   the internet. Age ratings: the questionnaire (unrestricted web access). Packages: the `.msix`. Store listing: the
   description and at least one screenshot of Bay on Windows. Submission options: explain `runFullTrust`, e.g. "Bay is
   a Chromium-based desktop web browser; its multi-process, sandboxed engine runs as a full-trust desktop app."
   Certification takes a few days. Later versions are a new submission with the new package.

## Reading a Linux or Windows crash report

Crash reports from the desktop host name each frame by module and offset: a minidump has no symbols. Linux builds keep
frame pointers, so a report has its stack; Windows x64 builds don't, so one has the crashing frame alone. Both ship
Crashpad (`chrome_crashpad_handler` on Linux, `chrome_elf.dll` on Windows), and `engine.py` keeps each release's symbols
in its `-symbols` archive. With the archive that matches the report's version:

```bash
llvm-symbolizer --obj=symbols/.debug/bay.debug 0x<offset>      # Linux
llvm-symbolizer --obj=chrome.dll.pdb 0x<offset>                # Windows
```
