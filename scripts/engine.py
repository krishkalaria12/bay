#!/usr/bin/env python3
"""Pinned Windows/Linux x64 engine: download, prepare, build, archive or describe the pin.

Run on Windows from a VS 2026 Developer PowerShell with C++/ATL/MFC and the
10.0.28000.2270 SDK installed. Use a short NTFS path such as C:\\bay-engine.
Linux requires a native x64 Linux host, Chromium build dependencies, the selected
Linux integration patches and the pinned sysroot. All
subprocess failures stop the build. Existing checkouts are never reset.

The browser runs the shared GPUI app linked into its process.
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


def platform_lock(platform="win"):
    if platform not in LOCK_DATA["platforms"]:
        raise ValueError(f"unsupported engine platform: {platform}")
    lock = {**{key: value for key, value in LOCK_DATA.items() if key != "platforms"}, **LOCK_DATA["platforms"][platform]}
    if platform == "linux":
        # Linux builds from the Stable tag directly. CEF has no branch for 8154.
        lock.pop("cefBranch", None)
        lock.pop("cefCommit", None)
    # The pin names the WebUI host; the build is the same pin with the GPUI app in the browser process.
    lock["runtime"] = "chrome-gpui"
    return lock


# Retain the Windows import interface used by artifact consumers.
LOCK = platform_lock()
# chrome.exe loads chrome_elf.dll through the private assembly named for its version
# (chrome/app/version_assembly), which this manifest beside it describes.
VERSION_ASSEMBLY = f"{LOCK['chromium']}.manifest"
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
def gn_args(platform="win"):
    args = dict(GN_ARGS)
    if platform == "linux":
        args.pop("enable_iterator_debugging")
        args.pop("enable_cef")
        args.update(chrome_pgo_phase=2, thin_lto_enable_optimizations=True)
        args.update(use_sysroot=True, use_vaapi=True, rtc_use_pipewire=True)
        # Chromium's virtual-call CFI requires a non-component release build with ThinLTO.
        # GPUI passes function pointers from a separately compiled Rust archive, outside
        # Clang's type graph. Keep Chromium's non-official default for indirect calls.
        # Chromium 159 defaults to mold on Linux hosts. Its --ld-path takes precedence over use_lld.
        args.update(is_clang=True, use_mold=False, use_lld=True, use_thin_lto=True, is_cfi=True, use_cfi_icall=False)
        # Chromium selects this pinned x64 sysroot itself. An explicit override
        # changes pkg-config arguments and bypasses its generated query cache.
        args["clang_use_chrome_plugins"] = False
    elif platform != "win":
        raise ValueError(f"unsupported engine platform: {platform}")
    return args


def default_root(platform="win"):
    return pathlib.Path(os.environ.get("BAY_ENGINE_ROOT") or
                        ("C:/bay-engine" if platform == "win" else pathlib.Path.home() / "chromium-build"))


def build_identity(platform="win"):
    return {"lock": platform_lock(platform), "sourceDigest": source_digest(platform)}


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


# What the engine is built from in this repository: its overlay and patches, and the Rust workspace it links.
SOURCE_DIRECTORIES = ("engine/patches", "engine/shared", "engine/chromium", "engine/nncore", "crates", "third_party",
                      "packaging/macos/Assets.xcassets")
SOURCE_FILES = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml",
                "packages/platform/src/desktop-shortcuts.json")


def source_digest(platform="win"):
    digest = hashlib.sha256(platform.encode() + b"\0gpui\0")
    for directory in SOURCE_DIRECTORIES:
        base = REPO / directory
        if not base.is_dir():
            continue
        # The crates' tests don't go into the engine.
        skip_tests = directory == "crates"
        paths = []
        for current, dirs, files in os.walk(base):
            dirs[:] = [d for d in dirs if d != "__pycache__" and not (skip_tests and d == "tests")]
            for name in files:
                if not name.endswith(".pyc"):
                    paths.append(pathlib.Path(current) / name)
        for path in sorted(paths):
            if not path.is_file():
                continue
            digest.update(path.relative_to(REPO).as_posix().encode() + b"\0")
            digest.update(bytes.fromhex(sha256(path)))
    for relative in SOURCE_FILES:
        if (REPO / relative).is_file():
            digest.update(relative.encode() + b"\0")
            digest.update(bytes.fromhex(sha256(REPO / relative)))
    page_script = REPO / "packages/chromium/macos/page_script.js"
    if page_script.is_file():
        digest.update(b"packages/chromium/macos/page_script.js\0")
        digest.update(bytes.fromhex(sha256(page_script)))
    digest.update(bytes.fromhex(sha256(DRIVER_PATH)))
    digest.update(bytes.fromhex(sha256(DRIVER_PATH.parent / "windows/engine.py")))
    digest.update(bytes.fromhex(sha256(DRIVER_PATH.parent / "windows/web-artifacts.py")))
    return digest.hexdigest()


def artifact_id(platform="win"):
    lock = platform_lock(platform)
    return f"bay-engine-{lock['chromium']}-{lock['platform']}-x64-gpui-{source_digest(platform)[:16]}"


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


def environment(root, platform="win"):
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
    env["GN_DEFINES"] = " ".join(f"{key}={json.dumps(value)}" for key, value in gn_args(platform).items())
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
        src = chromium / "src"
        url = "https://chromium.googlesource.com/chromium/src.git"
        if not (src / ".git").is_dir():
            src.mkdir(parents=True, exist_ok=True)
            run(["git", "init", "-q"], cwd=src, env=env)
            run(["git", "remote", "add", "origin", url], cwd=src, env=env)
            run(["git", "fetch", "--depth", "1", "origin", f"refs/tags/{lock['chromium']}"], cwd=src, env=env)
            run(["git", "checkout", "-q", "--detach", "FETCH_HEAD"], cwd=src, env=env)
        verify_checkout(root, platform)
        # Chromium's DEPS hook fetches the profile named by chrome/build/linux.pgo.txt.
        solution = {"name": "src", "url": url, "managed": False, "custom_deps": {},
                    "custom_vars": {"checkout_pgo_profiles": True}}
        (chromium / ".gclient").write_text(f"solutions = {[solution]!r}\n")
        run(["gclient", "sync", "--no-history", "--jobs=1"], cwd=chromium, env=env)
        verify_checkout(root, platform)
        return
    automate = root / "automate/automate-git.py"
    automate.parent.mkdir(parents=True, exist_ok=True)
    url = f"https://raw.githubusercontent.com/chromiumembedded/cef/{lock['cefCommit']}/tools/automate/automate-git.py"
    with urllib.request.urlopen(url, timeout=90) as response:
        script = response.read().decode("utf-8")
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
    if platform == "linux":
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=src, text=True).strip()
        if revision != lock["chromiumCommit"]:
            raise RuntimeError(f"Chromium revision {revision} does not match engine-lock.json")
        return
    actual_cef = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=src / "cef", text=True).strip()
    if actual_cef != lock["cefCommit"]:
        raise RuntimeError(f"CEF revision {actual_cef} does not match engine-lock.json")


def series(root, env, command, *options):
    run([sys.executable, REPO / "engine/patches/series.py", command, "--platform", env.get("BAY_ENGINE_PLATFORM", "win"), *options], env=env)


def prepare(root, env, platform="win"):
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
    if platform == "linux":
        privacy = [sys.executable, REPO / "engine/patches/build/direct-privacy.py",
                   "--platform", platform, "--src", src, "--ungoogled", root / "ungoogled"]
        step("ungoogled", lambda: run([*privacy, "--phase", "patches"], env=env))
        step("domains", lambda: run([*privacy, "--phase", "domains"], env=env))
    else:
        step("chromium-compat", lambda: run([sys.executable, "tools/patcher.py"], cwd=src / "cef", env=env))
        step("ungoogled", lambda: run([sys.executable, REPO / "engine/patches/build/03-ungoogled.py"], env=env))
        step("domains", substitute)
    series(root, env, "capture-base", "--phase", "chromium")
    series(root, env, "apply", "--phase", "chromium")
    series(root, env, "check")
    generate_gn(root, env, platform)
    (root / "bay-engine-source.json").write_text(json.dumps(build_identity(platform), indent=2) + "\n")


def generate_gn(root, env, platform="win"):
    lock = platform_lock(platform)
    require_linux_sysroot(env, platform)
    src = pathlib.Path(env["CHROMIUM_SRC"])
    if platform == "linux":
        require_tools(("pkg-config", "ar", "tar", "xz"), env)
        linux_sysroot.install(root, src / "build/linux" / lock["sysroot"]["directory"], env, run)
    directory = src / lock["outputDirectory"]
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "args.gn").write_text("\n".join(f"{key} = {json.dumps(value)}"
                                                for key, value in gn_args(platform).items()) + "\n")
    run(["gn", "gen", lock["outputDirectory"]], cwd=src, env=env)
    if platform == "linux":
        require_linux_cfi(directory)


def require_linux_cfi(directory):
    """Check the generated browser target, since GN can ignore unsupported arguments."""
    target = directory / "obj/chrome/chrome_initial.ninja"
    if not target.is_file():
        raise RuntimeError(f"cannot verify Linux CFI: missing {target}")
    flags = {}
    for line in target.read_text().splitlines():
        key, _, value = line.strip().partition(" = ")
        if key in ("cflags", "cflags_cc", "ldflags"):
            flags[key] = set(value.split())
    compile_flags = flags.get("cflags", set()) | flags.get("cflags_cc", set())
    link_flags = flags.get("ldflags", set())
    linkers = sorted(flag for flag in link_flags if flag.startswith(("-fuse-ld=", "--ld-path=")))
    if linkers != ["-fuse-ld=lld"]:
        raise RuntimeError(f"Linux CFI requires LLD in {target}, got {linkers}")
    if (not {"-fsanitize=cfi-vcall", "-fvisibility=hidden", "-flto=thin"} <= compile_flags
            or not {"-fsanitize=cfi-vcall", "-flto=thin"} <= link_flags
            or "-fvisibility=default" in compile_flags
            or {"-fno-sanitize=cfi", "-fno-sanitize=cfi-vcall", "-fno-lto"} & (compile_flags | link_flags)):
        raise RuntimeError(f"Linux CFI requires virtual-call checks, hidden visibility and ThinLTO with LLD in {target}")
    profile = (directory.parents[1] / "chrome/build/linux.pgo.txt").read_text().strip()
    if (f"-fprofile-use=../../chrome/build/pgo_profiles/{profile}" not in compile_flags
            or "-Wl,--lto-O2" not in link_flags):
        raise RuntimeError(f"Linux requires pinned Chromium PGO and optimized ThinLTO in {target}")


SQLITE_WIN32_HELPERS = ("compact_heap", "mbcs_to_utf8", "mbcs_to_utf8_v2", "reset_heap", "set_directory",
                        "set_directory16", "set_directory8", "sleep", "unicode_to_utf8", "utf8_to_mbcs",
                        "utf8_to_mbcs_v2", "utf8_to_unicode", "write_debug")


def rust_library(platform):
    """(cargo package, profile, output directory, library file, Rust target) for the browser's one Rust archive."""
    package, profile, name = "bay-desktop-app", "app", "bay_desktop_app"
    target, library = {"win": ("x86_64-pc-windows-msvc", f"{name}.lib"),
                       "linux": ("x86_64-unknown-linux-gnu", f"lib{name}.a")}[platform]
    return package, profile, name, library, target


