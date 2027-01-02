# Building Bay

For Linux packages, see [packaging/linux/README.md](packaging/linux/README.md).

How to build Bay from source on your own Mac: the engine (a patched Chromium), then the app on top of
it. Run every command from the root of your clone.

## What you need

- A Mac with Apple silicon, running macOS 14 or later
- Xcode 26 or later, installed at `/Applications/Xcode.app` (the Command Line Tools alone aren't enough)
- Rust through rustup (`rust-toolchain.toml` picks the version), Node 22+ and pnpm 11
- About 50 GB of free disk for the Chromium source and build, and 16 GB of RAM or more

Put rustup ahead of any system Cargo **in each new shell**, as the app build and Git hook do. Run the following
from the checkout. Both executables should come from rustup so the compiler matches the pinned toolchain and
can reuse the same build artifacts.

```bash
export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo rustc
rustup show active-toolchain
```

Then install the JavaScript tooling:

```bash
pnpm install
```

`pnpm install` also turns on the repo's git hooks (`.githooks`).

### Sharing a Mac across worktrees

Cargo already queues builds that share a target directory. Independent worktrees can each start a full set of
compilers. On a busy Mac, run expensive Rust commands through the shared lock, one at a time per user.

```bash
scripts/agent/locked cargo -- cargo test --locked -p bay-url -p bay-live
scripts/agent/locked cargo --wait 1800 -- .githooks/pre-push
```

The wrapper defaults to four Cargo build jobs and a 500-second wait. Set `CARGO_BUILD_JOBS` to change the build
limit. A timeout exits with code 75 and reports the holder. Run the workspace checks once for the final changes.
Leave long-running app sessions outside the lock so other worktrees can build.

## 1. Prepare BayEngine

BayEngine builds the macOS Chromium framework directly from a Stable tag. The macOS candidate
pins Chromium 159.0.8154.113 and the matching ungoogled patch series in
[mac-engine-lock.json](engine/patches/build/mac-engine-lock.json). The release monitor continues
to check the shipping pin in `engine-lock.json` until a validated framework is promoted.
The other platforms continue to use their own pinned builds.

Use a separate directory for each source revision. Keep `CB` set for builds and app staging.

```bash
export CB="$HOME/chromium-build-159"
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
scripts/download-engine --prepare
```

Without `--prepare`, the command only syncs the pinned repositories, dependencies and tools.
Preparation installs the macOS hooks, privacy patches, domain substitutions and Bay layers,
checks the result against a clean replay, then generates the arm64 build. Rerun after a network
failure. If a privacy phase was interrupted, keep that tree for diagnosis and choose a fresh `CB`.
The legacy CEF checkout is never reset. Use the same environment with
`source engine/patches/build/env.sh` for manual series commands.

## 2. Compile the engine

The first build takes several hours. Four jobs suit a 16 GB Mac. Use the same command for incremental builds.

```bash
scripts/agent/engine-build -- -j 4 chrome_framework
```

`engine-build` copies the repo's engine code (`engine/chromium`, `engine/shared`, `engine/nncore`) into the Chromium tree
first. Edit those folders in the repo, never the copies under the engine build directory.

### Compare an optimized macOS engine

Follow the [optimization and benchmark guide](docs/engine-optimization.md) before promoting a candidate.

You can build just the optimized framework after preparation. Run
`scripts/agent/engine-build --optimized -- -j 2 chrome_framework`. The optimized build imports the
standard configuration's generated `args.gn` and enables official build settings, ThinLTO, Chromium PGO
and V8 builtins optimization. A failed profile fetch stops the build. Local staging, release packaging
and engine publishing use the standard framework if present and otherwise select the optimized build.
When both exist, set `NNCORE_FRAMEWORK` for staging or pass the framework path to `scripts/publish-engine.sh`.

For a quick [compile check](docs/screenshots/engine-optimizations.png), run
`scripts/agent/engine-build --optimized -- -j 4 obj/base/base/alias.o obj/base/base/aligned_memory.o`.
A full build takes hours and needs room for a second output directory and the ThinLTO cache.
Lowering Ninja's job count alone does not cap linker memory.

Build both release apps from the same revision, with no edits between builds.

```bash
src="${CHROMIUM_SRC:-$CB/chromium_git/chromium/src}"
scripts/agent/engine-build -- -j 4 chrome_framework
scripts/agent/engine-build --optimized -- -j 4 chrome_framework
for config in Release_GN_arm64 Release_GN_arm64_optimized; do
  NNCORE_FRAMEWORK="$src/out/$config/Chromium Framework.framework" \
    scripts/gpui/build-app.sh --release --out "$PWD/target/$config"
done
```

Before changing release defaults, compare the two `Bay GPUI.app` bundles on the same Mac using separate
scratch `BAY_DATA_DIR` folders. Alternate the run order and record the median and range over at least
five runs per build. Use the same Speedometer 3.1 suite and page set for both. Chromium includes
Speedometer under `$src/third_party/speedometer/v3.1`. For repeatable local page loads, serve that
directory over loopback and measure `performance.getEntriesByType("navigation")[0].loadEventEnd`
after each page finishes loading, with the same cache policy for both builds. Suggested pages include
`resources/newssite/news-next/dist/index.html`, `resources/editors/dist/codemirror.html` and
`resources/todomvc/architecture-examples/react/dist/index.html`. The existing `bench:browsers` launch
timings do not measure these navigations or Speedometer.

## 3. Build and open the app

```bash
pnpm start
```

This builds the GPUI app (`scripts/gpui/build-app.sh`), staging the engine you built in step 2, and runs it in the
foreground with its log in the terminal, on its own scratch data, so it never touches your everyday profile. The
bundle lands in `target/gpui/Bay GPUI.app`. To build without opening it, run `scripts/gpui/build-app.sh`.

Development and `--release` bundles include the dev harness: a script writes a command to `dev-eval.js` in the app's
`BAY_DATA_DIR` and reads the answer from `dev-eval-result.json`. It is bay-app's `harness` feature, off by default and
never in a released build. A Windows or Linux engine build leaves it out unless `BAY_HARNESS=1` is set for
`scripts/engine.py build`.

On macOS, `node scripts/gpui/bench-frames.mjs <build folder>` measures a `--release` bundle with it: how soon a hover and
a key show, and whether the page keeps up with the window while the sidebar slides and a split's divider moves. It takes
about 45 seconds; `--both` adds a run without drawing on input to compare with.

The bundle is signed ad hoc, which works without an Apple Developer account. It leaves out the restricted keychain
entitlements, so passkeys saved in the Chrome profile (Touch ID) aren't available. Passkeys from your phone or a
security key still work. An ad hoc build never opens your installed data (it picks a scratch folder unless
`BAY_DATA_DIR` names one): it can't read the real keychain key, so it would drop your sign-ins there.

Only a distribution build with Bay’s Developer ID signature can use the installed profile and its original
`v10` Bay Safe Storage key. Test launches need a nonempty `BAY_DATA_DIR` separate from that profile. Even a
signed build uses Chromium’s mock Keychain there. The host ignores data directory overrides in argv and
`BAY_CHROMIUM_SWITCHES`. BayEngine checks Chromium’s effective directory and mock switch again before opening
Safe Storage. A mismatch leaves the key unavailable. The installed profile path below the account home
cannot contain symlinks.

After changing Rust, Swift or Objective-C++, run `pnpm start` again.

## Checks

For quick feedback on one package while editing, use its package name, for example:

```bash
cargo fmt --check -p bay-live
cargo test --locked -p bay-live
```

Run the workspace checks before pushing Rust changes. Keep the host test feature enabled across the two Clippy
runs and the tests, as in CI and the pre-push hook, so switching commands can reuse dependencies.

```bash
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --check --all
cargo clippy --locked --workspace --all-targets --features bay-app/chromium-host-tests -- -D warnings
cargo clippy --locked -p bay-app --all-targets --features harness,chromium-host-tests -- -D warnings
cargo test --locked --workspace --features bay-app/chromium-host-tests --exclude bay-desktop --exclude bay-desktop-app
cargo xtask check
pnpm typecheck
pnpm test
pnpm lint
pnpm fmt:check
```

## Troubleshooting

- **"an engine build already exists"** from `scripts/download-engine`: the sources are already there.
  Use `scripts/agent/engine-build` instead.
- **The app build can't find `Chromium Framework.framework`:** the engine hasn't been built yet, or not
  at `$CB/chromium_git/chromium/src/out/Release_GN_arm64`. Run step 2.
- **Metal shader compilation fails with “missing Metal Toolchain”** after installing or updating Xcode.
  Run `xcodebuild -downloadComponent MetalToolchain`, verify with `xcrun -sdk macosx metal --version`,
  then rerun `scripts/gpui/build-app.sh`. The Chromium framework can be reused.
- **XCTest is missing** when running the Swift tests: set `DEVELOPER_DIR` to a full Xcode, as above.
