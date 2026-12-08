#!/usr/bin/env python3
"""Pinned Windows/Linux x64 engine: download, prepare, build, archive or describe the pin.

Run on Windows from a VS 2026 Developer PowerShell with C++/ATL/MFC and the
10.0.28000.2270 SDK installed. Use a short NTFS path such as C:\\bay-engine.
Linux requires a native x64 Linux host, Chromium build dependencies, the selected
Linux integration patches and the pinned sysroot. All
subprocess failures stop the build. Existing checkouts are never reset.

--runtime gpui (or BAY_DESKTOP_RUNTIME=gpui) builds the browser with the shared
GPUI app linked in (bay_gpui_runtime=true): its own artifact, beside the
default WebUI one.
"""
from __future__ import annotations

import argparse
import contextlib
import fnmatch
import hashlib
import importlib.util
import json
import os
import pathlib
import platform as host_platform
import posixpath
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile

DRIVER_PATH = pathlib.Path(__file__).resolve()
REPO = DRIVER_PATH.parents[1]
LOCK_PATH = REPO / "engine/patches/build/engine-lock.json"
LOCK_DATA = json.loads(LOCK_PATH.read_text(encoding="utf-8"))


# The desktop UI the browser runs: the React WebUI shell (the default) or the shared GPUI app linked into the browser
# process (docs/gpui-windows-linux-plan.html). Each is its own engine artifact.
RUNTIMES = ("webui", "gpui")


def check_runtime(runtime):
    if runtime not in RUNTIMES:
        raise ValueError(f"unsupported desktop runtime: {runtime}")
    return runtime


def platform_lock(platform="win", runtime="webui"):
    if platform not in LOCK_DATA["platforms"]:
        raise ValueError(f"unsupported engine platform: {platform}")
    lock = {**{key: value for key, value in LOCK_DATA.items() if key != "platforms"}, **LOCK_DATA["platforms"][platform]}
    # The pin names the WebUI host; a GPUI build is the same pin with the GPUI app in the browser process.
    if check_runtime(runtime) == "gpui":
        lock["runtime"] = "chrome-gpui"
    return lock


# Retain the Windows import interface used by artifact consumers.
LOCK = platform_lock()
# chrome.exe loads chrome_elf.dll through the private assembly named for its version
# (chrome/app/version_assembly), which this manifest beside it describes.
VERSION_ASSEMBLY = f"{LOCK['chromium']}.manifest"
WEB_SPEC = importlib.util.spec_from_file_location("bay_web_artifacts", DRIVER_PATH.parent / "windows/web-artifacts.py")
web_artifacts = importlib.util.module_from_spec(WEB_SPEC)
WEB_SPEC.loader.exec_module(web_artifacts)
LINUX_SPEC = importlib.util.spec_from_file_location("bay_linux_sysroot", REPO / "engine/patches/build/linux/sysroot.py")
linux_sysroot = importlib.util.module_from_spec(LINUX_SPEC)
LINUX_SPEC.loader.exec_module(linux_sysroot)
GN_ARGS = {
    "is_official_build": False, "is_debug": False, "is_component_build": False,
    "target_cpu": "x64", "enable_cef": False, "dcheck_always_on": False, "use_thin_lto": False,
    "chrome_pgo_phase": 0, "symbol_level": 1, "blink_symbol_level": 0,
    "v8_symbol_level": 0, "proprietary_codecs": True, "ffmpeg_branding": "Chrome",
    "enable_mse_mpeg2ts_stream_parser": True, "enable_widevine": True,
    "treat_warnings_as_errors": False, "fatal_linker_warnings": False,
    "disable_fieldtrial_testing_config": True, "enable_hangout_services_extension": False,
    "enable_remoting": False, "exclude_unwind_tables": True,
    "google_api_key": "", "google_default_client_id": "", "google_default_client_secret": "",
    "use_official_google_api_keys": False, "use_unofficial_version_number": False,
    "v8_drumbrake_bounds_checks": True, "enable_iterator_debugging": False,
    "enable_updater": False, "branding_file_path": "//chrome/app/theme/bay/BRANDING",
}
# Free CI runners have 4 cores and limited disk. Ninja's state also survives
# being stopped and restored from an archive, which is how CI resumes a build.
CI_GN_ARGS = {"symbol_level": 0, "use_siso": False}
STOPPED_EXIT_CODE = 124
def gn_args(platform="win", runtime="webui"):
    args = dict(GN_ARGS)
    if check_runtime(runtime) == "gpui":
        # chrome/browser/bay/gpui/app/runtime.gni
        args["bay_gpui_runtime"] = True
    if platform == "linux":
        args.pop("enable_iterator_debugging")
        args.update(use_sysroot=True, is_cfi=False, use_vaapi=True, rtc_use_pipewire=True)
        # Chromium selects this pinned x64 sysroot itself. An explicit override
        # changes pkg-config arguments and bypasses its generated query cache.
        args["clang_use_chrome_plugins"] = False
    elif platform != "win":
        raise ValueError(f"unsupported engine platform: {platform}")
    return args


def default_root(platform="win"):
    return pathlib.Path(os.environ.get("BAY_ENGINE_ROOT") or
                        ("C:/bay-engine" if platform == "win" else pathlib.Path.home() / "chromium-build"))


def build_identity(platform="win", runtime="webui"):
    return {"lock": platform_lock(platform, runtime), "sourceDigest": source_digest(platform, runtime)}


