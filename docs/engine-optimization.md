# Compare macOS arm64 BayEngine builds

Use a writable Chromium checkout prepared with the [build guide](../BUILDING.md). Keep the same Bay revision,
Chromium revision, patches and GN baseline for both runs. Allow space for another full framework build and its
ThinLTO cache. A small Ninja job count still permits a memory-intensive ThinLTO link.

## Build the pair

From the Bay repository, with the same environment used to prepare Chromium, run

```sh
export CB="${CB:-$HOME/chromium-build-159}"
source engine/patches/build/env.sh
scripts/agent/engine-build -- -j 4 chrome_framework
scripts/agent/engine-build --optimized -- -j 4 chrome_framework
```

The regular build stays in `out/$GN_OUT_CONFIGS`. The optional build imports that directory's `args.gn` into
`out/${GN_OUT_CONFIGS}_optimized`. It sets `is_official_build=true`, `use_thin_lto=true`, `chrome_pgo_phase=2`
and `v8_enable_builtins_optimization=true`. It sets `enable_stripping=false` and `enable_dsyms=false` explicitly
because official macOS builds normally enable both. Keep both engine binaries unstripped. Only the private
release copy goes through the [release stripping and signing steps](releasing.md).

A build driver can call `scripts/agent/prepare-optimized out/Release_GN_arm64` by absolute script path from
Chromium's `src`, with depot_tools on PATH and the Chromium lock held. It fetches and validates the profiles,
then generates the sibling GN output. Run Ninja there only after the helper succeeds. A smaller compile check
exercises the macOS CDM storage code with RLZ reporting disabled.

```sh
scripts/agent/engine-build --optimized -- -j 2 obj/chrome/browser/media/impl/cdm_storage_id.o rlz:cdm_machine_id
```

Only the full build runs the snapshot
generator and links the framework.

## What failure means

- Chromium's updater fetches `chrome/build/mac-arm.pgo.txt`'s profile from the bucket in Chromium's DEPS.
  The helper verifies the profile against the content SHA-1 embedded in its pinned filename, including cache hits.
- V8's downloader uses `v8/include/v8-version.h` and checks the profile revision against Chromium's DEPS.
  On macOS arm64, V8 deliberately shares the Clang `x64.profile` graph hints. The helper checks for the matching
  version, hashes and branch hints. It requests a fresh download if only metadata remains in the cache.
- After GN, the helper checks the generated base compile flags, framework link and arm64 snapshot command.
  The snapshot generator must consume the profile and abort on incompatible builtins. If upstream changes the
  GN layout, review those commands before updating the checks.
- Missing, stale or invalid profiles stop the optimized build. Check the reported pin, cache file and network
  access. A newly published Chromium tag may need time for its matching profiles to appear. Never substitute a
  different revision or reuse an older optimized output after failure.

## Measure the two engines

Use Node 22 or newer. Stage two development bundles with release optimizations and the GPUI harness.
Run on an idle Mac with a fixed power mode and display configuration. Avoid simultaneous builds.

```sh
for config in "$GN_OUT_CONFIGS" "${GN_OUT_CONFIGS}_optimized"; do
  NNCORE_FRAMEWORK="$CHROMIUM_SRC/out/$config/Chromium Framework.framework" \
    scripts/gpui/build-app.sh --release --out "$PWD/target/$config" || exit 1
done

node scripts/benchmarks/engine.mjs \
  "target/$GN_OUT_CONFIGS/Bay GPUI.app" \
  "target/${GN_OUT_CONFIGS}_optimized/Bay GPUI.app" \
  "$CHROMIUM_SRC/third_party/speedometer/v3.1" 6 > "$HOME/bay-engine-comparison.json"
```

The runner rejects identical framework binaries. It alternates which bundle runs first, starts each app with a
fresh temporary profile and serves the same local files over loopback with HTTP caching disabled. Each sample
records Navigation Timing `loadEventEnd` in milliseconds for Next.js news, CodeMirror and React TodoMVC,
then runs the full Speedometer 3.1 suite with its default parameters. The hidden GPUI harness keeps rendering
enabled. These are local comparisons under harness conditions. They exclude launch time and network latency
to public sites.

Use six pairs by default to balance order. The JSON contains machine information, framework SHA-256 and size,
raw samples, medians, ranges and percentage changes relative to baseline. Lower navigation times and higher
Speedometer scores are better. Repeat noisy comparisons before drawing conclusions. Keep the revisions,
power settings and raw results together. There is no automatic release promotion.

Run the fixture tests without Chromium or an app launch with

```sh
python3 -m unittest scripts/test_macos_engine.py
node --test scripts/benchmarks/engine.test.mjs
```
