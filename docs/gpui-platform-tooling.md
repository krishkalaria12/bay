# GPUI Windows/Linux build and test tooling

The Windows and Linux browser runs the GPUI app linked into its process. The engine ID, source digest and manifest
cover the assets and page scripts embedded by the GPUI library.

## Native builds

On Windows, use the Visual Studio developer environment and SDK prerequisites in
[`packaging/windows/README.md`](../packaging/windows/README.md):

```powershell
python scripts/windows/engine.py all --root D:\bay-engine --output dist/engine
python scripts/windows/fetch-engine.py --archive <engine.zip> --sha256 <trusted-sha256> --destination dist/windows-engine
python scripts/windows/build-app.py --engine dist/windows-engine --output dist/windows-app
pwsh -File scripts/windows/package.ps1 -Version 0.1.0 -Unsigned
```

On Linux, use the existing native build prerequisites and pinned Chromium sysroot:

```sh
python3 scripts/engine.py --platform linux all --root /path/to/bay-engine --output dist/engine
python3 scripts/linux/build-app.py --engine-archive <engine.tar.zst> --sha256 <trusted-sha256> --output dist/linux-app
scripts/linux/release.sh --app dist/linux-app --version 0.1.0 --output dist/linux-release
```

Supply checksums from trusted build configuration. Staging checks the exact engine pin and every payload hash,
requires a fresh output directory, and builds or verifies the bundled CLI. It retains the Chromium resources, locales,
compiled codecs, helpers, ANGLE and SwiftShader files.
Linux dependencies and the tarball/AppImage requirements are described in `packaging/linux/gpui-runtime.txt`.

## GN linkage

`scripts/engine.py` builds `bay-desktop-app` with Cargo's `--profile app --locked`, for the pinned
platform target, then places the archive under `out/Release_GN_x64/bay_desktop_app/`. GN links that archive and the
platform libraries. The crate contains `bay-app` plus the `bay-desktop` rlib so the final link has one Bay Rust archive.
`bay-desktop` itself has no GPUI dependency. The existing Rust/Chromium personality-symbol handling applies to the copy
in the output directory. Shared engine outputs are never stripped by staging or packaging.

The native build prints `native-static-libs` for comparison against the GN list. Windows import libraries follow the
pinned GPUI and wgpu APIs. Linux links the pinned sysroot's versioned `libxkbcommon-x11.so.0` because the sysroot lacks
its unversioned development symlink. Driver-loaded libraries remain package dependencies.

After integrating the host and facade, verify that `bay_gpui_app_start`, `bay_gpui_app_stop` and
`bay_gpui_app_abi_version` survive in the target archive and final browser. The C++ host calls them directly.
Verifying these symbols requires the actual target archive and browser binary.

Windows smoke checks detect packaged GPUI builds from the retained `engine-manifest.json` after signing removes the
unsigned-input `app-manifest.json`. For a custom payload without either manifest, pass `-Runtime gpui` to
`scripts/windows/smoke.ps1`. Staged payloads retain full unsigned-hash verification; signed packages receive runtime
file-presence checks before the smoke launch.

## Native acceptance and measurements

The former cross-runtime benchmark and state-roundtrip launchers were removed. There is currently no executable
harness here for comparing RN/WebUI with GPUI or cycling their document formats. The historical plans describe those
scenarios, but their old commands cannot establish acceptance on this branch.

On each native platform, record the exact app and engine builds, hardware and display session while checking saved
tabs, switching, typing, page scrolling, idle behavior and scratch-document migration. Keep the original fixture and
the saved documents from each launch. Real credentials, import/sync, updates and rollback require separate acceptance.
CPU, memory, wakeup and presentation measurements still need platform tools and a repeatable measurement procedure.
Linux RSS, Windows working sets and macOS physical footprint are different metrics.

Retained helpers are narrower: `desktop-platform.mjs` verifies and launches Windows/Linux GPUI builds and prepares
scratch documents; `a11y-check.mjs` queries the app's AccessKit tree; `bench-offscreen.m` is a macOS offscreen shim.
None supplies the removed benchmark or roundtrip runner. Windows/Linux staged builds use `app-manifest.json`;
`BAY_DATA_DIR` is their Chromium scratch user-data root and documents live in its `BayDocuments` subfolder.

For AccessKit checks, seed a scratch data directory using the existing session fixture builder:

```sh
node --input-type=module -e "import {session} from './scripts/lib/instance.mjs'; import {prepareDesktopDocuments} from './scripts/gpui/desktop-platform.mjs'; prepareDesktopDocuments('packages/rust/target/a11y-scratch',session({tabs:[{id:'a11y-a',url:'about:blank',title:'Example'}]}));"
node scripts/gpui/a11y-check.mjs --app dist/linux-app --data-dir packages/rust/target/a11y-scratch --strict --keyboard
```

The optional `--app` starts and cleans up a Windows/Linux GPUI instance. Without it, the script inspects an already
running scratch instance. The recorded AccessKit trees do not prove Narrator, NVDA, Orca or other OS screen-reader
behavior. Test those readers on the native desktop, along with X11 and Wayland, IME, rendering recovery, packaged
installation, CLI, notification activation and update/restart behavior.

## Local verification

```sh
python3 -m unittest scripts/test_engine_driver.py scripts/windows/test_engine.py scripts/linux/test_packaging.py engine/chromium/test_apply.py
cd packages/rust
cargo fmt --check --all
cargo clippy --locked --workspace --all-targets -- -D warnings
```

The fixture tests run on macOS without launching Windows/Linux binaries. Linux package-format tests skip when the
native GNU tools are unavailable; PowerShell checks likewise need PowerShell. Run focused crate tests for changed
behavior and the integrated Rust suites at an integration milestone. A Rust check can use the no-engine stand-ins
when NNCore is absent; record that condition with its results. The GN system-library list, exports, native linking,
packaged startup, visual behavior and screen-reader results still require builds and execution on their target hosts.