def require_linux_integration(env, platform):
    if platform != "linux":
        return
    try:
        listing = subprocess.check_output(
            [sys.executable, REPO / "engine/patches/series.py", "files", "--platform", "linux"],
            env=env, text=True, stderr=subprocess.STDOUT)
    except subprocess.CalledProcessError as error:
        raise RuntimeError(f"cannot inspect Linux integration patches:\n{error.output.strip()}") from error
    lines = listing.splitlines()
    for name in ("chromium-bay-layer-linux.patch", "chromium-bay-branding-linux.patch"):
        header = f"chromium {name}:"
        if header not in lines:
            raise RuntimeError(f"Linux engine integration is incomplete: series must route {name} to Linux")
        index = lines.index(header)
        if index + 1 == len(lines) or not lines[index + 1].startswith("  "):
            raise RuntimeError(f"Linux engine integration patch has no target files: {name}")
    require_linux_sysroot(env, platform)


def require_linux_sysroot(env, platform):
    if platform != "linux":
        return
    lock = platform_lock("linux")["sysroot"]
    src = pathlib.Path(env["CHROMIUM_SRC"])
    metadata_path = src / lock["metadataFile"]
    try:
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))[lock["metadataKey"]]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise RuntimeError(f"missing or invalid Chromium sysroot metadata: {metadata_path}; "
                           "finish gclient sync/hooks for the pinned checkout") from error
    expected = {"Sha256Sum": lock["revision"], "SysrootDir": lock["directory"],
                "Tarball": lock["tarball"], "URL": lock["url"]}
    if not isinstance(metadata, dict) or any(metadata.get(key) != value for key, value in expected.items()):
        raise RuntimeError(f"Chromium sysroot metadata does not match engine-lock.json: {metadata_path}")
    directory = src / "build/linux" / lock["directory"]
    if not directory.is_dir():
        raise RuntimeError(f"missing pinned Chromium sysroot: {directory}; finish gclient sync/hooks first")
    # Pinned depot_tools verifies and extracts first-class GCS dependencies before
    # writing this pair. Migration markers override any stale installer stamp.
    revision = lock["revision"]
    receipt = directory / f".{revision}_hash"
    marker = directory / f".{revision}_is_first_class_gcs"
    if receipt.exists() or any(directory.glob(".*_is_first_class_gcs")):
        try:
            valid = (receipt.read_text(encoding="utf-8") == revision + "\n" and
                     marker.read_text(encoding="utf-8") == "1\n")
        except (OSError, ValueError):
            valid = False
        if not valid:
            raise RuntimeError(f"invalid pinned Chromium sysroot GCS receipts: {directory}; "
                               "finish gclient sync for the pinned checkout")
        return
    # install-sysroot.py writes the content-addressed URL verbatim after verifying
    # the archive's SHA-256 and extracting it. A directory alone proves nothing.
    stamp = directory / ".stamp"
    try:
        installed = stamp.read_text(encoding="utf-8")
    except (OSError, ValueError) as error:
        raise RuntimeError(f"missing or invalid Chromium sysroot install stamp: {stamp}; "
                           "rerun build/linux/sysroot_scripts/install-sysroot.py --arch=amd64") from error
    if installed != f"{lock['url']}/{lock['revision']}":
        raise RuntimeError(f"Chromium sysroot install stamp does not match engine-lock.json: {stamp}; "
                           "rerun build/linux/sysroot_scripts/install-sysroot.py --arch=amd64")


def nixos_without_loader(root=pathlib.Path("/")):
    """NixOS has no /lib64 loader for Chromium's downloaded Linux tools until packaging/linux/nix/shell.nix provides one."""
    return (root / "etc/NIXOS").exists() and not (root / "lib64/ld-linux-x86-64.so.2").exists()


def require_tools(names, env):
    for name in names:
        if not shutil.which(name, path=env.get("PATH")):
            raise RuntimeError(f"missing required tool: {name}; install Chromium build dependencies "
                               "and finish depot_tools setup")


def check_root_platform(root, platform):
    marker = root / ".bay-engine-platform"
    if marker.exists() and marker.read_text().strip() != platform:
        raise RuntimeError(f"{root} belongs to another platform; use a separate build root")
    for name in ("bay-engine-source.json", "bay-engine-build.json"):
        stamp = root / name
        if stamp.exists() and json.loads(stamp.read_text())["lock"]["platform"] != platform_lock(platform)["platform"]:
            raise RuntimeError(f"{root} contains another platform's engine; use a separate build root")
    if platform == "linux" and (root / "bay-prepare-state.json").exists():
        raise RuntimeError("Windows preparation state exists; use a separate Linux build root")
    marker.write_text(platform + "\n")


def sha256(path):
    digest = hashlib.sha256()
    with pathlib.Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def source_digest(platform="win", runtime="webui"):
    # The WebUI digest predates runtimes, so only GPUI adds its name.
    digest = hashlib.sha256(platform.encode() + b"\0" + (b"" if check_runtime(runtime) == "webui" else b"gpui\0"))
    gpui_inputs = ("packaging/macos/Assets.xcassets",) if runtime == "gpui" else ()
    for directory in ("engine/patches", "engine/shared", "engine/chromium", "engine/nncore",
                      "packages/adblock/include", "packages/adblock/src", "packages/rust",
                      "packages/mobile-core/crates/bay-core",
                      "packages/import/portable", "packages/import/linux",
                      "packages/sync/portable", "packages/sync/linux", *gpui_inputs):
        base = REPO / directory
        if not base.is_dir():
            continue
        is_package = directory.startswith("packages/")
        paths = []
        for current, dirs, files in os.walk(base):
            rel_current = pathlib.Path(current).relative_to(base)
            # Prune Cargo's build output, package tests, and pycache before walking tens of thousands of files.
            dirs[:] = [
                d for d in dirs
                if d != "__pycache__"
                and not (is_package and d == "tests")
                and not (directory == "packages/rust" and rel_current == pathlib.Path(".") and d == "target")
            ]
            for name in files:
                if not name.endswith(".pyc"):
                    paths.append(pathlib.Path(current) / name)
        for path in sorted(paths):
            if not path.is_file():
                continue
            digest.update(path.relative_to(REPO).as_posix().encode() + b"\0")
            digest.update(bytes.fromhex(sha256(path)))
    for manifest in ("packages/adblock/Cargo.toml", "packages/adblock/Cargo.lock", "packages/mobile-core/Cargo.toml"):
        if (REPO / manifest).is_file():
            digest.update(manifest.encode() + b"\0")
            digest.update(bytes.fromhex(sha256(REPO / manifest)))
    page_script = REPO / "packages/chromium/ios/page_script.js"
    if page_script.is_file():
        digest.update(b"packages/chromium/ios/page_script.js\0")
        digest.update(bytes.fromhex(sha256(page_script)))
    digest.update(bytes.fromhex(sha256(DRIVER_PATH)))
    digest.update(bytes.fromhex(sha256(DRIVER_PATH.parent / "windows/engine.py")))
    digest.update(bytes.fromhex(sha256(DRIVER_PATH.parent / "windows/web-artifacts.py")))
    return digest.hexdigest()