def contains_harness(path):
    # The static library can be hundreds of MB. Keep enough of each chunk to catch a split marker.
    marker = b"dev-eval.js"
    tail = b""
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            if marker in chunk or marker in tail + chunk[:len(marker) - 1]:
                return True
            tail = chunk[1 - len(marker):]
    return False


def build_rust(src, output_directory, env, platform):
    """Build bay-desktop-app, the GPUI app with bay-desktop's functions, where gpui/app/BUILD.gn links it."""
    package, profile, name, library, target = rust_library(platform)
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
        # GPUI's -sys crates (fontconfig, freetype) look their libraries up with pkg-config: find the sysroot's,
        # which Chrome links against, never the build machine's. freetype-sys would otherwise compile a second
        # FreeType beside Chromium's.
        cargo_env["PKG_CONFIG_SYSROOT_DIR"] = str(sysroot)
        cargo_env["PKG_CONFIG_LIBDIR"] = os.pathsep.join(
            str(sysroot / directory) for directory in
            ("usr/lib/x86_64-linux-gnu/pkgconfig", "usr/lib/pkgconfig", "usr/share/pkgconfig"))
    workspace = REPO
    # The dev harness is for local test and benchmark builds: BAY_HARNESS=1 asks for it, and no shipped build does.
    harness = cargo_env.get("BAY_HARNESS") == "1"
    features = ["--features", "bay-app/harness"] if harness else []
    run(["cargo", "rustc", "--locked", "--profile", profile, "--package", package, "--lib", *features,
         "--crate-type", "staticlib", "--target", target, "--", "--print", "native-static-libs"],
        cwd=workspace, env=cargo_env)
    destination = src / output_directory / name
    destination.mkdir(parents=True, exist_ok=True)
    cargo_target = pathlib.Path(cargo_env.get("CARGO_TARGET_DIR", workspace / "target"))
    if not cargo_target.is_absolute():
        cargo_target = workspace / cargo_target
    built = cargo_target / target / profile / library
    # The harness is named by its request file.
    if contains_harness(built) != harness:
        raise RuntimeError(f"{built} has no dev harness, which BAY_HARNESS=1 asked for" if harness
                           else f"{built} contains the dev harness (dev-eval.js)")
    shutil.copy2(built, destination / library)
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
    members = list(dict.fromkeys(line.split(":")[1] for line in listing.splitlines()
                                 if line.endswith(" rust_eh_personality")))
    # Each llvm-ar replacement rewrites the whole archive. Batch members within Windows' command line limit.
    for start in range(0, len(members), 100):
        batch = members[start:start + 100]
        try:
            run([tools["llvm-ar"], "x", library, *batch], cwd=directory, env=env)
            for member in batch:
                run([tools["llvm-objcopy"], "--redefine-sym", "rust_eh_personality=bay_adblock_rust_eh_personality",
                     member], cwd=directory, env=env)
            run([tools["llvm-ar"], "r", library, *batch], cwd=directory, env=env)
        finally:
            for member in batch:
                (directory / member).unlink(missing_ok=True)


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


