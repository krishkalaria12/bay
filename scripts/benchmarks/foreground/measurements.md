# Foreground measurements

These development runs establish local budgets for Phase 4. Use the [runner](README.md) to collect a reference and candidate on the same hardware. The tables give frame intervals in milliseconds and app-process memory in MiB. Each row summarizes matching repetitions. The budget column uses the measured full UI run as the reference for the next comparison. Values vary with device, engine, OS and build mode.

All runs used a 16 GiB Apple M5 host. Keep the other builds paused while measuring. These measurements cover the macOS development app, iOS Simulator and the Android emulator. Run optimized builds on physical devices before making release decisions.

## Desktop

arm64 Apple M5 16384 MiB · darwin 27.2.0 · 60 Hz · 3 paired runs · `f1617a54ad8da06b`

| Scenario | Pass | Minimal p95 | Full p50 | Full p95 | Full p95 budget | Full browser RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| scroll | cold | 17.60 | 16.70 | 17.70 | 19.47 | 326.3 |
| load | cold | 17.60 | 16.70 | 17.50 | 19.25 | 327.5 |
| tabs | cold | 17.60 | 16.70 | 17.60 | 19.36 | 328.7 |
| spaces | cold | 17.60 | 16.70 | 17.30 | 19.03 | 333.7 |
| scroll | warm | 17.60 | 16.70 | 17.70 | 19.47 | 334.6 |
| load | warm | 17.60 | 16.70 | 17.60 | 19.36 | 335.0 |
| tabs | warm | 17.60 | 16.70 | 17.60 | 19.36 | 335.0 |
| spaces | warm | 17.70 | 16.70 | 17.60 | 19.36 | 335.3 |

The desktop comparison used an earlier staged development build (`9cbcd65d0307b7e8`) and the same signed Chromium framework in both apps. The reference predates PR #53, so this comparison includes other changes since that build. All 16 groups passed the median, p95 and RSS budgets when measured without concurrent builds. Eleven RSS comparisons against an earlier reference collected during builds exceeded budget. Those flags did not recur when the identical reference binary was measured again with builds paused.

Each build also passed nine motion traces. In the eight-link stress run the candidate admitted one background load, promoted the selected last tab while other requests were blocked and never requested the closed tab.

## Android

sdk_gphone64_arm64 · 16 · 60 Hz · 2 paired runs · `345b1021a144df5e`

| Scenario | Pass | Minimal p95 | Full p50 | Full p95 | Full p95 budget | Full PSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| load | cold | 25.00 | 20.83 | 91.67 | 116.67 | 269.9 |
| scroll | cold | 16.67 | 16.67 | 16.67 | 18.33 | 270.2 |
| tabs | cold | 25.00 | 16.67 | 125.00 | 150.00 | 263.8 |
| spaces | cold | 16.67 | 50.00 | 108.33 | 133.33 | 265.1 |
| load | warm | 16.67 | 33.33 | 91.67 | 116.67 | 269.7 |
| scroll | warm | 16.67 | 16.67 | 16.67 | 18.33 | 269.7 |
| tabs | warm | 16.67 | 16.67 | 16.67 | 18.33 | 270.5 |
| spaces | warm | 16.67 | 16.67 | 41.67 | 66.67 | 268.3 |

The Android emulator showed its highest tail latencies on cold tab and Space changes and on loads with all controls visible. Both scroll passes stayed at a 16.67 ms p95. Keep the background admission limit conservative while a visible page is loading. These are initial debug budgets. A comparison with an independently instrumented earlier phone build is still needed to attribute a change.

## iOS

iPhone19,2 · 27.0 · 60 Hz · 2 paired runs · `d526dd2857541a98`

| Scenario | Pass | Minimal p95 | Full p50 | Full p95 | Full p95 budget | Full RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| load | cold | 16.67 | 16.67 | 22.59 | 40.37 | 439.1 |
| scroll | cold | 16.67 | 16.67 | 16.67 | 18.33 | 439.1 |
| tabs | cold | 16.67 | 16.67 | 16.67 | 18.33 | 446.2 |
| spaces | cold | 16.67 | 16.67 | 16.67 | 18.33 | 443.7 |
| load | warm | 16.67 | 16.67 | 16.67 | 18.33 | 442.5 |
| scroll | warm | 16.67 | 16.67 | 16.67 | 18.33 | 441.9 |
| tabs | warm | 16.67 | 16.67 | 16.67 | 18.33 | 442.1 |
| spaces | warm | 16.67 | 16.67 | 16.67 | 18.33 | 442.3 |

The iOS simulator kept a 16.67 ms p95 for both scroll, tab and Space passes. In a separate four-page pressure test, the burst control reached four concurrent captures and added 99.0 MiB to peak app RSS. Serial capture reached one concurrent capture and added 28.6 MiB. This is one controlled comparison of snapshot strategies. The operating system may still reclaim protected pages.

Both phone runs used debug builds. Each phone passed the last-row close, Undo, interrupted fade and single-result keyboard checks. Native motion runs here used 60 Hz and normal motion. Synthetic traces also cover higher refresh rates, reduced motion and reversed exits.