def artifact_id(platform="win", runtime="webui"):
    lock = platform_lock(platform)
    flavor = "" if check_runtime(runtime) == "webui" else f"{runtime}-"
    return f"bay-engine-{lock['chromium']}-{lock['platform']}-x64-{flavor}{source_digest(platform, runtime)[:16]}"


def resolve(command, env):
    command = [str(part) for part in command]
    # Python on Windows does not resolve depot_tools .bat entry points itself.
    if sys.platform == "win32":
        executable = shutil.which(command[0], path=(env or os.environ).get("PATH"))
        if executable:
            command[0] = executable
    print(subprocess.list2cmdline(command), flush=True)
    return command


def run(command, cwd=None, env=None):
    subprocess.run(resolve(command, env), cwd=cwd, env=env, check=True)


def run_until(command, cwd, env, minutes):
    """Run a resumable build, stopping it after `minutes`. Returns whether it finished."""
    command = resolve(command, env)
    windows = sys.platform == "win32"
    # Its own process group, so the stop reaches ninja and the compilers under autoninja.
    group = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if windows else {"start_new_session": True}
    process = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL, **group)
    try:
        code = process.wait(minutes * 60)
    except subprocess.TimeoutExpired:
        with contextlib.suppress(OSError):
            if windows:
                process.send_signal(signal.CTRL_BREAK_EVENT)
            else:
                os.killpg(process.pid, signal.SIGINT)
        try:
            process.wait(120)
        except subprocess.TimeoutExpired:
            # Ninja logs each finished step, so a forced stop only repeats the running ones.
            if windows:
                subprocess.run(["taskkill", "/F", "/T", "/PID", str(process.pid)], check=False)
            else:
                with contextlib.suppress(OSError):
                    os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        return False
    if code:
        raise subprocess.CalledProcessError(code, command)
    return True


def clone_pin(url, destination, revision):
    if not destination.exists():
        run(["git", "clone", "--no-checkout", url, destination])
        # --no-checkout still creates HEAD at the remote default branch. A
        # fresh clone must select our pin before inspecting reusable state.
        run(["git", "checkout", "--detach", revision], cwd=destination)
        return
    current = subprocess.run(["git", "rev-parse", "HEAD"], cwd=destination,
                             capture_output=True, text=True)
    if current.returncode == 0:
        if current.stdout.strip() != revision:
            raise RuntimeError(f"{destination} is at {current.stdout.strip()}, expected {revision}; use a fresh build root")
        dirty = subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=no"], cwd=destination, text=True)
        if dirty.strip():
            raise RuntimeError(f"{destination} has modified tracked files; use a fresh build root")
        return
    run(["git", "checkout", "--detach", revision], cwd=destination)


def environment(root, platform="win", runtime="webui"):
    env = dict(os.environ)
    paths = [str(root / "depot_tools")]
    git = shutil.which("git")
    if git and platform == "win":
        # Git for Windows ships GNU patch; no MSYS shell is needed.
        paths.append(str(pathlib.Path(git).resolve().parents[1] / "usr/bin"))
    env.update(PATH=os.pathsep.join([*paths, env.get("PATH", "")]),
               CB=str(root), CHROMIUM_SRC=str(root / "chromium_git/chromium/src"),
               NN_REPO=str(REPO), NN_SERIES_BASE=str(root / f"series-base-{platform}"),
               BAY_ENGINE_PLATFORM=platform,
               DEPOT_TOOLS_UPDATE="0", DEPOT_TOOLS_METRICS="0",
               CEF_USE_GN="1", CEF_ENABLE_ARM64="0", GN_OUT_CONFIGS="Release_GN_x64",
               PYTHONUNBUFFERED="1")
    if platform == "win":
        env["DEPOT_TOOLS_WIN_TOOLCHAIN"] = "0"
    else:
        env.pop("DEPOT_TOOLS_WIN_TOOLCHAIN", None)
    env["GN_DEFINES"] = " ".join(f"{key}={json.dumps(value)}" for key, value in gn_args(platform, runtime).items())
    return env


@contextlib.contextmanager
def build_lock(root):
    root.mkdir(parents=True, exist_ok=True)
    lock = root / ".bay-build.lock"
    try:
        handle = lock.open("x", encoding="utf-8")
    except FileExistsError:
        raise RuntimeError(f"{lock} exists. Another build may be active; inspect it before removing a stale lock") from None
    try:
        with handle:
            handle.write(str(os.getpid()))
        yield
    finally:
        lock.unlink()