def stage_rust(src, output_directory, env, platform):
    """Reuse only a finished, byte-identical Rust archive from this CI attempt's saved Ninja tree."""
    attempt = env.get("BAY_RUST_STAGE_KEY")
    if not attempt:
        build_rust(src, output_directory, env, platform)
        return

    # The runner's Cargo target directory disappears between stages. The linked archive and this stamp
    # live inside the saved tree. Preserve the archive's timestamp on a hit so Ninja can reuse its links.
    _, _, name, library, _ = rust_library(platform)
    directory = src / output_directory / name
    archive = directory / library
    stamp = directory / "bay-rust.sha256"
    key = f"{attempt} {source_digest(platform)} {env.get('BAY_HARNESS') == '1'}"
    if stamp.is_file() and archive.is_file() and stamp.read_bytes() == f"{key} {sha256(archive)}".encode():
        print(f"Reusing {library} from an earlier stage of this build", flush=True)
        return

    stamp.unlink(missing_ok=True)
    build_rust(src, output_directory, env, platform)
    stamp.write_bytes(f"{key} {sha256(archive)}".encode())


def build(root, env, targets, jobs, platform="win", ci_minutes=None):
    lock = platform_lock(platform)
    require_linux_integration(env, platform)
    if platform == "linux":
        require_tools(("git", "gn", "autoninja"), env)
    verify_checkout(root, platform)
    (root / "bay-engine-build.json").unlink(missing_ok=True)
    # A step added since prepare touches files the base lacks: record them before applying it (it keeps the rest).
    series(root, env, "capture-base", "--phase", "chromium")
    # A step changed since the saved tree was built neither applies nor reverses there.
    series(root, env, "refresh")
    series(root, env, "apply", "--phase", "chromium")
    series(root, env, "check")
    generate_gn(root, env, platform)
    src = pathlib.Path(env["CHROMIUM_SRC"])
    check_web_features(src, env)
    require_tools(("cargo",), env)
    stage_rust(src, lock["outputDirectory"], env, platform)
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
    if "chrome" in targets:
        (root / "bay-engine-build.json").write_text(json.dumps(build_identity(platform), indent=2) + "\n")
    return True


