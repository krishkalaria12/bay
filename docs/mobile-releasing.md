# Releasing the phone apps

The [iPhone app](../apps/ios) uses SwiftUI and WebKit. The [Android app](../apps/android) uses
Compose and Bay's Chromium build. They share [bay-core](../crates/core/bay-core) and ship
independently of [desktop releases](releasing.md).

## Versions

The version that ships is `MARKETING_VERSION` in `apps/ios/Project.swift` and `versionName` in
`apps/android/app/build.gradle.kts`. Keep the two the same, and bump both in one pull request before a build. iOS's
build number is `CURRENT_PROJECT_VERSION`; Android's `versionCode` is the CI run number for the APKs CI publishes.

## One-time setup

1. **Apple.** An Apple Developer account and Bay's App Store Connect record. Apple's
   `com.apple.developer.web-browser` entitlement is granted on request, and it is what lets Bay be the default browser
   and take part in AutoFill. Until it is granted, generate the project without `TUIST_BAY_DEFAULT_BROWSER=1`: only
   builds made with it claim the entitlement.

2. **Google.** A Google Play developer account and the Play app with its testing track. The release key is the one in
   the repository secrets (below); keep the key itself outside the repository.

## iOS

```bash
cd apps/ios
TUIST_BAY_DEFAULT_BROWSER=1 scripts/generate.sh   # without the variable until Apple grants the entitlement
xcodebuild -workspace Bay.xcworkspace -scheme Bay -configuration Release -destination 'generic/platform=iOS' \
  -archivePath build/Bay.xcarchive archive
```

Upload the archive to TestFlight from Xcode's Organizer or with `xcodebuild -exportArchive` and an App Store
export options file. Submit the reviewed build through App Store Connect.

## Android builds

`.github/workflows/android-engine.yml` builds Bay's engine (`bay-engine.aar`, from `engine/android`) over up to six
chained stages, then the app around it, and publishes both as a prerelease named after the tag:

```bash
git tag android-engine-N && git push origin android-engine-N
```

A run whose engine sources haven't changed since an earlier one reuses that engine and only builds the app. The APK is
signed with Bay's release key from the repository secrets `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`,
`ANDROID_KEY_ALIAS` and `ANDROID_KEY_PASSWORD`. An APK signed with any other key can't update an installed Bay, so the
key must never be lost or replaced. Without the secrets (a fork), the APK is signed with a throwaway debug key.

To build the app yourself, pin a published engine in `apps/android/engine-pin.json` (the release notes print the line to
use) and run `node apps/android/scripts/fetch-engine.mjs`; a built engine on disk installs with `--from <directory>`. An
Android build stops if no engine is installed. For the Play Store, build the bundle with `./gradlew :app:bundleRelease`
in `apps/android` and sign it with the same key.

Check the Play account's closed testing requirements before scheduling production.

## Checks before a build

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test -p bay-core -p bay-sync -p bay-adblock
pnpm --filter @bay/mobile-pagescripts test
apps/mobile-e2e/run        # every Argent flow on the Android emulator
```

Install the Android debug build before running [the flows](../apps/mobile-e2e/run). Check the same flows
manually on iPhone. Prepare the version bump, store release notes and both store submissions by hand.