def download(root, env, platform="win"):
    lock = platform_lock(platform)
    if platform == "linux":
        require_tools(("git",), env)
    if any((root / name).exists() for name in (
            "bay-prepare-state.json", "bay-prepare-state-linux.json", "domsubcache.tar.gz")) or \
            (root / "chromium_git/chromium/src" / lock["outputDirectory"] / "build.ninja").exists():
        raise RuntimeError("an engine build exists; use build rather than downloading into a prepared tree")
    for name, url, revision in (
        ("depot_tools", "https://chromium.googlesource.com/chromium/tools/depot_tools.git", lock["depotToolsCommit"]),
        ("ungoogled", "https://github.com/ungoogled-software/ungoogled-chromium.git", lock["ungoogledCommit"]),
    ):
        clone_pin(url, root / name, revision)
    if platform == "win":
        # DEPOT_TOOLS_UPDATE=0 also skips the bootstrap in update_depot_tools.bat.
        run([root / "depot_tools/cipd_bin_setup.bat"], env=env)
        run([root / "depot_tools/bootstrap/win_tools.bat"], env=env)
    if platform == "linux":
        run([root / "depot_tools/ensure_bootstrap"], env=env)
        chromium = root / "chromium_git/chromium"
        if (chromium / ".gclient").exists():
            version_file = chromium / "src/chrome/VERSION"
            if version_file.exists():
                version = dict(line.split("=", 1) for line in version_file.read_text().splitlines() if "=" in line)
                if ".".join(version[key] for key in ("MAJOR", "MINOR", "BUILD", "PATCH")) != lock["chromium"]:
                    raise RuntimeError("existing Chromium version differs from the pin; use a fresh build root")
            # automate-git skips sync when src already exists, even if the
            # previous sync failed partway through fetching dependencies.
            run(["gclient", "sync", "--no-history", "--jobs=1"], cwd=chromium, env=env)
    automate = root / "automate/automate-git.py"
    automate.parent.mkdir(parents=True, exist_ok=True)
    url = f"https://raw.githubusercontent.com/chromiumembedded/cef/{lock['cefCommit']}/tools/automate/automate-git.py"
    with urllib.request.urlopen(url, timeout=90) as response:
        script = response.read().decode("utf-8")
    if platform == "linux":
        anchor = 'run("gclient sync %s" % sync_args, chromium_dir)'
        if script.count(anchor) != 1:
            raise RuntimeError("CEF download script changed; recheck its initial sync concurrency")
        script = script.replace(anchor, 'run("gclient sync --jobs=1 %s" % sync_args, chromium_dir)')
    automate.write_text(script, encoding="utf-8")
    run([sys.executable, automate, f"--download-dir={root / 'chromium_git'}",
         f"--depot-tools-dir={root / 'depot_tools'}", f"--branch={lock['cefBranch']}",
         f"--checkout={lock['cefCommit']}", "--no-chromium-history", "--x64-build",
         "--no-debug-build", "--no-build", "--no-distrib"], env=env)
    verify_checkout(root, platform)


def verify_checkout(root, platform="win"):
    lock = platform_lock(platform)
    src = root / "chromium_git/chromium/src"
    version = dict(line.split("=", 1) for line in (src / "chrome/VERSION").read_text().splitlines() if "=" in line)
    actual = ".".join(version[key] for key in ("MAJOR", "MINOR", "BUILD", "PATCH"))
    if actual != lock["chromium"]:
        raise RuntimeError(f"Chromium version {actual} does not match {lock['chromium']}")
    actual_cef = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=src / "cef", text=True).strip()
    if actual_cef != lock["cefCommit"]:
        raise RuntimeError(f"CEF revision {actual_cef} does not match engine-lock.json")


def series(root, env, command, *options):
    run([sys.executable, REPO / "engine/patches/series.py", command, "--platform", env.get("BAY_ENGINE_PLATFORM", "win"), *options], env=env)


def prepare(root, env, platform="win", runtime="webui"):
    require_linux_integration(env, platform)
    if platform == "linux":
        require_tools(("git", "patch", "gn"), env)
    verify_checkout(root, platform)
    src = pathlib.Path(env["CHROMIUM_SRC"])
    state = root / ("bay-prepare-state.json" if platform == "win" else "bay-prepare-state-linux.json")
    completed = json.loads(state.read_text()) if state.exists() else []

    def step(name, action):
        if name not in completed:
            action()
            completed.append(name)
            state.write_text(json.dumps(completed, indent=2) + "\n")

    def compatibility():
        # Retain the pinned source patch baseline shared with macOS, while
        # compiling Chrome with ENABLE_CEF=false. Bay's CEF-only API patches
        # are macOS-only in series and are never installed on Windows.
        run([sys.executable, "tools/patcher.py"], cwd=src / "cef", env=env)
    step("chromium-compat", compatibility)
    step("ungoogled", lambda: run([sys.executable, REPO / "engine/patches/build/03-ungoogled.py"], env=env))

    def substitute():
        ug = root / "ungoogled"
        patterns = [line.strip() for line in (REPO / "engine/patches/build/domsub-keep-store.txt").read_text().splitlines()
                    if line.strip() and not line.startswith("#")]
        filtered = root / "domain_substitution.filtered.list"
        filtered.write_text("\n".join(line for line in (ug / "domain_substitution.list").read_text().splitlines()
                                      if line and not any(fnmatch.fnmatch(line, pattern) for pattern in patterns)) + "\n")
        cache = root / "domsubcache.tar.gz"
        if cache.exists():
            raise RuntimeError(f"{cache} already exists without a completed domain step; inspect/revert it before retrying")
        run([sys.executable, ug / "utils/domain_substitution.py", "apply", "-r", ug / "domain_regex.list",
             "-f", filtered, "-c", cache, src], cwd=ug, env=env)
    step("domains", substitute)
    series(root, env, "capture-base", "--phase", "chromium")
    series(root, env, "apply", "--phase", "chromium")
    series(root, env, "check")
    generate_gn(root, env, platform, runtime)
    (root / "bay-engine-source.json").write_text(json.dumps(build_identity(platform, runtime), indent=2) + "\n")