def archive(root, output, platform="win"):
    verify_checkout(root, platform)
    stamp = root / "bay-engine-build.json"
    if not stamp.exists() or json.loads(stamp.read_text()) != build_identity(platform):
        raise RuntimeError("engine sources changed since the last successful build; "
                           "run build before archiving")
    if platform == "linux":
        return archive_linux(root, output)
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
    identifier = artifact_id("win")
    manifest = {"schemaVersion": 1, "id": identifier, "lock": platform_lock("win"), "sourceDigest": source_digest("win")}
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


def archive_linux(root, output):
    """Package a completed Linux build, extracting symbols from copies of ELF files."""
    require_tools(("zstd", "objcopy", "strip", "readelf"), os.environ)
    binaries = root / "chromium_git/chromium/src" / platform_lock("linux")["outputDirectory"]
    require_linux_cfi(binaries)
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
    identity = build_identity("linux")
    identifier = artifact_id("linux")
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
    args = parser.parse_args()
    platform = args.platform
    if args.command == "pin":
        print(json.dumps({"id": artifact_id(platform), **platform_lock(platform)}, indent=2))
        return
    if sys.platform != {"win": "win32", "linux": "linux"}[platform]:
        parser.error(f"{platform} engine commands require a native {platform} host; pin works on any host")
    if platform == "linux" and host_platform.machine().lower() not in ("x86_64", "amd64"):
        parser.error("Linux engine commands require an x64 host; cross-compilation is not supported")
    if platform == "linux" and nixos_without_loader():
        parser.error("on NixOS, run engine commands inside nix-shell packaging/linux/nix/shell.nix (packaging/linux/nix)")
    if args.jobs is not None and args.jobs < 1:
        parser.error("--jobs must be positive")
    if args.ci_minutes is not None:
        if args.ci_minutes < 1:
            parser.error("--ci-minutes must be positive")
        GN_ARGS.update(CI_GN_ARGS)
    root = (args.root or default_root(platform)).resolve()
    env = environment(root, platform)
    with build_lock(root):
        check_root_platform(root, platform)
        (root / "logs").mkdir(parents=True, exist_ok=True)
        if args.command in ("download", "all"):
            download(root, env, platform)
        if args.command in ("prepare", "all"):
            prepare(root, env, platform)
        if args.command in ("build", "all"):
            if not build(root, env, args.target, args.jobs, platform, ci_minutes=args.ci_minutes):
                sys.exit(STOPPED_EXIT_CODE)
        if args.command in ("archive", "all"):
            archive(root, args.output, platform)


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, ValueError, subprocess.CalledProcessError, OSError) as error:
        sys.exit(str(error))
