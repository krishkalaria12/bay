"""Portable driver regression tests. Fixtures do not establish a Linux build."""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import random
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("bay_engine_driver", HERE / "engine.py")
engine = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(engine)

SYSROOT_REVISION = "f851add76bdae472fb6c94b4f920bc4a132d85ac607951391297f636af7e934e"
SYSROOT_URL = "https://commondatastorage.googleapis.com/chrome-linux-sysroot"
SYSROOT_METADATA = {
    "Sha256Sum": SYSROOT_REVISION,
    "SysrootDir": "debian_bullseye_amd64-sysroot",
    "Tarball": "debian_bullseye_amd64_sysroot.tar.xz",
    "URL": SYSROOT_URL,
}


def make_linux_sysroot(src, install="installer"):
    metadata = src / "build/linux/sysroot_scripts/sysroots.json"
    metadata.parent.mkdir(parents=True)
    metadata.write_text(json.dumps({"bullseye_amd64": SYSROOT_METADATA}))
    directory = src / "build/linux" / SYSROOT_METADATA["SysrootDir"]
    directory.mkdir()
    if install == "gcs":
        (directory / f".{SYSROOT_REVISION}_hash").write_text(SYSROOT_REVISION + "\n")
        (directory / f".{SYSROOT_REVISION}_is_first_class_gcs").write_text("1\n")
    else:
        (directory / ".stamp").write_text(f"{SYSROOT_URL}/{SYSROOT_REVISION}")
    return directory


def make_linux_browser_target(output):
    target = output / "obj/chrome/chrome_initial.ninja"
    target.parent.mkdir(parents=True, exist_ok=True)
    profile = output.parents[1] / "chrome/build/linux.pgo.txt"
    profile.parent.mkdir(parents=True, exist_ok=True)
    profile.write_text("fixture.profdata\n")
    target.write_text("cflags = -flto=thin -fsplit-lto-unit -fsanitize=cfi-vcall -fvisibility=hidden "
                      "-fprofile-use=../../chrome/build/pgo_profiles/fixture.profdata\n"
                      "cflags_cc = -std=c++23\n"
                      "build bay: link obj/chrome/chrome_initial/chrome_main.o\n"
                      "  ldflags = -flto=thin -fuse-ld=lld -fsanitize=cfi-vcall -Wl,--lto-O2\n")
    return target


# Windows has no SIGKILL; the POSIX build tests run there too, with the signal POSIX would send.
POSIX_SIGKILL = getattr(engine.signal, "SIGKILL", 9)