def generate_gn(root, env, platform="win", runtime="webui"):
    lock = platform_lock(platform)
    require_linux_sysroot(env, platform)
    src = pathlib.Path(env["CHROMIUM_SRC"])
    if platform == "linux":
        require_tools(("pkg-config", "ar", "tar", "xz"), env)
        linux_sysroot.install(root, src / "build/linux" / lock["sysroot"]["directory"], env, run)
        cef = src / "cef"
        if not (cef / "cef_paths.gypi").is_file():
            run([sys.executable, "tools/version_manager.py", "-u", "--fast-check"], cwd=cef, env=env)
            if not (cef / "cef_paths.gypi").is_file():
                raise RuntimeError("CEF generation did not create cef_paths.gypi")
    # Chrome uses ordinary GN args. CEF's config merger would add client API
    # and CDM requirements that this desktop Chrome target does not need.
    directory = src / lock["outputDirectory"]
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "args.gn").write_text("\n".join(f"{key} = {json.dumps(value)}"
                                                for key, value in gn_args(platform, runtime).items()) + "\n")
    run(["gn", "gen", lock["outputDirectory"]], cwd=src, env=env)


SQLITE_WIN32_HELPERS = ("compact_heap", "mbcs_to_utf8", "mbcs_to_utf8_v2", "reset_heap", "set_directory",
                        "set_directory16", "set_directory8", "sleep", "unicode_to_utf8", "utf8_to_mbcs",
                        "utf8_to_mbcs_v2", "utf8_to_unicode", "write_debug")


# The one Rust library each runtime links, its cargo profile and where its BUILD.gn finds it.
RUST_LIBRARIES = {"webui": ("bay-desktop", "release", "bay_desktop"),
                  "gpui": ("bay-desktop-app", "app", "bay_desktop_app")}


def rust_library(platform, runtime="webui"):
    """(cargo package, profile, output directory, library file, Rust target) for a runtime's one Rust archive."""
    package, profile, name = RUST_LIBRARIES[check_runtime(runtime)]
    target, library = {"win": ("x86_64-pc-windows-msvc", f"{name}.lib"),
                       "linux": ("x86_64-unknown-linux-gnu", f"lib{name}.a")}[platform]
    return package, profile, name, library, target


def build_rust(src, output_directory, env, platform, runtime="webui"):
    """Build the runtime's Rust library where its BUILD.gn links it: bay-desktop (webui/BUILD.gn) for WebUI, or
    bay-desktop-app, the GPUI app with bay-desktop's functions, for GPUI (gpui/app/BUILD.gn)."""
    package, profile, name, library, target = rust_library(platform, runtime)
    cargo_env = dict(env)
    if platform == "win":
        # Chrome links the static C runtime, and one binary can't mix the two.
        cargo_env["RUSTFLAGS"] = "-C target-feature=+crt-static"
        # Chromium's SQLite renames its API but keeps the sqlite3_win32_* helpers, which bay-import's bundled SQLite
        # also defines, so rename those in Bay's copy.
        cargo_env["LIBSQLITE3_FLAGS"] = " ".join(f"-Dsqlite3_win32_{name}=bay_sqlite3_win32_{name}"
                                                 for name in SQLITE_WIN32_HELPERS)
    if platform == "linux":
        # The library's C (bay-import's SQLite) is linked into Chrome against Chromium's Debian sysroot, so compile it
        # with Chromium's clang against that sysroot too: the runner's newer glibc headers turn fcntl into fcntl64,
        # which the sysroot's libc doesn't have.
        sysroot = src / "build/linux" / platform_lock("linux")["sysroot"]["directory"]
        clang = src / "third_party/llvm-build/Release+Asserts/bin"
        key = target.replace("-", "_")
        cargo_env[f"CC_{key}"] = str(clang / "clang")
        cargo_env[f"AR_{key}"] = str(clang / "llvm-ar")
        cargo_env[f"CFLAGS_{key}"] = f"--target={target} --sysroot={sysroot}"
        if runtime == "gpui":
            # GPUI's -sys crates (fontconfig, freetype) look their libraries up with pkg-config: find the sysroot's,
            # which Chrome links against, never the build machine's. freetype-sys would otherwise compile a second
            # FreeType beside Chromium's.
            cargo_env["PKG_CONFIG_SYSROOT_DIR"] = str(sysroot)
            cargo_env["PKG_CONFIG_LIBDIR"] = os.pathsep.join(
                str(sysroot / directory) for directory in
                ("usr/lib/x86_64-linux-gnu/pkgconfig", "usr/lib/pkgconfig", "usr/share/pkgconfig"))
    workspace = REPO / "packages/rust"
    run(["cargo", "rustc", "--locked", "--profile", profile, "--package", package, "--lib",
         "--crate-type", "staticlib", "--target", target, "--", "--print", "native-static-libs"],
        cwd=workspace, env=cargo_env)
    destination = src / output_directory / name
    destination.mkdir(parents=True, exist_ok=True)
    cargo_target = pathlib.Path(cargo_env.get("CARGO_TARGET_DIR", workspace / "target"))
    if not cargo_target.is_absolute():
        cargo_target = workspace / cargo_target
    shutil.copy2(cargo_target / target / profile / library, destination / library)
    rename_personality(src, destination, library, env)


def rename_personality(src, directory, library, env):
    """Rename rust_eh_personality in every object of the library that defines or references it.

    The browser already links Chromium's own Rust std, and the library carries a second; this is their one unmangled
    clash. Only those members are rewritten because llvm-objcopy rejects a whole Windows staticlib, whose raw-dylib
    import members it can't read.
    """
    tools = llvm_tools(src, env)
    listing = subprocess.run([tools["llvm-nm"], "-A", library], cwd=directory, env=env,
                             check=True, capture_output=True, text=True).stdout
    # Each line reads "<library>:<member>: [address] <type> <symbol>".
    members = [line.split(":")[1] for line in listing.splitlines() if line.endswith(" rust_eh_personality")]
    for member in members:
        run([tools["llvm-ar"], "x", library, member], cwd=directory, env=env)
        run([tools["llvm-objcopy"], "--redefine-sym", "rust_eh_personality=bay_adblock_rust_eh_personality", member],
            cwd=directory, env=env)
        run([tools["llvm-ar"], "r", library, member], cwd=directory, env=env)
        (directory / member).unlink()


