# Building Bay

For Linux packages, see [packaging/linux/README.md](packaging/linux/README.md).

How to build Bay from source on your own Mac: the engine (a patched Chromium), then the app on top of
it. Run every command from the root of your clone.

## What you need

- A Mac with Apple silicon, running macOS 14 or later
- Xcode 26 or later, installed at `/Applications/Xcode.app` (the Command Line Tools alone aren't enough)
- Rust through rustup (`rust-toolchain.toml` picks the version), Node 22+ and pnpm 11
- About 50 GB of free disk for the Chromium source and build, and 16 GB of RAM or more

Then install the JavaScript tooling:

```bash
pnpm install
```

`pnpm install` also turns on the repo's git hooks (`.githooks`).

## 1. Download the engine sources

To keep an older engine build, first run `export CB="$HOME/chromium-build-158"` and keep that
variable set for the download, incremental builds and app staging. The default is `~/chromium-build`.

```bash
scripts/download-engine
```

This downloads the pinned CEF/Chromium 158.0.8127.108 source and its tools into the selected directory. It
doesn't compile anything. If the first Git fetch is interrupted, run it again: the script keeps the
incomplete folder aside and starts over. Run it only once; after the first engine build, use the
incremental command in step 2.

## 2. Compile the engine

Prepare the downloaded tree and build Chrome's framework once:

```bash
export NN_REPO="$PWD"
export CB="${CB:-$HOME/chromium-build}"
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer

scripts/agent/locked chromium -- bash -c '
  set -e
  bash "$CB/scripts/02-cef-patch-and-gen.sh"
  python3 "$CB/scripts/03-ungoogled.py"
  bash "$CB/scripts/04-domain-substitution.sh"
  "$NN_REPO/scripts/agent/engine-build" -- -j 4 chrome_framework
'
```

The first build takes several hours. `-j 4` keeps memory use within 16 GB of RAM; with more memory, raise
it or leave it out.

After that, rebuild only what changed:

```bash
scripts/agent/engine-build -- -j 4 chrome_framework
```

`engine-build` copies the repo's engine code (`engine/chromium`, `engine/shared`, `engine/nncore`) into the Chromium tree
first. Edit those folders in the repo, never the copies under the engine build directory.

## 3. Build and open the app

```bash
pnpm start
```

This builds the GPUI app (`scripts/gpui/build-app.sh`), staging the engine you built in step 2, and runs it in the
foreground with its log in the terminal, on its own scratch data, so it never touches your everyday profile. The
bundle lands in `target/gpui/Bay GPUI.app`. To build without opening it, run `scripts/gpui/build-app.sh`.

The bundle is signed ad hoc, which works without an Apple Developer account. It leaves out the restricted keychain
entitlements, so passkeys saved in the Chrome profile (Touch ID) aren't available. Passkeys from your phone or a
security key still work. An ad hoc build never opens your installed data (it picks a scratch folder unless
`BAY_DATA_DIR` names one): it can't read the real keychain key, so it would drop your sign-ins there.

After changing Rust, Swift or Objective-C++, run `pnpm start` again.

## Checks

These are the checks CI runs on every push and pull request:

```bash
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
cargo fmt --check --all
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --exclude bay-desktop --exclude bay-desktop-app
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