class PlatformTests(unittest.TestCase):
    def test_seeded_source_digest_matches_the_original_file_order_and_exclusions(self):
        seed = 0xBADC0DE
        rng = random.Random(seed)
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "REPO", Path(directory)):
            root = Path(directory)
            driver = root / "scripts/engine.py"
            for name in ("scripts/engine.py", "scripts/windows/engine.py", "scripts/windows/web-artifacts.py"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(name)
            directories = engine.SOURCE_DIRECTORIES
            for case in range(32):
                relative = rng.choice(directories) + "/" + rng.choice(("src/", "tests/", "target/", "__pycache__/")) + f"file-{case}.rs"
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(rng.randbytes(32))
                for platform in ("win", "linux"):
                    expected = hashlib.sha256(platform.encode() + b"\0gpui\0")
                    for folder in directories:
                        for candidate in sorted((root / folder).rglob("*")):
                            parts = candidate.relative_to(root / folder).parts
                            excluded = (folder == "crates" and "tests" in parts
                                        or "__pycache__" in candidate.parts or candidate.suffix == ".pyc")
                            if candidate.is_file() and not excluded:
                                expected.update(candidate.relative_to(root).as_posix().encode() + b"\0")
                                expected.update(bytes.fromhex(engine.sha256(candidate)))
                    for suffix in (driver, driver.parent / "windows/engine.py", driver.parent / "windows/web-artifacts.py"):
                        expected.update(bytes.fromhex(engine.sha256(suffix)))
                    with mock.patch.object(engine, "DRIVER_PATH", driver), self.subTest(seed=seed, case=case, platform=platform):
                        self.assertEqual(engine.source_digest(platform), expected.hexdigest())

    def test_engine_identity_tracks_shared_core_source_and_workspace_configuration(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "REPO", Path(directory)):
            workspace = Path(directory) / "Cargo.toml"
            source = workspace.parent / "crates/core/bay-core/src/lib.rs"
            source.parent.mkdir(parents=True)
            workspace.write_text('[workspace]\nresolver = "3"\n')
            source.write_text("pub fn value() -> u8 { 1 }\n")
            identities = {(platform,): engine.artifact_id(platform) for platform in ("win", "linux")}
            for changed in (source, workspace):
                with self.subTest(changed=changed):
                    changed.write_text(changed.read_text() + "\n// changed\n")
                    next_ids = {key: engine.artifact_id(*key) for key in identities}
                    for key, identifier in identities.items():
                        self.assertNotEqual(identifier, next_ids[key], key)
                    identities = next_ids

    def test_engine_identity_tracks_embedded_data_translations_and_shortcuts(self):
        inputs = (
            "crates/core/bay-core/data/emoji.json",
            "crates/core/bay-core/data/emoji_groups.json",
            "crates/core/bay-core/data/bangs.txt",
            "crates/core/bay-core/data/units.json",
            "crates/core/bay-core/strings/en.json",
            "packages/platform/src/desktop-shortcuts.json",
        )
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "REPO", Path(directory)):
            root = Path(directory)
            for relative in inputs:
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("initial", encoding="utf-8")
            identities = {platform: engine.artifact_id(platform) for platform in ("win", "linux")}
            for relative in inputs:
                with self.subTest(input=relative):
                    (root / relative).write_text("changed", encoding="utf-8")
                    next_ids = {platform: engine.artifact_id(platform) for platform in identities}
                    for platform, identifier in identities.items():
                        self.assertNotEqual(identifier, next_ids[platform], platform)
                    identities = next_ids

    def test_windows_entry_point_and_shared_cli_describe_same_pin(self):
        def pin(script, *args):
            return json.loads(subprocess.check_output([sys.executable, HERE / script, *args], text=True))
        windows = pin("windows/engine.py", "pin")
        self.assertEqual(windows, pin("engine.py", "--platform", "win", "pin"))
        linux = pin("engine.py", "pin", "--platform", "linux")
        self.assertIn("-windows-x64-", windows["id"])
        self.assertIn("-linux-x64-", linux["id"])
        self.assertIsNone(linux["minimumGlibc"])
        self.assertEqual(linux["sysroot"], engine.platform_lock("linux")["sysroot"])

    def test_linux_environment_has_no_windows_toolchain_and_uses_linux_gn_args(self):
        with mock.patch.dict(os.environ, {"DEPOT_TOOLS_WIN_TOOLCHAIN": "inherited"}):
            env = engine.environment(Path("/fixture"), "linux")
        self.assertNotIn("DEPOT_TOOLS_WIN_TOOLCHAIN", env)
        self.assertEqual(env["BAY_ENGINE_PLATFORM"], "linux")
        self.assertTrue(env["NN_SERIES_BASE"].endswith("series-base-linux"))
        for text in ('use_sysroot=true', 'use_vaapi=true', 'rtc_use_pipewire=true', 'chrome_pgo_phase=2',
                     'thin_lto_enable_optimizations=true'):
            self.assertIn(text, env["GN_DEFINES"])
        self.assertNotIn("enable_iterator_debugging", env["GN_DEFINES"])
        for platform in ("win", "linux"):
            self.assertNotIn("enable_cef", engine.gn_args(platform))
        self.assertNotIn("use_sysroot", engine.GN_ARGS)
        self.assertNotIn("target_sysroot", engine.gn_args("win"))
        self.assertFalse(engine.gn_args("win")["use_thin_lto"])
        self.assertNotIn("use_mold", engine.gn_args("win"))
        self.assertNotIn("is_cfi", engine.gn_args("win"))

    def test_default_roots_and_explicit_environment_override(self):
        home = HERE / "fixture-home"
        with mock.patch.dict(os.environ, {}, clear=True), mock.patch.object(Path, "home", return_value=home):
            self.assertEqual(engine.default_root(), Path("C:/bay-engine"))
            self.assertEqual(engine.default_root("linux"), home / "chromium-build")
        with mock.patch.dict(os.environ, {"BAY_ENGINE_ROOT": "custom-root"}):
            self.assertEqual(engine.default_root("linux"), Path("custom-root"))

    def test_host_guards_reject_cross_platform_and_arm_linux_before_mutation(self):
        for host, target, machine in (("darwin", "linux", "x86_64"), ("linux", "win", "x86_64"),
                                      ("win32", "linux", "AMD64"), ("linux", "linux", "aarch64")):
            with self.subTest(host=host, target=target, machine=machine), \
                 mock.patch.object(sys, "platform", host), \
                 mock.patch.object(sys, "argv", ["engine.py", "--platform", target, "build"]), \
                 mock.patch.object(engine.host_platform, "machine", return_value=machine), \
                 mock.patch.object(engine, "build_lock") as lock, contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    engine.main()
                lock.assert_not_called()

    def test_nixos_needs_the_build_shell_loader_before_mutation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.assertFalse(engine.nixos_without_loader(root))
            (root / "etc").mkdir()
            (root / "etc/NIXOS").write_text("")
            self.assertTrue(engine.nixos_without_loader(root))
            (root / "lib64").mkdir()
            (root / "lib64/ld-linux-x86-64.so.2").write_text("")
            self.assertFalse(engine.nixos_without_loader(root))
        with mock.patch.object(sys, "platform", "linux"), \
             mock.patch.object(sys, "argv", ["engine.py", "--platform", "linux", "build"]), \
             mock.patch.object(engine.host_platform, "machine", return_value="x86_64"), \
             mock.patch.object(engine, "nixos_without_loader", return_value=True), \
             mock.patch.object(engine, "build_lock") as lock, contextlib.redirect_stderr(io.StringIO()) as stderr:
            with self.assertRaises(SystemExit):
                engine.main()
            lock.assert_not_called()
        self.assertIn("packaging/linux/nix/shell.nix", stderr.getvalue())

    def test_root_refuses_other_platform_and_legacy_windows_state(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            engine.check_root_platform(root, "win")
            with self.assertRaisesRegex(RuntimeError, "another platform"):
                engine.check_root_platform(root, "linux")
            (root / ".bay-engine-platform").unlink()
            (root / "bay-prepare-state.json").write_text('["chromium-compat"]')
            with self.assertRaisesRegex(RuntimeError, "Windows preparation"):
                engine.check_root_platform(root, "linux")
            self.assertFalse((root / ".bay-engine-platform").exists())


class LinuxPreflightTests(unittest.TestCase):
    def make_series(self, repo):
        patches = repo / "engine/patches"
        patches.mkdir(parents=True)
        shutil.copy2(engine.REPO / "engine/patches/series.py", patches / "series.py")
        names = ("chromium-bay-layer-linux.patch", "chromium-bay-branding-linux.patch")
        for name in names:
            (patches / name).write_text("diff --git a/chrome/BUILD.gn b/chrome/BUILD.gn\n"
                                        "--- a/chrome/BUILD.gn\n+++ b/chrome/BUILD.gn\n"
                                        "@@ -1 +1 @@\n-old\n+new\n")
        (patches / "series").write_text("".join(f"chromium linux {name}\n" for name in names))
        return patches, names

    def test_selected_linux_integration_patches_pass_read_only_preflight(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "run") as run:
            root = Path(directory)
            self.make_series(root / "repo")
            env = engine.environment(root, "linux")
            make_linux_sysroot(Path(env["CHROMIUM_SRC"]))
            with mock.patch.object(engine, "REPO", root / "repo"):
                engine.require_linux_integration(env, "linux")
            run.assert_not_called()

    def test_missing_or_wrongly_routed_patch_stops_prepare_and_build_before_mutation(self):
        for action in ("prepare", "build"):
            for patch in (0, 1):
                for failure in ("route", "missing", "empty"):
                    with self.subTest(action=action, patch=patch, failure=failure), \
                         tempfile.TemporaryDirectory() as directory, \
                         mock.patch.object(engine, "run") as run, \
                         mock.patch.object(engine, "verify_checkout") as verify:
                        root = Path(directory)
                        patches, names = self.make_series(root / "repo")
                        if failure == "route":
                            (patches / "series").write_text("".join(
                                f"chromium {'win' if i == patch else 'linux'} {name}\n"
                                for i, name in enumerate(names)))
                        elif failure == "missing":
                            (patches / names[patch]).unlink()
                        else:
                            (patches / names[patch]).write_text("# unfinished patch\n")
                        env = engine.environment(root, "linux")
                        make_linux_sysroot(Path(env["CHROMIUM_SRC"]))
                        message = {"route": "series must route", "missing": "no such patch", "empty": "no target files"}[failure]
                        with mock.patch.object(engine, "REPO", root / "repo"):
                            with self.assertRaisesRegex(RuntimeError, message):
                                if action == "prepare":
                                    engine.prepare(root, env, "linux")
                                else:
                                    engine.build(root, env, [], None, "linux")
                        run.assert_not_called()
                        verify.assert_not_called()
                        self.assertFalse((root / "bay-prepare-state-linux.json").exists())
                        self.assertFalse((root / "bay-engine-build.json").exists())

    def test_sysroot_requires_exact_directory_and_install_stamp(self):
        for failure in (None, "missing", "other-release", "other-arch", "not-directory",
                        "no-stamp", "empty-stamp", "wrong-revision", "wrong-url", "newline"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as directory:
                env = engine.environment(Path(directory), "linux")
                sysroot = make_linux_sysroot(Path(env["CHROMIUM_SRC"]))
                stamp = sysroot / ".stamp"
                if failure in ("missing", "other-release", "other-arch", "not-directory"):
                    shutil.rmtree(sysroot)
                    if failure == "other-release":
                        (sysroot.parent / "debian_bookworm_amd64-sysroot").mkdir()
                    elif failure == "other-arch":
                        (sysroot.parent / "debian_bullseye_arm64-sysroot").mkdir()
                    elif failure == "not-directory":
                        sysroot.touch()
                elif failure == "no-stamp":
                    stamp.unlink()
                elif failure == "empty-stamp":
                    stamp.write_text("")
                elif failure == "wrong-revision":
                    stamp.write_text(f"{SYSROOT_URL}/{'0' * 64}")
                elif failure == "wrong-url":
                    stamp.write_text(f"https://other.example/{SYSROOT_REVISION}")
                elif failure == "newline":
                    stamp.write_text(f"{SYSROOT_URL}/{SYSROOT_REVISION}\n")
                if failure is None:
                    engine.require_linux_sysroot(env, "linux")
                else:
                    with self.assertRaisesRegex(RuntimeError, "sysroot"):
                        engine.require_linux_sysroot(env, "linux")

    def test_sysroot_metadata_must_match_pin(self):
        invalid = [None, "invalid-json", {}, [], {"bullseye_amd64": None}]
        for key in SYSROOT_METADATA:
            invalid.append({"bullseye_amd64": {**SYSROOT_METADATA, key: "unexpected"}})
        for metadata in invalid:
            with self.subTest(metadata=metadata), tempfile.TemporaryDirectory() as directory:
                env = engine.environment(Path(directory), "linux")
                src = Path(env["CHROMIUM_SRC"])
                make_linux_sysroot(src)
                path = src / "build/linux/sysroot_scripts/sysroots.json"
                if metadata is None:
                    path.unlink()
                else:
                    path.write_text(metadata if isinstance(metadata, str) else json.dumps(metadata))
                with self.assertRaisesRegex(RuntimeError, "sysroot metadata"):
                    engine.require_linux_sysroot(env, "linux")

    def test_first_class_gcs_requires_exact_receipt_pair_and_overrides_stale_stamp(self):
        for failure in (None, "no-hash", "no-marker", "wrong-hash", "empty-hash", "no-hash-newline",
                        "wrong-marker", "empty-marker", "no-marker-newline", "other-revision",
                        "other-revision-with-valid-stamp", "wrong-hash-with-valid-stamp"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as directory:
                env = engine.environment(Path(directory), "linux")
                sysroot = make_linux_sysroot(Path(env["CHROMIUM_SRC"]), "gcs")
                receipt = sysroot / f".{SYSROOT_REVISION}_hash"
                marker = sysroot / f".{SYSROOT_REVISION}_is_first_class_gcs"
                if failure is None:
                    # A complete gclient install supersedes an older installer stamp.
                    (sysroot / ".stamp").write_text("stale installer URL")
                    engine.require_linux_sysroot(env, "linux")
                    (sysroot / ".stamp").unlink()
                    engine.require_linux_sysroot(env, "linux")
                    continue
                if failure == "no-hash":
                    receipt.unlink()
                elif failure == "no-marker":
                    marker.unlink()
                elif failure in ("wrong-hash", "wrong-hash-with-valid-stamp"):
                    receipt.write_text("0" * 64 + "\n")
                elif failure == "empty-hash":
                    receipt.write_text("")
                elif failure == "no-hash-newline":
                    receipt.write_text(SYSROOT_REVISION)
                elif failure == "wrong-marker":
                    marker.write_text("0\n")
                elif failure == "empty-marker":
                    marker.write_text("")
                elif failure == "no-marker-newline":
                    marker.write_text("1")
                elif failure.startswith("other-revision"):
                    receipt.rename(sysroot / f".{('0' * 64)}_hash")
                    marker.rename(sysroot / f".{('0' * 64)}_is_first_class_gcs")
                if failure.endswith("with-valid-stamp"):
                    (sysroot / ".stamp").write_text(f"{SYSROOT_URL}/{SYSROOT_REVISION}")
                with self.assertRaisesRegex(RuntimeError, "sysroot GCS receipts"):
                    engine.require_linux_sysroot(env, "linux")

    def test_windows_does_not_inspect_linux_integration_or_sysroot(self):
        with mock.patch.object(engine.subprocess, "check_output") as check, \
             mock.patch.object(Path, "read_text") as read:
            engine.require_linux_integration({}, "win")
            engine.require_linux_sysroot({}, "win")
            check.assert_not_called()
            read.assert_not_called()


class BuildTests(unittest.TestCase):
    def test_download_resumes_direct_checkout(self):
        for platform, resumed in (("linux", False), ("linux", True), ("win", False), ("win", True)):
            with self.subTest(platform=platform, resumed=resumed), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine, "clone_pin"), mock.patch.object(engine, "require_tools"), \
                 mock.patch.object(engine, "verify_checkout") as verify, mock.patch.object(engine, "run") as run:
                root = Path(directory)
                chromium = root / "chromium_git/chromium"
                if resumed:
                    (chromium / "src/.git").mkdir(parents=True)
                engine.download(root, engine.environment(root, platform), platform)
                commands = [call.args[0] for call in run.call_args_list]
                # DEPOT_TOOLS_UPDATE=0 skips depot_tools' own bootstrap, so gclient needs this first.
                bootstrap = (["ensure_bootstrap"] if platform == "linux" else
                             ["cipd_bin_setup.bat", "bootstrap/win_tools.bat"])
                self.assertEqual(commands[:len(bootstrap)], [[root / "depot_tools" / name] for name in bootstrap])
                self.assertEqual(commands[-1], ["gclient", "sync", "--no-history", "--jobs=1"])
                self.assertIn(f"'checkout_pgo_profiles': {platform == 'linux'}", (chromium / ".gclient").read_text())
                lock = engine.platform_lock(platform)
                self.assertEqual([cmd[-1] for cmd in commands if cmd[:2] == ["git", "fetch"]],
                                 [] if resumed else ["refs/tags/" + lock["chromium"]])
                self.assertEqual(verify.call_args_list, [mock.call(root, platform)] * 2)

    def test_checks_revision_even_for_matching_version(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            version = root / "chromium_git/chromium/src/chrome/VERSION"
            version.parent.mkdir(parents=True)
            lock = engine.platform_lock("linux")
            version.write_text("MAJOR={}\nMINOR={}\nBUILD={}\nPATCH={}\n".format(*lock["chromium"].split(".")))
            with mock.patch.object(subprocess, "check_output", return_value=lock["chromiumCommit"]):
                engine.verify_checkout(root, "linux")
            with mock.patch.object(subprocess, "check_output", return_value="0" * 40):
                with self.assertRaisesRegex(RuntimeError, "Chromium revision"):
                    engine.verify_checkout(root, "linux")

    def test_a_gpui_build_links_one_rust_archive_built_with_the_app_profile(self):
        for platform, target, library in (("win", "x86_64-pc-windows-msvc", "bay_desktop_app.lib"),
                                          ("linux", "x86_64-unknown-linux-gnu", "libbay_desktop_app.a")):
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine, "REPO", Path(directory) / "repo"), \
                 mock.patch.object(engine, "rename_personality") as rename, \
                 mock.patch.object(engine, "run") as run:
                built = Path(directory) / "cargo-cache" / target / "app" / library
                built.parent.mkdir(parents=True)
                built.write_text("library")
                src = Path(directory) / "src"
                env = {"PATH": "x", "CARGO_TARGET_DIR": str(Path(directory) / "cargo-cache")}
                engine.build_rust(src, "out/Release", env, platform)
                command = run.call_args.args[0]
                self.assertEqual(command[command.index("--package") + 1], "bay-desktop-app")
                self.assertEqual(command[command.index("--profile") + 1], "app")
                self.assertNotIn("--release", command)
                self.assertNotIn("--features", command)
                self.assertIn("--locked", command)
                self.assertEqual(command[-3:], ["--", "--print", "native-static-libs"])
                cargo_env = run.call_args.kwargs["env"]
                # Chrome's static C runtime and SQLite renames on Windows; Chromium's clang and sysroot on Linux.
                self.assertEqual("RUSTFLAGS" in cargo_env, platform == "win")
                if platform == "linux":
                    sysroot = src / "build/linux" / engine.platform_lock("linux")["sysroot"]["directory"]
                    self.assertEqual(cargo_env["CC_x86_64_unknown_linux_gnu"],
                                     str(src / "third_party/llvm-build/Release+Asserts/bin/clang"))
                    self.assertIn(f"--sysroot={sysroot}", cargo_env["CFLAGS_x86_64_unknown_linux_gnu"])
                    self.assertEqual(cargo_env["PKG_CONFIG_SYSROOT_DIR"], str(sysroot))
                    self.assertTrue(cargo_env["PKG_CONFIG_LIBDIR"].startswith(str(sysroot)))
                else:
                    self.assertFalse(any(key.startswith("CC_") for key in cargo_env))
                    self.assertIn("-Dsqlite3_win32_sleep=bay_sqlite3_win32_sleep", cargo_env["LIBSQLITE3_FLAGS"])
                    self.assertNotIn("PKG_CONFIG_SYSROOT_DIR", cargo_env)
                self.assertEqual((src / "out/Release/bay_desktop_app" / library).read_text(), "library")
                rename.assert_called_once_with(src, src / "out/Release/bay_desktop_app", library, env)

    def test_the_dev_harness_is_built_only_when_asked_for(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(engine, "REPO", Path(directory) / "repo"), \
             mock.patch.object(engine, "rename_personality"), \
             mock.patch.object(engine, "run") as run:
            built = Path(directory) / "x86_64-unknown-linux-gnu/app/libbay_desktop_app.a"
            built.parent.mkdir(parents=True)
            env = {"PATH": "x", "CARGO_TARGET_DIR": directory}
            # Split the marker across the archive scanner's chunk boundary.
            built.write_bytes(b"\0" * (1024 * 1024 - 4) + b"dev-eval.js\0")
            with self.assertRaisesRegex(RuntimeError, "contains the dev harness"):
                engine.build_rust(Path(directory) / "src", "out/Release", env, "linux")
            engine.build_rust(Path(directory) / "src", "out/Release", {**env, "BAY_HARNESS": "1"}, "linux")
            command = run.call_args.args[0]
            self.assertEqual(command[command.index("--features") + 1], "bay-app/harness")
            built.write_bytes(b"library")
            with self.assertRaisesRegex(RuntimeError, "no dev harness"):
                engine.build_rust(Path(directory) / "src", "out/Release", {**env, "BAY_HARNESS": "1"}, "linux")

    def test_the_engine_is_the_gpui_artifact(self):
        for platform in ("win", "linux"):
            with self.subTest(platform=platform):
                self.assertIn("-x64-gpui-", engine.artifact_id(platform))
                self.assertEqual(engine.platform_lock(platform)["runtime"], "chrome-gpui")

    def test_the_personality_is_renamed_only_in_the_members_that_define_or_use_it(self):
        tools = {name: name for name in engine.LLVM_TOOLS}
        defines, uses = "bay_adblock-1.bay_adblock.2-cgu.0.rcgu.o", "compiler_builtins-3.compiler_builtins.4-cgu.034.rcgu.o"
        # A Windows staticlib also holds raw-dylib import members, which llvm-objcopy can't read.
        listing = ("bay_desktop.lib:kernel32.dll: 00000000 T __imp_GetLastError\n"
                   f"bay_desktop.lib:{defines}: 00000000 T bay_blocker_new\n"
                   f"bay_desktop.lib:{defines}: 00000010 T rust_eh_personality\n"
                   f"bay_desktop.lib:{uses}:                  U rust_eh_personality\n"
                   "bay_desktop.lib:other.o: 00000000 T rust_eh_personality_helper\n")
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(engine, "llvm_tools", return_value=tools), \
             mock.patch.object(engine.subprocess, "run",
                               return_value=subprocess.CompletedProcess([], 0, stdout=listing)) as nm, \
             mock.patch.object(engine, "run") as run:
            directory = Path(directory)
            for member in (defines, uses):
                (directory / member).write_text("extracted")
            engine.rename_personality(Path("src"), directory, "bay_desktop.lib", {})
            self.assertEqual(nm.call_args.args[0], ["llvm-nm", "-A", "bay_desktop.lib"])
            self.assertEqual([call.args[0] for call in run.call_args_list], [
                ["llvm-ar", "x", "bay_desktop.lib", defines, uses],
                ["llvm-objcopy", "--redefine-sym", "rust_eh_personality=bay_adblock_rust_eh_personality", defines],
                ["llvm-objcopy", "--redefine-sym", "rust_eh_personality=bay_adblock_rust_eh_personality", uses],
                ["llvm-ar", "r", "bay_desktop.lib", defines, uses],
            ])
            self.assertTrue(all(call.kwargs["cwd"] == directory for call in run.call_args_list))
            self.assertFalse((directory / defines).exists() or (directory / uses).exists())

    def test_llvm_tools_prefer_chromium_and_fall_back_to_rust_llvm_tools(self):
        suffix = ".exe" if os.name == "nt" else ""  # Windows' which() finds only PATHEXT extensions.

        def install(directory, names=engine.LLVM_TOOLS):
            directory.mkdir(parents=True, exist_ok=True)
            for name in names:
                (directory / (name + suffix)).write_text("")
                (directory / (name + suffix)).chmod(0o755)
            return {name: os.path.normcase(directory / (name + suffix)) for name in engine.LLVM_TOOLS}

        def found(tools):
            return {name: os.path.normcase(path) for name, path in tools.items()}

        with tempfile.TemporaryDirectory() as directory:
            src, sysroot = Path(directory) / "src", Path(directory) / "rust"
            chromium = src / "third_party/llvm-build/Release+Asserts/bin"
            printed = subprocess.CompletedProcess([], 0, stdout=f"{sysroot}\n")
            with mock.patch.object(engine.subprocess, "run", return_value=printed) as rustc:
                with self.assertRaisesRegex(RuntimeError, "llvm-tools"):
                    engine.llvm_tools(src, {})
                self.assertEqual(rustc.call_args.args[0], ["rustc", "--print", "sysroot"])
                rust = install(sysroot / "lib/rustlib/x86_64-pc-windows-msvc/bin")
                # Chromium's Windows toolchain has none of the three, and an incomplete set is skipped.
                install(chromium, ["llvm-objcopy"])
                self.assertEqual(found(engine.llvm_tools(src, {})), rust)
                chromium_tools = install(chromium)
                self.assertEqual(found(engine.llvm_tools(src, {})), chromium_tools)

    def test_download_refuses_prepared_tree_before_sync_or_cloning(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "run") as run, \
             mock.patch.object(engine, "clone_pin") as clone, mock.patch.object(engine, "require_tools"):
            root = Path(directory)
            (root / "bay-prepare-state-linux.json").write_text('["ungoogled"]')
            with self.assertRaisesRegex(RuntimeError, "prepared tree"):
                engine.download(root, engine.environment(root, "linux"), "linux")
            run.assert_not_called()
            clone.assert_not_called()

    def test_cli_dispatches_linux_build_options(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(sys, "platform", "linux"), \
             mock.patch.object(engine.host_platform, "machine", return_value="x86_64"), \
             mock.patch.object(sys, "argv", ["engine.py", "--platform", "linux", "build", "--root", directory,
                                            "--jobs", "2", "--target", "chrome_sandbox"]), \
             mock.patch.object(engine, "build") as build:
            engine.main()
            root, env, targets, jobs, platform = build.call_args.args
            self.assertEqual(root, Path(directory).resolve())
            self.assertEqual(env["BAY_ENGINE_PLATFORM"], "linux")
            self.assertEqual((targets, jobs, platform), (["chrome_sandbox"], 2, "linux"))

    def test_cli_exits_as_stopped_when_a_timed_build_runs_out_of_time(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(sys, "platform", "win32"), \
             mock.patch.object(sys, "argv", ["engine.py", "build", "--root", directory, "--ci-minutes", "5"]), \
             mock.patch.dict(engine.GN_ARGS), mock.patch.object(engine, "environment", return_value={}), \
             mock.patch.object(engine, "build", return_value=False) as build, \
             self.assertRaises(SystemExit) as stopped:
            engine.main()
        self.assertEqual(stopped.exception.code, engine.STOPPED_EXIT_CODE)
        self.assertEqual(build.call_args.kwargs, {"ci_minutes": 5})
        self.assertEqual(engine.GN_ARGS["symbol_level"], 1)

    def test_cli_times_a_linux_ci_build_with_ci_arguments(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(sys, "platform", "linux"), \
             mock.patch.object(engine.host_platform, "machine", return_value="x86_64"), \
             mock.patch.object(engine, "nixos_without_loader", return_value=False), \
             mock.patch.object(sys, "argv", ["engine.py", "--platform", "linux", "build", "--root", directory,
                                            "--ci-minutes", "5"]), \
             mock.patch.dict(engine.GN_ARGS), mock.patch.object(engine, "environment", return_value={}), \
             mock.patch.object(engine, "build", return_value=False) as build:
            with self.assertRaises(SystemExit) as stopped:
                engine.main()
            args = engine.gn_args("linux")
            self.assertEqual(args["symbol_level"], 0)
            self.assertFalse(args["use_siso"])
            self.assertTrue(args["is_cfi"])
            self.assertTrue(args["use_thin_lto"])
        self.assertEqual(stopped.exception.code, engine.STOPPED_EXIT_CODE)
        self.assertEqual(build.call_args.args[4], "linux")
        self.assertEqual(build.call_args.kwargs, {"ci_minutes": 5})

    def posix_run_until(self, wait):
        process = mock.Mock(pid=4321)
        process.wait.side_effect = wait
        with mock.patch.object(engine.sys, "platform", "linux"), \
             mock.patch.object(engine.subprocess, "Popen", return_value=process) as popen, \
             mock.patch.object(engine.os, "killpg", create=True) as killpg, \
             mock.patch.object(engine.signal, "SIGKILL", POSIX_SIGKILL, create=True):
            return engine.run_until(["autoninja"], None, {"PATH": ""}, 5), popen, killpg

    def test_posix_timed_build_runs_in_its_own_session_and_interrupts_the_group(self):
        finished, popen, killpg = self.posix_run_until([0])
        self.assertIs(finished, True)
        self.assertIs(popen.call_args.kwargs["start_new_session"], True)
        killpg.assert_not_called()
        timeout = subprocess.TimeoutExpired("autoninja", 300)
        finished, _, killpg = self.posix_run_until([timeout, 0])
        self.assertIs(finished, False)
        self.assertEqual(killpg.call_args_list, [mock.call(4321, engine.signal.SIGINT)])
        finished, _, killpg = self.posix_run_until([timeout, timeout, 0])
        self.assertIs(finished, False)
        self.assertEqual(killpg.call_args_list, [mock.call(4321, engine.signal.SIGINT),
                                                 mock.call(4321, POSIX_SIGKILL)])
        with self.assertRaises(subprocess.CalledProcessError):
            self.posix_run_until([1])

    def test_restored_stages_only_reuse_the_same_verified_rust_build(self):
        for platform in ("win", "linux"):
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine, "source_digest", return_value="sources") as digest, \
                 mock.patch.object(engine, "build_rust") as compile_rust:
                src = Path(directory)
                _, _, name, library, _ = engine.rust_library(platform)
                archive = src / "out" / name / library
                archive.parent.mkdir(parents=True)
                env = {"BAY_RUST_STAGE_KEY": "run-1-commit"}
                compile_rust.side_effect = lambda *_: archive.write_bytes(b"linked")
                def stage():
                    engine.stage_rust(src, "out", env, platform)

                stage()
                stage()
                self.assertEqual(compile_rust.call_count, 1)
                archive.write_bytes(b"broken")
                stage()
                archive.unlink()
                stage()
                env["BAY_HARNESS"] = "1"
                stage()
                env["BAY_RUST_STAGE_KEY"] = "run-2-commit"
                stage()
                digest.return_value = "other sources"
                stage()
                self.assertEqual(compile_rust.call_count, 6)
                stage()
                self.assertEqual(compile_rust.call_count, 6)
                env.clear()
                stage()
                stage()
                self.assertEqual(compile_rust.call_count, 8)

    def test_failed_rust_build_cannot_leave_a_reusable_stamp(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "source_digest", return_value="src"), \
             mock.patch.object(engine, "build_rust") as compile_rust:
            src = Path(directory)
            archive = src / "out/bay_desktop_app/bay_desktop_app.lib"
            archive.parent.mkdir(parents=True)
            archive.write_bytes(b"archive")
            env = {"BAY_RUST_STAGE_KEY": "first"}
            engine.stage_rust(src, "out", env, "win")
            compile_rust.side_effect = RuntimeError("compile failed")
            with self.assertRaisesRegex(RuntimeError, "compile failed"):
                engine.stage_rust(src, "out", {"BAY_RUST_STAGE_KEY": "second"}, "win")
            with self.assertRaisesRegex(RuntimeError, "compile failed"):
                engine.stage_rust(src, "out", env, "win")

    def test_timed_build_uses_fail_fast_ninja_and_writes_no_stamp_when_paused(self):
        # Adding the budget to this tick and subtracting it again rounds above five minutes.
        for elapsed, remaining in ((0, 5), (30, 4.5), (300, None)):
            with self.subTest(elapsed=elapsed), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine.time, "monotonic", side_effect=[212.18, 212.18 + elapsed]), \
                 mock.patch.object(engine, "verify_checkout"), mock.patch.object(engine, "series"), \
                 mock.patch.object(engine, "generate_gn"), mock.patch.object(engine, "require_tools"), \
                 mock.patch.object(engine, "build_rust"), mock.patch.object(engine, "check_web_features"), \
                 mock.patch.object(engine, "compile_changes_first", return_value=True) as first, \
                 mock.patch.object(engine, "run_until", return_value=False) as run_until:
                root = Path(directory)
                self.assertIs(engine.build(root, engine.environment(root), [], 4, ci_minutes=5), False)
                self.assertEqual(first.call_args.args[1:4], (engine.LOCK["outputDirectory"], ["chrome"], 4))
                self.assertEqual(first.call_args.args[5], 5)
                if remaining is None:
                    run_until.assert_not_called()
                else:
                    self.assertEqual(run_until.call_args.args[0], ["autoninja", "-C", engine.LOCK["outputDirectory"], "-j", "4", "chrome"])
                    self.assertEqual(run_until.call_args.args[3], remaining)
                self.assertFalse((root / "bay-engine-build.json").exists())

    def test_timed_build_stops_before_the_full_build_when_changes_fail_or_use_the_time(self):
        for outcome in (subprocess.CalledProcessError(1, ["ninja"]), False):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine, "verify_checkout"), mock.patch.object(engine, "series"), \
                 mock.patch.object(engine, "generate_gn"), mock.patch.object(engine, "require_tools"), \
                 mock.patch.object(engine, "build_rust"), mock.patch.object(engine, "check_web_features"), \
                 mock.patch.object(engine, "compile_changes_first", side_effect=[outcome]), \
                 mock.patch.object(engine, "run_until") as run_until:
                root = Path(directory)
                if outcome is False:
                    self.assertIs(engine.build(root, engine.environment(root), [], 4, ci_minutes=5), False)
                else:
                    with self.assertRaises(subprocess.CalledProcessError):
                        engine.build(root, engine.environment(root), [], 4, ci_minutes=5)
                run_until.assert_not_called()
                self.assertFalse((root / "bay-engine-build.json").exists())

    def test_changes_first_compiles_every_object_from_bay_and_patched_sources_and_keeps_going(self):
        out = "out/Release_GN_x64"
        series = "step-a:\n  chrome/browser/ui/browser.cc\n  chrome/browser/ui/browser.h\nlayer:\n  chrome/browser/bay/\n"
        objects = {"../../chrome/browser/ui/browser.cc": "obj/chrome/browser/ui/ui/browser.obj",
                   "../../chrome/browser/bay/nn_engine.cc": "obj/chrome/browser/bay/bay/nn_engine.obj",
                   "../../chrome/browser/bay/data/vendor/q r.cpp": "obj/chrome/browser/bay/data/x/q r.obj",
                   "../../chrome/browser/ui/other.cc": "obj/chrome/browser/ui/ui/other.obj"}
        inputs = [*objects, *objects.values(), "../../chrome/browser/ui/browser.h"]
        queries = []

        def fake_run(command, **kwargs):
            command = [str(part) for part in command]
            if "series.py" in command[1]:
                self.assertEqual(command[2:], ["files", "--platform", "win"])
                return subprocess.CompletedProcess(command, 0, series)
            self.assertEqual(command[1:4], ["-C", out, "-t"])
            if command[4] == "inputs":
                self.assertEqual(command[5:], ["chrome"])
                return subprocess.CompletedProcess(command, 0, "\n".join(inputs) + "\n")
            self.assertEqual(command[4], "query")
            queries.append(command[5:])
            # Objects outside the targets' inputs, such as another toolchain's, are left out.
            answer = "".join(f"{source}:\n  outputs:\n    {objects[source]}\n    host/{objects[source]}\n"
                             for source in command[5:])
            return subprocess.CompletedProcess(command, 0, answer)

        with tempfile.TemporaryDirectory() as directory:
            src = Path(directory)
            (src / out).mkdir(parents=True)
            with mock.patch.object(engine.shutil, "which", return_value="ninja") as which, \
                 mock.patch.object(engine.subprocess, "run", side_effect=fake_run), \
                 mock.patch.object(engine, "run_until", return_value=True) as run_until:
                self.assertIs(engine.compile_changes_first(src, out, ["chrome"], 4, {}, 30), True)
            self.assertEqual(which.call_args.kwargs, {"path": str(src / "third_party/ninja")})
            # Headers and unpatched sources are never queried.
            self.assertEqual(queries, [["../../chrome/browser/bay/data/vendor/q r.cpp",
                                        "../../chrome/browser/bay/nn_engine.cc",
                                        "../../chrome/browser/ui/browser.cc"]])
            self.assertEqual(run_until.call_args.args,
                             (["ninja", "-C", out, "-f", "bay_changes.ninja", "-k", "0", "-j", "4", "bay_changes"],
                              src, {}, 30))
            self.assertEqual((src / out / "bay_changes.ninja").read_text(),
                             "include build.ninja\nbuild bay_changes: phony obj/chrome/browser/bay/bay/nn_engine.obj "
                             "obj/chrome/browser/bay/data/x/q$ r.obj obj/chrome/browser/ui/ui/browser.obj\n")

    def test_compile_error_is_not_reported_as_a_resumable_pause(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(engine, "verify_checkout"), mock.patch.object(engine, "series"), \
             mock.patch.object(engine, "generate_gn"), mock.patch.object(engine, "require_tools"), \
             mock.patch.object(engine, "build_rust"), mock.patch.object(engine, "check_web_features"), \
             mock.patch.object(engine, "compile_changes_first", return_value=True), \
             mock.patch.object(engine, "run_until", side_effect=subprocess.CalledProcessError(1, ["autoninja"])):
            root = Path(directory)
            with self.assertRaises(subprocess.CalledProcessError):
                engine.build(root, engine.environment(root), [], 4, ci_minutes=5)
            self.assertFalse((root / "bay-engine-build.json").exists())

    def test_prepare_preserves_patch_order_and_records_separate_state(self):
        for platform, state, other in (("linux", "bay-prepare-state-linux.json", "bay-prepare-state.json"),
                                       ("win", "bay-prepare-state.json", "bay-prepare-state-linux.json")):
            with self.subTest(platform=platform):
                self.check_prepare(platform, state, other)

    def check_prepare(self, platform, state, other):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(engine, "require_linux_integration"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "source_digest", return_value="digest"):
            root = Path(directory)
            events = mock.Mock()
            with mock.patch.object(engine, "run", events.run), \
                 mock.patch.object(engine, "series", events.series), \
                 mock.patch.object(engine, "generate_gn", events.gn):
                env = engine.environment(root, platform)
                engine.prepare(root, env, platform)
            calls = events.mock_calls
            for call, phase in zip(calls[:2], ("patches", "domains")):
                self.assertEqual(call.args[0][1], engine.REPO / "engine/patches/build/desktop-privacy.py")
                self.assertEqual(call.args[0][2:6], ["--platform", platform, "--src", Path(env["CHROMIUM_SRC"])])
                self.assertEqual(call.args[0][-2:], ["--phase", phase])
            self.assertEqual(calls[2], mock.call.series(root, env, "capture-base", "--phase", "chromium"))
            self.assertEqual(calls[3], mock.call.series(root, env, "apply", "--phase", "chromium"))
            self.assertEqual(calls[4], mock.call.series(root, env, "check"))
            self.assertEqual(calls[5], mock.call.gn(root, env, platform))
            self.assertFalse((root / other).exists())
            self.assertEqual(json.loads((root / state).read_text()), ["ungoogled", "domains"])
            with mock.patch.object(engine, "run") as run, mock.patch.object(engine, "series"), \
                 mock.patch.object(engine, "generate_gn"):
                engine.prepare(root, env, platform)
                run.assert_not_called()

    def test_prepare_rejects_invalid_series_before_gn_and_source_stamp(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "generate_gn") as gn:
            root = Path(directory)
            (root / "bay-prepare-state.json").write_text(json.dumps(
                ["ungoogled", "domains"]))

            def invalid_series(_root, _env, command, *options):
                if command == "check":
                    raise subprocess.CalledProcessError(1, ["series.py", "check"])

            with mock.patch.object(engine, "series", side_effect=invalid_series):
                with self.assertRaises(subprocess.CalledProcessError):
                    engine.prepare(root, engine.environment(root))
            gn.assert_not_called()
            self.assertFalse((root / "bay-engine-source.json").exists())

    def test_linux_prepare_refuses_missing_integration_before_any_patching(self):
        with tempfile.TemporaryDirectory() as directory, \
             mock.patch.object(engine.subprocess, "check_output", return_value="chromium shared.patch:\n"), \
             mock.patch.object(engine, "run") as run, mock.patch.object(engine, "verify_checkout") as verify:
            root = Path(directory)
            with self.assertRaisesRegex(RuntimeError, "integration is incomplete"):
                engine.prepare(root, engine.environment(root, "linux"), "linux")
            run.assert_not_called()
            verify.assert_not_called()
            self.assertFalse((root / "bay-prepare-state-linux.json").exists())

    def test_linux_sysroot_and_tools_are_required(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = engine.environment(root, "linux")
            with self.assertRaisesRegex(RuntimeError, "sysroot"):
                engine.generate_gn(root, env, "linux")
            self.assertFalse((Path(env["CHROMIUM_SRC"]) / "out").exists())
            with mock.patch.object(engine.shutil, "which", return_value=None):
                with self.assertRaisesRegex(RuntimeError, "missing required tool: gn"):
                    engine.require_tools(("gn",), env)

    def test_gn_generation_uses_selected_platform(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "run") as run, \
             mock.patch.object(engine.linux_sysroot, "install"), mock.patch.object(engine, "require_tools"):
            root = Path(directory)
            env = engine.environment(root, "linux")
            src = Path(env["CHROMIUM_SRC"])
            make_linux_sysroot(src)
            target = make_linux_browser_target(src / engine.platform_lock("linux")["outputDirectory"])
            engine.generate_gn(root, env, "linux")
            args = (src / engine.platform_lock("linux")["outputDirectory"] / "args.gn").read_text()
            for key, value in {"is_cfi": "true", "use_thin_lto": "true", "is_clang": "true",
                               "use_lld": "true", "use_mold": "false", "is_debug": "false", "is_component_build": "false",
                               "use_cfi_icall": "false"}.items():
                self.assertIn(f"{key} = {value}", args.splitlines())
                self.assertIn(f"{key}={value}", env["GN_DEFINES"].split())
            self.assertIn('use_sysroot = true', args)
            self.assertNotIn('target_sysroot', args)
            self.assertIn('clang_use_chrome_plugins = false', args)
            self.assertNotIn('enable_iterator_debugging', args)
            run.assert_called_once_with(["gn", "gen", "out/Release_GN_x64"], cwd=src, env=env)
            target.write_text(target.read_text().replace("-fsanitize=cfi-vcall", ""))
            with self.assertRaisesRegex(RuntimeError, "Linux CFI requires"):
                engine.generate_gn(root, env, "linux")

    def test_linux_cfi_requires_generated_browser_compile_and_link_flags(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "out/Release"
            with self.assertRaisesRegex(RuntimeError, "cannot verify Linux CFI"):
                engine.require_linux_cfi(output)
            target = make_linux_browser_target(output)
            original = target.read_text()
            for linker in ("--ld-path=../../buildtools/third_party/mold/cipd/mold",
                           "-fuse-ld=lld --ld-path=/usr/bin/mold"):
                with self.subTest(linker=linker):
                    target.write_text(original.replace("-fuse-ld=lld", linker))
                    with self.assertRaisesRegex(RuntimeError, "Linux CFI requires.*mold"):
                        engine.require_linux_cfi(output)
            for flag, replacement in (("-fsanitize=cfi-vcall", "-fsanitize=cfi-icall"),
                                      ("-fuse-ld=lld -fsanitize=cfi-vcall", "-fuse-ld=lld"),
                                      ("-fuse-ld=lld", "-fuse-ld=lld -fno-sanitize=cfi"),
                                      ("-fvisibility=hidden", ""), ("cflags = -flto=thin", "cflags ="),
                                      ("ldflags = -flto=thin", "ldflags ="), ("-fuse-ld=lld", ""),
                                      ("-std=c++23", "-fno-sanitize=cfi-vcall"), ("-std=c++23", "-fno-lto")):
                with self.subTest(flag=flag, replacement=replacement):
                    target.write_text(original.replace(flag, replacement))
                    with self.assertRaisesRegex(RuntimeError, "Linux CFI requires"):
                        engine.require_linux_cfi(output)

    def test_linux_rejects_missing_or_wrong_optimizations(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "out/Release"
            target = make_linux_browser_target(output)
            original = target.read_text()
            for flag, replacement in (("fixture.profdata", "wrong.profdata"), ("--lto-O2", "--lto-O0")):
                with self.subTest(flag=flag):
                    target.write_text(original.replace(flag, replacement))
                    with self.assertRaisesRegex(RuntimeError, "pinned Chromium PGO"):
                        engine.require_linux_cfi(output)

    def test_series_uses_environment_platform(self):
        with mock.patch.object(engine, "run") as run:
            engine.series(Path("/fixture"), {"BAY_ENGINE_PLATFORM": "linux"}, "check")
            self.assertEqual(run.call_args.args[0][-2:], ["--platform", "linux"])

    def test_build_targets_and_stamp_are_platform_specific(self):
        for platform, targets in (("win", ["chrome"]), ("linux", ["chrome", "chrome_sandbox"])):
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine, "require_linux_integration"), \
                 mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "verify_checkout"), \
                 mock.patch.object(engine, "series") as series, mock.patch.object(engine, "generate_gn"), \
                 mock.patch.object(engine, "source_digest", return_value="digest"), \
                 mock.patch.object(engine, "build_rust"), mock.patch.object(engine, "run") as run:
                root = Path(directory)
                env = engine.environment(root, platform)
                engine.build(root, env, [], 4, platform)
                self.assertEqual(run.call_args.args[0], ["autoninja", "-C", "out/Release_GN_x64", "-j", "4", *targets])
                # A resumed tree records the files a newly added step touches, and catches up with changed
                # steps, before applying the series.
                self.assertEqual(series.call_args_list, [
                    mock.call(root, env, "capture-base", "--phase", "chromium"),
                    mock.call(root, env, "refresh"),
                    mock.call(root, env, "apply", "--phase", "chromium"),
                    mock.call(root, env, "check"),
                ])
                stamp = root / "bay-engine-build.json"
                self.assertEqual(json.loads(stamp.read_text())["lock"], engine.platform_lock(platform))
                if platform == "linux":
                    engine.build(root, env, ["chrome_sandbox"], None, platform)
                    with self.assertRaisesRegex(RuntimeError, "run build before archiving"):
                        engine.archive(root, root / "test.zip", platform)
                run.side_effect = RuntimeError("build failed")
                with self.assertRaisesRegex(RuntimeError, "build failed"):
                    engine.build(root, env, ["custom-target"], None, platform)
                self.assertFalse(stamp.exists())

    def test_failed_gn_generation_invalidates_previous_build_stamp(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "series"), \
             mock.patch.object(engine, "generate_gn", side_effect=RuntimeError("gn failed")):
            root = Path(directory)
            stamp = root / "bay-engine-build.json"
            stamp.write_text("old successful build")
            with self.assertRaisesRegex(RuntimeError, "gn failed"):
                engine.build(root, engine.environment(root), [], None)
            self.assertFalse(stamp.exists())


class LinuxArchiveTests(unittest.TestCase):
    def make_build(self, root):
        binaries = root / "chromium_git/chromium/src/out/Release_GN_x64"
        binaries.mkdir(parents=True)
        make_linux_browser_target(binaries)
        for name in ("bay", "chrome_sandbox", "chrome_crashpad_handler"):
            path = binaries / name
            path.write_bytes(b"\x7fELF fixture")
            path.chmod(0o755)
        for name in ("icudtl.dat", "resources.pak", "v8_context_snapshot.bin"):
            (binaries / name).write_bytes(b"fixture resource")
        (binaries / "locales").mkdir()
        (binaries / "locales/en-US.pak").write_bytes(b"locale")
        (binaries / "libvendor.so").write_bytes(b"\x7fELF vendor without symbols")
        (root / "bay-engine-build.json").write_text(json.dumps(engine.build_identity("linux")))
        return binaries

    def test_archive_rejects_stale_non_cfi_browser_target_despite_current_build_stamp(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "source_digest", return_value="digest"):
            root = Path(directory)
            binaries = self.make_build(root)
            (binaries / "obj/chrome/chrome_initial.ninja").write_text("cflags = -flto=thin\n")
            with self.assertRaisesRegex(RuntimeError, "Linux CFI requires"):
                engine.archive(root, root / "archive", "linux")
            self.assertFalse((root / "archive").exists())

    def fake_run(self, command, **kwargs):
        if command[0] == "objcopy" and command[1] == "--only-keep-debug":
            Path(command[3]).write_bytes(b"debug fixture")
        elif command[0] == "strip":
            Path(command[2]).write_bytes(b"\x7fELF stripped fixture")
        elif command[0] == "zstd":
            # Preserve the tar for inspection without requiring native Linux tools.
            shutil.copy2(command[3], command[5])

    def test_archive_keeps_the_runtime_and_helpers(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "run", side_effect=self.fake_run), \
             mock.patch.object(engine.subprocess, "check_output", return_value=".debug_info"):
            root = Path(directory)
            self.make_build(root)
            output = root / "archive"
            engine.archive(root, output, "linux")
            identifier = engine.artifact_id("linux")
            with tarfile.open(output / f"{identifier}.tar.zst") as archive:
                manifest = json.load(archive.extractfile("manifest.json"))
            self.assertEqual(manifest["id"], identifier)
            self.assertEqual(manifest["lock"], engine.platform_lock("linux"))
            self.assertNotIn("mojo", manifest)
            self.assertFalse(any(name.startswith("runtime/bay-ui/") for name in manifest["files"]))
            for name in ("bay", "chrome_sandbox", "chrome_crashpad_handler", "locales/en-US.pak", "xdg-settings",
                         "libvendor.so"):
                self.assertIn(f"runtime/{name}", manifest["files"])

    def test_archive_separates_symbols_hashes_stripped_copies_and_preserves_modes(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "artifact_id", return_value="fixture-linux"), \
             mock.patch.object(engine, "run", side_effect=self.fake_run), \
             mock.patch.object(engine.subprocess, "check_output", side_effect=lambda command, **kwargs:
                               "" if Path(command[-1]).name == "libvendor.so" else ".debug_info"):
            root = Path(directory)
            binaries = self.make_build(root)
            (binaries / "chrome_sandbox").chmod(0o4755)
            original = (binaries / "bay").read_bytes()
            output = root / "archive"
            engine.archive(root, output, "linux")
            runtime = output / "fixture-linux.tar.zst"
            symbols = output / "fixture-linux-symbols.tar.zst"
            with tarfile.open(runtime) as archive:
                manifest = json.load(archive.extractfile("manifest.json"))
                self.assertEqual(manifest["lock"], engine.platform_lock("linux"))
                self.assertEqual(manifest["lock"]["sysroot"]["revision"], SYSROOT_REVISION)
                self.assertEqual(manifest["lock"]["sysroot"]["directory"], SYSROOT_METADATA["SysrootDir"])
                self.assertIsNone(manifest["lock"]["minimumGlibc"])
                xdg_utils = engine.REPO / "engine/patches/build/linux/xdg-utils"
                for name in ("xdg-settings", "xdg-mime"):
                    member = archive.getmember(f"runtime/{name}")
                    if os.name != "nt":
                        # Windows chmod/stat cannot represent POSIX execute bits.
                        self.assertEqual(member.mode, 0o755)
                    self.assertEqual(archive.extractfile(member).read(), (xdg_utils / name).read_bytes())
                for name in ("LICENSE", "README.chromium", "README.bay"):
                    member = f"runtime/licenses/xdg-utils/{name}"
                    self.assertIn(member, manifest["files"])
                    self.assertEqual(archive.extractfile(member).read(), (xdg_utils / name).read_bytes())
                if os.name != "nt":
                    # Windows chmod/stat cannot model POSIX execute/setuid bits.
                    self.assertEqual(archive.getmember("runtime/chrome_sandbox").mode, 0o755)
                for name, checksum in manifest["files"].items():
                    self.assertEqual(hashlib.sha256(archive.extractfile(name).read()).hexdigest(), checksum)
                self.assertFalse(any(name.endswith(".debug") for name in archive.getnames()))
            with tarfile.open(symbols) as archive:
                self.assertEqual(set(archive.getnames()), {f"runtime/.debug/{name}.debug" for name in
                                                        ("bay", "chrome_sandbox", "chrome_crashpad_handler")})
            for artifact in (runtime, symbols):
                self.assertEqual(artifact.with_suffix(".zst.sha256").read_text(),
                                 f"{engine.sha256(artifact)}  {artifact.name}\n")
            self.assertEqual((binaries / "bay").read_bytes(), original)

    def test_ci_archive_without_symbols_ships_the_runtime_and_an_empty_symbol_archive(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "artifact_id", return_value="fixture-linux"), \
             mock.patch.object(engine, "run", side_effect=self.fake_run), \
             mock.patch.object(engine.subprocess, "check_output", return_value="no debug sections"):
            root = Path(directory)
            binaries = self.make_build(root)
            (binaries / "args.gn").write_text('is_debug = false\nsymbol_level = 0\n')
            output = root / "archive"
            engine.archive(root, output, "linux")
            with tarfile.open(output / "fixture-linux.tar.zst") as archive:
                self.assertEqual(archive.extractfile("runtime/bay").read(), (binaries / "bay").read_bytes())
            with tarfile.open(output / "fixture-linux-symbols.tar.zst") as archive:
                self.assertEqual(archive.getnames(), [])

    def test_ci_archive_moves_every_symbol_table_to_the_symbol_archive(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "artifact_id", return_value="fixture-linux"), \
             mock.patch.object(engine, "run", side_effect=self.fake_run) as run, \
             mock.patch.object(engine.subprocess, "check_output", return_value=".dynsym .symtab .strtab"):
            root = Path(directory)
            (self.make_build(root) / "args.gn").write_text("symbol_level = 0\n")
            engine.archive(root, root / "archive", "linux")
            binaries = ("bay", "chrome_sandbox", "chrome_crashpad_handler", "libvendor.so")
            with tarfile.open(root / "archive/fixture-linux.tar.zst") as archive:
                for name in binaries:
                    self.assertEqual(archive.extractfile(f"runtime/{name}").read(), b"\x7fELF stripped fixture")
            with tarfile.open(root / "archive/fixture-linux-symbols.tar.zst") as archive:
                self.assertEqual(set(archive.getnames()), {f"runtime/.debug/{name}.debug" for name in binaries})
            # --strip-debug keeps the symbol table.
            self.assertEqual({call.args[0][1] for call in run.call_args_list if call.args[0][0] == "strip"},
                             {"--strip-unneeded"})

    def test_archive_refuses_a_strip_that_changes_the_build_id_or_exports(self):
        stripped = []

        def fake_run(command, **kwargs):
            self.fake_run(command, **kwargs)
            if command[0] == "strip":
                stripped.append(command[2])

        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "run", side_effect=fake_run), \
             mock.patch.object(engine.subprocess, "check_output", side_effect=lambda command, **kwargs:
                               ".debug_info" if "--sections" in command else f"exports {len(stripped)}"):
            root = Path(directory)
            self.make_build(root)
            with self.assertRaisesRegex(RuntimeError, "stripping changed the build ID or dynamic symbols"):
                engine.archive(root, root / "archive", "linux")
            self.assertFalse((root / "archive").exists())

    def test_archive_refuses_build_stamp_with_stale_sysroot_provenance(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "run") as run:
            root = Path(directory)
            self.make_build(root)
            identity = engine.build_identity("linux")
            # Copy through JSON so this deliberately stale stamp cannot mutate the lock.
            stale = json.loads(json.dumps(identity))
            stale["lock"]["sysroot"]["revision"] = None
            (root / "bay-engine-build.json").write_text(json.dumps(stale))
            with self.assertRaisesRegex(RuntimeError, "sources changed"):
                engine.archive(root, root / "archive", "linux")
            run.assert_not_called()
            self.assertFalse((root / "archive").exists())

    def test_archive_refuses_wrong_stamp_missing_outputs_symbols_and_tools(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
             mock.patch.object(engine, "source_digest", return_value="digest"), \
             mock.patch.object(engine, "require_tools"), mock.patch.object(engine, "run") as run:
            root = Path(directory)
            binaries = self.make_build(root)
            output = root / "archive"
            stamp = root / "bay-engine-build.json"
            stamp.write_text(json.dumps(engine.build_identity("win")))
            with self.assertRaisesRegex(RuntimeError, "sources changed"):
                engine.archive(root, output, "linux")
            stamp.write_text(json.dumps(engine.build_identity("linux")))
            (binaries / "bay").rename(binaries / "chrome")
            with self.assertRaisesRegex(RuntimeError, "missing.*bay"):
                engine.archive(root, output, "linux")
            (binaries / "chrome").rename(binaries / "bay")
            (binaries / "icudtl.dat").unlink()
            (binaries / "icudtl.dat").mkdir()
            with self.assertRaisesRegex(RuntimeError, "missing.*icudtl.dat"):
                engine.archive(root, output, "linux")
            (binaries / "icudtl.dat").rmdir()
            (binaries / "icudtl.dat").write_bytes(b"fixture")
            with mock.patch.object(engine, "require_tools", side_effect=RuntimeError("missing required tool: zstd")):
                with self.assertRaisesRegex(RuntimeError, "zstd"):
                    engine.archive(root, output, "linux")
            with mock.patch.object(engine.subprocess, "check_output", return_value="no debug sections"):
                with self.assertRaisesRegex(RuntimeError, "no debug info"):
                    engine.archive(root, output, "linux")
            self.assertFalse(output.exists())
            run.assert_not_called()

    def test_archive_requires_bundled_helpers_and_attribution_before_publishing(self):
        for missing in ("xdg-settings", "xdg-mime", "LICENSE", "README.chromium", "README.bay"):
            with self.subTest(missing=missing), tempfile.TemporaryDirectory() as directory, \
                 mock.patch.object(engine, "verify_checkout"), mock.patch.object(engine, "require_tools"), \
                 mock.patch.object(engine, "source_digest", return_value="digest"), \
                 mock.patch.object(engine, "run") as run:
                root = Path(directory)
                self.make_build(root)
                helpers = root / "repo/engine/patches/build/linux/xdg-utils"
                helpers.mkdir(parents=True)
                for name in ("xdg-settings", "xdg-mime", "LICENSE", "README.chromium", "README.bay"):
                    if name != missing:
                        (helpers / name).write_text("fixture")
                with mock.patch.object(engine, "REPO", root / "repo"), \
                     self.assertRaisesRegex(RuntimeError, f"bundled XDG helper:.*{missing}"):
                    engine.archive(root, root / "archive", "linux")
                self.assertFalse((root / "archive").exists())
                run.assert_not_called()




if __name__ == "__main__":
    unittest.main()