LLVM_TOOLS = ("llvm-ar", "llvm-nm", "llvm-objcopy")


def llvm_tools(src, env):
    """LLVM_TOOLS from Chromium's toolchain (its Linux one has them), else from Rust's llvm-tools component."""
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], env=env, check=True,
                             capture_output=True, text=True).stdout.strip()
    directories = [src / "third_party/llvm-build/Release+Asserts/bin",
                   *sorted(pathlib.Path(sysroot).glob("lib/rustlib/*/bin"))]
    for directory in directories:
        tools = {name: shutil.which(name, path=str(directory)) for name in LLVM_TOOLS}
        if all(tools.values()):
            return tools
    raise RuntimeError("llvm-ar, llvm-nm and llvm-objcopy are missing: "
                       "add Rust's llvm-tools component (rustup component add llvm-tools)")


SOURCE_SUFFIXES = (".c", ".cc", ".cpp")


def series_touches(path, paths):
    """Whether `path` is one of the series' paths or inside one of its directories (which end in /)."""
    return any(path == entry or (entry.endswith("/") and path.startswith(entry)) for entry in paths)


def chromium_ninja(src):
    ninja = shutil.which("ninja", path=str(src / "third_party/ninja"))
    if not ninja:
        raise RuntimeError("Chromium's ninja is missing from third_party/ninja")
    return ninja


def changed_objects(ninja, src, output_directory, targets, env):
    """The objects `targets` compile from source files that Bay's series adds or changes."""
    def tool(*arguments):
        return subprocess.run([ninja, "-C", output_directory, "-t", *arguments], cwd=src, env=env,
                              capture_output=True, text=True, check=True).stdout.splitlines()
    listing = subprocess.run([sys.executable, str(REPO / "engine/patches/series.py"), "files",
                              "--platform", env.get("BAY_ENGINE_PLATFORM", "win")],
                             env=env, capture_output=True, text=True, check=True).stdout
    paths = [line.strip() for line in listing.splitlines() if line.startswith("  ")]
    inputs = set(tool("inputs", *targets))
    prefix = posixpath.relpath(".", output_directory) + "/"
    sources = sorted(path for path in inputs if path.startswith(prefix) and path.endswith(SOURCE_SUFFIXES)
                     and series_touches(path[len(prefix):].replace("\\", "/"), paths))
    objects = set()
    # Keep each command well inside Windows' command line limit.
    for start in range(0, len(sources), 100):
        objects.update(line.strip() for line in tool("query", *sources[start:start + 100])
                       if line.startswith("    ") and line.strip() in inputs)
    return sorted(objects)


def compile_changes_first(src, output_directory, targets, jobs, env, minutes):
    """Compile Bay's own and patched sources before the rest, reporting every error among them at once."""
    ninja = chromium_ninja(src)
    objects = changed_objects(ninja, src, output_directory, targets, env)
    print(f"compiling {len(objects)} objects from Bay's changes first", flush=True)
    if not objects:
        return True
    escaped = " ".join(path.replace("$", "$$").replace(" ", "$ ").replace(":", "$:") for path in objects)
    manifest = src / output_directory / "bay_changes.ninja"
    manifest.write_text(f"include build.ninja\nbuild bay_changes: phony {escaped}\n", encoding="utf-8")
    command = [ninja, "-C", output_directory, "-f", manifest.name, "-k", "0"]
    if jobs:
        command += ["-j", str(jobs)]
    return run_until([*command, "bay_changes"], src, env, minutes)


def check_web_features(src, env):
    """Every way a page reaches the browser is covered (engine/web-features.json) before this Chromium builds."""
    run([sys.executable, str(REPO / "scripts/web-features.py"), "check", "--src", str(src)], env=env)


def build(root, env, targets, jobs, platform="win", ci_minutes=None, runtime="webui"):
    lock = platform_lock(platform)
    require_linux_integration(env, platform)
    if platform == "linux":
        require_tools(("git", "gn", "autoninja"), env)
    verify_checkout(root, platform)
    (root / "bay-engine-build.json").unlink(missing_ok=True)
    # A step added since prepare touches files the base lacks: record them before applying it (it keeps the rest).
    series(root, env, "capture-base", "--phase", "chromium")
    series(root, env, "apply", "--phase", "chromium")
    series(root, env, "check")
    generate_gn(root, env, platform, runtime)
    src = pathlib.Path(env["CHROMIUM_SRC"])
    check_web_features(src, env)
    require_tools(("cargo",), env)
    build_rust(src, lock["outputDirectory"], env, platform, runtime)
    targets = targets or (["chrome", "chrome_sandbox"] if platform == "linux" else ["chrome"])
    args = ["autoninja", "-C", lock["outputDirectory"]]
    if jobs:
        args += ["-j", str(jobs)]
    args += targets
    if ci_minutes is None:
        run(args, cwd=src, env=env)
    else:
        started = time.monotonic()
        if not compile_changes_first(src, lock["outputDirectory"], targets, jobs, env, ci_minutes):
            return False
        minutes = ci_minutes - (time.monotonic() - started) / 60
        if minutes <= 0 or not run_until(args, src, env, minutes):
            return False
    (root / "bay-engine-build.json").write_text(json.dumps(build_identity(platform, runtime), indent=2) + "\n")
    return True


