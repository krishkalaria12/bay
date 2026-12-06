# GPUI Windows/Linux build and test tooling

WebUI remains the default. Select GPUI with `--runtime gpui` or `BAY_DESKTOP_RUNTIME=gpui` in the native engine and
app staging commands. Use separate staged directories for the two runtimes. The engine IDs, source digests and
manifests distinguish them, including the assets and page scripts embedded by the GPUI library.

## Native builds

On Windows, use the existing Visual Studio developer environment and pinned SDK described in `docs/engine-cli.md`:

```powershell
python scripts/windows/engine.py all --runtime gpui --root D:\bay-engine --output dist/engine
python scripts/windows/fetch-engine.py --archive <engine.zip> --sha256 <trusted-sha256> --runtime gpui --destination dist/windows-engine
python scripts/windows/build-app.py --engine dist/windows-engine --runtime gpui --output dist/windows-app
pwsh -File scripts/windows/package.ps1 -Version 0.1.0 -Unsigned
```

On Linux, use the existing native build prerequisites and pinned Chromium sysroot:

```sh
python3 scripts/engine.py --platform linux all --runtime gpui --root /path/to/bay-engine --output dist/engine
python3 scripts/linux/build-app.py --engine-archive <engine.tar.zst> --sha256 <trusted-sha256> --runtime gpui --output dist/linux-app
scripts/linux/release.sh --app dist/linux-app --version 0.1.0 --output dist/linux-release
```

Supply checksums from trusted build configuration. Staging still checks the exact engine pin, the runtime choice
and every payload hash, requires a fresh output directory, and builds or verifies the bundled CLI. GPUI needs no
React bundle. It retains the Chromium resources, locales, compiled codecs, helpers, ANGLE and SwiftShader files.
Linux dependencies and the tarball/AppImage requirements are described in `packaging/linux/gpui-runtime.txt`.
The installer/MSIX and Linux desktop identities, signing paths and update policies are shared with WebUI.

Both existing native build workflows accept a `runtime` dispatch input. Their existing tag triggers also accept
`windows-build-gpui-N` and `linux-build-gpui-N`. GPUI has its own saved-state artifacts, engine artifacts and concurrency
groups. Defining these jobs does not run them. Native builds and package execution belong to Phase 5.

## GN linkage

`//chrome/browser/bay/gpui/app:buildflags` always generates
`chrome/browser/bay/gpui/app/buildflags.h` with `BAY_GPUI_RUNTIME`. The default is false.
`//chrome/browser/bay/gpui/app:rust_app` also always exists, as an empty group when disabled.

With GPUI enabled, `scripts/engine.py` builds `bay-desktop-app` with Cargo's `--profile app --locked`, for the pinned
platform target, then places the archive under `out/Release_GN_x64/bay_desktop_app/`. GN links that archive and the
platform libraries. The crate contains `bay-app` plus the `bay-desktop` rlib so the final link has one Bay Rust archive.
`bay-desktop` itself has no GPUI dependency. The existing Rust/Chromium personality-symbol handling applies to the copy
in the output directory. Shared engine outputs are never stripped by staging or packaging.

The native build prints `native-static-libs` for comparison against the GN list. Windows import libraries follow the
pinned GPUI and wgpu APIs. Linux links the pinned sysroot's versioned `libxkbcommon-x11.so.0` because the sysroot lacks
its unversioned development symlink. Driver-loaded libraries remain package dependencies.

After integrating the host and facade, verify that `bay_gpui_app_start`, `bay_gpui_app_stop` and
`bay_gpui_app_abi_version` survive in the target archive and final browser. The C++ host calls them directly.
These symbols cannot be verified on this build-tooling branch before those sibling changes are integrated.

Windows smoke checks detect packaged GPUI builds from the retained `engine-manifest.json` after signing removes the
unsigned-input `app-manifest.json`. For a custom payload without either manifest, pass `-Runtime gpui` to
`scripts/windows/smoke.ps1`. Staged payloads retain full unsigned-hash verification; signed packages receive runtime
file-presence checks before the smoke launch.

## Phase 5 scenarios

Run these on each target after building and staging both runtimes. Windows/Linux use directories containing
`app-manifest.json`; macOS retains its existing bundle launchers and benchmark probes.

```sh
node scripts/gpui/bench.mjs --gpui dist/linux-app --webui dist/linux-webui-app --runs 1 --tabs 40 --live-tabs 3 --switches 3 --idle 2 --settle 1
node scripts/gpui/state-roundtrip.mjs dist/linux-webui-app dist/linux-app
```

On Windows, substitute `dist/windows-app` and `dist/windows-webui-app`. The state roundtrip launches WebUI, GPUI and
WebUI sequentially on generated scratch documents. It verifies tab retention and settings written by each runtime.
`BAY_DATA_DIR` names Chromium's scratch user-data root. Both native runtimes load persistent documents from its
`BayDocuments` subfolder; the launcher seeds fixtures there. Process records and the GPUI request/reply harness stay
at the scratch root. Relaunching without a fixture preserves the documents written by the preceding runtime.
Each supplied build must live inside the checkout and pass its staging manifest verifier. Real installed profiles,
credentials, import/sync state, updates and rollback require separate acceptance tests.

The desktop benchmark interleaves the existing saved-tab, switching, typing, page-scroll and idle scenarios. It records
the binary hashes, engine provenance, OS/CPU, display-session environment and Chromium GPU information. Linux reads
CPU and RSS counters from `/proc`; Windows reads CPU time and working sets through CIM. PID creation identities keep
reused PIDs out of idle CPU deltas. The free-memory guard stops warming below 512 MiB. `--max-swap-gb` and `--rn-debug`
apply only to macOS.

Windows checks foreground ownership with `GetForegroundWindow`. X11 uses `xdotool`, which must be installed. Native
Wayland records foreground ownership as unavailable. These adapters do not verify occlusion or focus continuously.
`--background` remains a separate diagnostic mode. GPUI frame submission, WebUI two-rAF timings and harness response
latency are separate proxies. Native main-queue timing, wakeups, energy and display presentation remain unavailable;
all performance gate verdicts remain unverified. RSS and working sets must not be compared directly with macOS physical
footprint numbers.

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
node --test scripts/gpui/*.test.mjs
```

The fixture tests run on macOS without launching Windows/Linux binaries. Linux package-format tests skip when the
native GNU tools are unavailable; PowerShell checks likewise need PowerShell. A Windows cross-build on this Mac stopped
before `native-static-libs` at missing `llvm-rc` and MSVC `link.exe`. The GN system-library list still needs native
link verification. macOS app-profile builds of `bay-app` and `bay-desktop-app`, Rust formatting, workspace Clippy and
workspace tests pass here; the build reports that NNCore is not staged in this checkout, so this is library validation,
not a running-browser acceptance result.
