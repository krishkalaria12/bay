# Phone lab

The lab is a separate debug installation, `in.krishkalaria.bay.mobile.native.lab`. The fixtures guard that exact ID before replacing the lab store. iOS compiles its driver only under `BAY_LAB`. Android runs the driver in the instrumentation APK. Neither uses the normal Debug or Release profile. Each launch seeds a fixed tab order and clears saved navigation for the fixture IDs. All pages use loopback and contain no personal data.

Run the commands from the repository root with one emulator or simulator. Keep the system keyboard enabled. For comparable numbers keep the engine, device, OS, thermal state and display settings fixed. Avoid concurrent builds and record the reference before changing the app. Rerun the same commands for the candidate, keeping the earlier JSON for comparison. Use a fresh directory for each run.

## iPhone simulator

Set `UDID` to the booted simulator identifier. Disconnect the simulated hardware keyboard so the software keyboard appears. The sheet test measures the first result against UIKit’s keyboard layout guide, which includes the suggestion strip above the keys. Tuist reads the lab flag at project generation. Regenerate the default project afterwards.

```sh
out=$(mktemp -d)
(
  set -e
  cd apps/ios
  trap 'tuist generate --no-open' EXIT
  TUIST_BAY_LAB=1 tuist generate --no-open
  xcodebuild -workspace Bay.xcworkspace -scheme Bay \
    -destination "platform=iOS Simulator,id=$UDID" -derivedDataPath build/DerivedData \
    -parallel-testing-enabled NO test -only-testing:BayUITests/ForegroundTests \
    -only-testing:BayUITests/MotionTests -only-testing:BayUITests/TabLifecycleTests
)
app=apps/ios/build/DerivedData/Build/Products/Debug-iphonesimulator/Bay.app
data=$(xcrun simctl get_app_container "$UDID" in.krishkalaria.bay.mobile.native.lab data)
collect_ios() {
  node scripts/benchmarks/foreground/mobile.mjs ios "$data/Documents" \
    --binary "$app/Bay.debug.dylib" --binary "$app/Frameworks/BayCore.framework/BayCore" \
    --binary "$app/Frameworks/BayEngine.framework/BayEngine" "$@"
}
collect_ios > "$out/ios.json"
collect_ios --motion > "$out/ios-motion.json"
node scripts/benchmarks/foreground/report.mjs "$out/ios.json" "$out/ios-motion.json"
```

## Android emulator

Use the arm64 emulator and SDK configured for the Android app. Collect before running another connected suite. The Android Gradle plugin replaces the logs on each run.

```sh
out=$(mktemp -d)
(
  cd apps/android
  ./gradlew -PbayLab=true :app:connectedDebugAndroidTest \
    '-Pandroid.testInstrumentationRunnerArguments.class=bay.app.TabLifecycleTest,bay.app.MotionTest,bay.app.ForegroundTest'
)
collect_android() {
  node scripts/benchmarks/foreground/mobile.mjs android \
    apps/android/app/build/outputs/androidTest-results/connected/debug \
    --binary apps/android/app/build/outputs/apk/debug/app-debug.apk "$@"
}
collect_android > "$out/android.json"
collect_android --motion > "$out/android-motion.json"
node scripts/benchmarks/foreground/report.mjs "$out/android.json" "$out/android-motion.json"
```

### Android Library and tab bar

Run this separately after collecting the frame reports above.

```sh
(
  cd apps/android
  ./gradlew -PbayLab=true :app:connectedDebugAndroidTest \
    '-Pandroid.testInstrumentationRunnerArguments.class=bay.app.LibraryPerformanceTest'
  rg 'BayBenchmark: (Library|Toolbar)' app/build/outputs/androidTest-results/connected/debug -g 'logcat-*.txt'
)
```

The lab starts with 100 tabs in the current Space, opens 100 History entries in the background and restores 100 archived tabs. The two timings cover the synchronous button handlers on the main thread. They exclude page loads and drawing the next frame. The test checks selection order, which page stays active, and that only the last restored page mounts. It also checks that the tab bar follows changes to Private and measures 100 reads of the tab count and recent cards with 300 unchanged tabs. Compare medians across runs on the same device and build type.

## What the tests measure

Both apps use the real page host in both modes. Full mode adds the normal browser UI. Two matched repetitions alternate mode order. A cold pass is the first sequence in a fresh browser session. A warm pass repeats it with the same engine and views. This measures interaction cost after startup. The runner navigates to a fresh local path, scrolls 1,536 CSS pixels, activates the other tab, then switches Spaces. It checks the active page and scroll position before accepting samples. The clocks are CADisplayLink on iOS and Choreographer on Android. They measure main-thread frame cadence. GPU presentation time is outside the measurement. Memory samples are app-process RSS on iOS and PSS on Android. They exclude some renderer allocations and are never shown as per-tab estimates.

The collector hashes the tested binaries and rejects missing, duplicate or unmatched samples. Run the [shared report](README.md) with `--baseline` for the corresponding reference. A single set of lab runs establishes a local baseline only. Debug emulators cannot qualify a release for physical devices.

The gesture suite uses a 15-tab Space. It closes the last card, undoes the close, dismisses the grid during a second fade and measures the gap above the keyboard with one suggestion. The lifecycle tests exercise pressure, protected work, sleep and wake, and controlled renderer loss. No production app accepts a renderer-loss command.