def archive(root, output, platform="win", runtime="webui"):
    verify_checkout(root, platform)
    stamp = root / "bay-engine-build.json"
    if not stamp.exists() or json.loads(stamp.read_text()) != build_identity(platform, runtime):
        raise RuntimeError("engine sources changed since the last successful build of this runtime; "
                           "run build before archiving")
    if platform == "linux":
        return archive_linux(root, output, runtime)
    src = root / "chromium_git/chromium/src"
    binaries = src / LOCK["outputDirectory"]
    for required in ("chrome.exe", VERSION_ASSEMBLY, "chrome.dll", "chrome_elf.dll", "notification_helper.exe", "icudtl.dat",
                     "resources.pak", "locales"):
        if not (binaries / required).exists():
            raise RuntimeError(f"missing engine output: {binaries / required}")
    files = {}
    pdbs = sorted(binaries.glob("*.pdb"))
    if not pdbs:
        raise RuntimeError("no PDBs found; symbol_level=1 and a full build are required for release artifacts")
    for path in binaries.iterdir():
        if path.is_file() and path.suffix.lower() in (".dll", ".exe", ".pak", ".dat", ".bin", ".json"):
            files[f"runtime/{path.name}"] = path
    files[f"runtime/{VERSION_ASSEMBLY}"] = binaries / VERSION_ASSEMBLY
    for name in ("locales", "swiftshader", "resources", "WidevineCdm", "MEIPreload", "PrivacySandboxAttestationsPreloaded", "hyphen-data"):
        if (binaries / name).is_dir():
            for path in (binaries / name).rglob("*"):
                if path.is_file():
                    files[f"runtime/{path.relative_to(binaries).as_posix()}"] = path
    identifier = artifact_id("win", runtime)
    manifest = {"schemaVersion": 1, "id": identifier, "lock": platform_lock("win", runtime),
                "sourceDigest": source_digest("win", runtime)}
    if runtime == "webui":
        # The WebUI shell's generated Mojo bindings; the GPUI app reaches the browser in-process instead.
        modules, shared_imports = web_artifacts.mojo_files(binaries / "gen/chrome/browser/bay/webui/resources/tsc")
        for name, path in modules.items():
            files[f"runtime/bay-ui/{name}"] = path
        manifest["mojo"] = {"entrypoint": "runtime/bay-ui/" + web_artifacts.MOJO_ENTRY, "sharedImports": shared_imports}
    manifest["files"] = {name: sha256(path) for name, path in sorted(files.items())}
    output.mkdir(parents=True, exist_ok=True)
    artifact = output / f"{identifier}.zip"
    with zipfile.ZipFile(artifact, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as zip_file:
        for name, path in sorted(files.items()):
            zip_file.write(path, name)
        zip_file.writestr("manifest.json", json.dumps(manifest, indent=2) + "\n")
    with zipfile.ZipFile(output / f"{identifier}-symbols.zip", "w", zipfile.ZIP_DEFLATED) as zip_file:
        for path in pdbs:
            zip_file.write(path, path.name)
    artifact.with_suffix(".zip.sha256").write_text(f"{sha256(artifact)}  {artifact.name}\n")
    print(artifact)


def archive_linux(root, output, runtime="webui"):
    """Package a completed Linux build, extracting symbols from copies of ELF files."""
    require_tools(("zstd", "objcopy", "strip", "readelf"), os.environ)
    binaries = root / "chromium_git/chromium/src" / platform_lock("linux")["outputDirectory"]
    executables = ("bay", "chrome_sandbox", "chrome_crashpad_handler")
    # A CI build (--ci-minutes) has no symbols to split off; a release build must.
    args_file = binaries / "args.gn"
    symbols_required = not (args_file.is_file() and "symbol_level = 0" in args_file.read_text().splitlines())
    for name in (*executables, "icudtl.dat", "resources.pak", "locales"):
        path = binaries / name
        valid_type = path.is_dir() if name == "locales" else path.is_file()
        if not valid_type or path.is_symlink():
            raise RuntimeError(f"missing or symlinked Linux engine output: {path}")
        if name in executables and not os.access(path, os.X_OK):
            raise RuntimeError(f"Linux engine output is not executable: {path}")
    if not any((binaries / "locales").glob("*.pak")):
        raise RuntimeError("Linux locales output has no locale PAKs")
    files = {}
    for path in binaries.iterdir():
        if path.is_file() and (path.name in executables or path.suffix in (".so", ".pak", ".dat", ".bin", ".json")
                               or ".so." in path.name):
            files[f"runtime/{path.name}"] = path
    for name in ("locales", "swiftshader", "resources", "WidevineCdm", "MEIPreload",
                 "PrivacySandboxAttestationsPreloaded", "hyphen-data"):
        if (binaries / name).is_symlink():
            raise RuntimeError(f"Linux archive does not accept symlinks: {binaries / name}")
        if (binaries / name).is_dir():
            for path in (binaries / name).rglob("*"):
                if path.is_symlink():
                    raise RuntimeError(f"Linux archive does not accept symlinks: {path}")
                if path.is_file():
                    files[f"runtime/{path.relative_to(binaries).as_posix()}"] = path
    if runtime == "webui":
        # The WebUI shell's generated Mojo bindings; the GPUI app reaches the browser in-process instead.
        modules, shared_imports = web_artifacts.mojo_files(binaries / "gen/chrome/browser/bay/webui/resources/tsc")
        files.update({f"runtime/bay-ui/{name}": path for name, path in modules.items()})
    # Chromium's default-browser worker uses these sibling helpers. Keep the
    # pinned scripts and their attribution in every Linux runtime, as Helium
    # does, without depending on the build machine's xdg-utils installation.
    xdg_utils = REPO / "engine/patches/build/linux/xdg-utils"
    for name in ("xdg-settings", "xdg-mime", "LICENSE", "README.chromium", "README.bay"):
        source = xdg_utils / name
        if not source.is_file() or source.is_symlink():
            raise RuntimeError(f"missing or symlinked bundled XDG helper: {source}")
        destination = name if name.startswith("xdg-") else f"licenses/xdg-utils/{name}"
        files[f"runtime/{destination}"] = source
    identity = build_identity("linux", runtime)
    identifier = artifact_id("linux", runtime)
    with tempfile.TemporaryDirectory(prefix="bay-linux-archive-") as temporary:
        staging = pathlib.Path(temporary)
        engine_tree = staging / "engine"
        symbols = staging / "symbols"
        symbols.mkdir()
        for name, source in sorted(files.items()):
            if source.is_symlink():
                raise RuntimeError(f"Linux archive does not accept symlinks: {source}")
            target = engine_tree / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)
            # Never distribute a setuid sandbox. Installation policy is separate.
            target.chmod(target.stat().st_mode & 0o777)
            if name in ("runtime/xdg-settings", "runtime/xdg-mime"):
                target.chmod(0o755)
            with target.open("rb") as stream:
                is_elf = stream.read(4) == b"\x7fELF"
            if name.removeprefix("runtime/") in executables and not is_elf:
                raise RuntimeError(f"Linux executable is not ELF: {source}")
            if is_elf:
                sections = subprocess.check_output(["readelf", "--sections", "--wide", source], text=True)
                if ".debug_info" not in sections:
                    if symbols_required and name.removeprefix("runtime/") in executables:
                        raise RuntimeError(f"no debug info in {source}; rebuild with symbol_level=1")
                    continue
                debug = symbols / pathlib.Path(name).parent / ".debug" / (target.name + ".debug")
                debug.parent.mkdir(parents=True, exist_ok=True)
                run(["objcopy", "--only-keep-debug", source, debug])
                debug.chmod(0o644)
                run(["strip", "--strip-debug", target])
                run(["objcopy", f"--add-gnu-debuglink={debug}", target])
        manifest = {"schemaVersion": 1, "id": identifier, **identity,
                    "files": {name: sha256(engine_tree / name) for name in sorted(files)}}
        if runtime == "webui":
            manifest["mojo"] = {"entrypoint": "runtime/bay-ui/" + web_artifacts.MOJO_ENTRY,
                                "sharedImports": shared_imports}
        (engine_tree / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        # Finish validation and compression before publishing either archive.
        archives = []
        for directory, suffix in ((engine_tree, ""), (symbols, "-symbols")):
            tar_path = staging / f"{identifier}{suffix}.tar"
            with tarfile.open(tar_path, "w") as archive_file:
                for path in sorted(directory.rglob("*")):
                    if path.is_file():
                        archive_file.add(path, arcname=path.relative_to(directory).as_posix(), recursive=False)
            compressed = tar_path.with_suffix(".tar.zst")
            run(["zstd", "-T0", "-f", tar_path, "-o", compressed])
            archives.append(compressed)
        output.mkdir(parents=True, exist_ok=True)
        for path in archives:
            destination = output / path.name
            shutil.copy2(path, destination)
            destination.with_suffix(destination.suffix + ".sha256").write_text(
                f"{sha256(destination)}  {destination.name}\n")
    print(output / f"{identifier}.tar.zst")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("pin", "download", "prepare", "build", "archive", "all"))
    parser.add_argument("--platform", choices=("win", "linux"), default="win")
    parser.add_argument("--root", type=pathlib.Path)
    parser.add_argument("--output", type=pathlib.Path, default=REPO / "dist/engine")
    parser.add_argument("--jobs", type=int)
    parser.add_argument("--target", action="append", default=[])
    parser.add_argument("--ci-minutes", type=int,
                        help=f"build for free CI runners, stopping after this long with exit code {STOPPED_EXIT_CODE}")
    parser.add_argument("--runtime", choices=RUNTIMES, default=os.environ.get("BAY_DESKTOP_RUNTIME") or "gpui",
                        help="desktop UI the browser runs (default: $BAY_DESKTOP_RUNTIME, else gpui)")
    args = parser.parse_args()
    platform, runtime = args.platform, check_runtime(args.runtime)
    if args.command == "pin":
        print(json.dumps({"id": artifact_id(platform, runtime), **platform_lock(platform, runtime)}, indent=2))
        return
    if sys.platform != {"win": "win32", "linux": "linux"}[platform]:
        parser.error(f"{platform} engine commands require a native {platform} host; pin works on any host")
    if platform == "linux" and host_platform.machine().lower() not in ("x86_64", "amd64"):
        parser.error("Linux engine commands require an x64 host; cross-compilation is not supported")
    if platform == "linux" and nixos_without_loader():
        parser.error("on NixOS, run engine commands inside nix-shell packaging/linux/nix/shell.nix (docs/linux-building.md)")
    if args.jobs is not None and args.jobs < 1:
        parser.error("--jobs must be positive")
    if args.ci_minutes is not None:
        if args.ci_minutes < 1:
            parser.error("--ci-minutes must be positive")
        GN_ARGS.update(CI_GN_ARGS)
    root = (args.root or default_root(platform)).resolve()
    env = environment(root, platform, runtime)
    with build_lock(root):
        check_root_platform(root, platform)
        (root / "logs").mkdir(parents=True, exist_ok=True)
        if args.command in ("download", "all"):
            download(root, env, platform)
        if args.command in ("prepare", "all"):
            prepare(root, env, platform, runtime)
        if args.command in ("build", "all"):
            if not build(root, env, args.target, args.jobs, platform, ci_minutes=args.ci_minutes, runtime=runtime):
                sys.exit(STOPPED_EXIT_CODE)
        if args.command in ("archive", "all"):
            archive(root, args.output, platform, runtime)


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, ValueError, subprocess.CalledProcessError, OSError) as error:
        sys.exit(str(error))
