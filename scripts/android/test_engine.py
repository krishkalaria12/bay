"""Check the Android engine pin, its identities and the build driver's parsing."""
import copy
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).with_name("engine.py")
SPEC = importlib.util.spec_from_file_location("bay_android_engine", SCRIPT)
engine = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(engine)

GN_WARNING = """WARNING at build arg file (use "gn args <out_dir>" to edit):12:27: Build argument has no effect.
enable_bay_magic = true
                   ^---
The variable "enable_bay_magic" was set as a build argument
but never appeared in a declare_args() block in any buildfile.
Done. Made 41321 targets from 3211 files in 9154ms
"""


class IdentityTests(unittest.TestCase):
    def test_pin_command_prints_ids(self):
        pin = json.loads(subprocess.check_output([sys.executable, SCRIPT, "pin"], text=True))
        self.assertEqual(pin["stateArtifact"], f"android-engine-state-{pin['baseId']}")
        self.assertTrue(pin["id"].startswith(f"bay-android-engine-{engine.LOCK['chromium']}-arm64-"))
        self.assertEqual(pin["target"], "bay/mobile:aar")

    def test_gn_args_change_the_saved_tree_and_artifact(self):
        changed = copy.deepcopy(engine.LOCK)
        changed["gnArgs"]["symbol_level"] = 1
        self.assertNotEqual(engine.base_id(changed), engine.base_id())
        self.assertNotEqual(engine.engine_id(changed), engine.engine_id())

    def test_target_and_sources_change_the_artifact_not_the_saved_tree(self):
        retargeted = copy.deepcopy(engine.LOCK)
        retargeted["target"] = "bay/mobile:other"
        self.assertEqual(engine.base_id(retargeted), engine.base_id())
        self.assertNotEqual(engine.engine_id(retargeted), engine.engine_id())
        with tempfile.TemporaryDirectory() as directory:
            overlay = Path(directory)
            (overlay / "bay/mobile").mkdir(parents=True)
            (overlay / "bay/mobile/a.cc").write_text("one")
            with mock.patch.object(engine, "OVERLAY", overlay):
                before = engine.engine_id()
                (overlay / "bay/mobile/a.cc").write_text("two")
                self.assertNotEqual(engine.engine_id(), before)

    def test_network_patches_change_artifact_and_resume_independently(self):
        with tempfile.TemporaryDirectory() as directory:
            src = Path(directory)
            patches = []
            for name in ("download", "headers"):
                (src / name).write_text("old\n")
                patch = src / (name + ".patch")
                patch.write_text(f"--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+new\n")
                patches.append(patch)
            with mock.patch.object(engine, "NETWORK_PATCHES", patches[:1]):
                before = engine.engine_id()
                engine.apply_network_patches(src)
            with mock.patch.object(engine, "NETWORK_PATCHES", patches):
                self.assertNotEqual(before, engine.engine_id())
                engine.apply_network_patches(src)
                engine.apply_network_patches(src)
            for name in ("download", "headers"):
                self.assertEqual((src / name).read_text(), "new\n")

    def test_overlay_replaces_only_its_directories(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            overlay = base / "overlay"
            for directory in engine.OVERLAY_DIRECTORIES:
                (overlay / directory).mkdir(parents=True)
                (overlay / directory / "BUILD.gn").write_text("new")
            shared = base / "shared"
            for directory in engine.SHARED_DIRECTORIES:
                (shared / directory / "mojom").mkdir(parents=True)
                (shared / directory / "nn_request_filter.cc").write_text("shared filter")
                (shared / directory / "mojom/scriptlets.mojom").write_text("shared mojom")
            src = base / "root/chromium/src"
            (src / "bay/mobile").mkdir(parents=True)
            (src / "bay/mobile/stale.cc").write_text("old")
            (src / "content").mkdir()
            (src / "content/keep.cc").write_text("chromium")
            (src / "bay/filter").mkdir(parents=True)
            (src / "bay/filter/stale.cc").write_text("old")
            with mock.patch.object(engine, "OVERLAY", overlay), mock.patch.object(engine, "SHARED", shared):
                engine.apply_overlay(base / "root")
            self.assertEqual((src / "bay/mobile/BUILD.gn").read_text(), "new")
            self.assertEqual((src / "bay/filter/nn_request_filter.cc").read_text(), "shared filter")
            self.assertEqual((src / "bay/filter/mojom/scriptlets.mojom").read_text(), "shared mojom")
            self.assertFalse((src / "bay/filter/stale.cc").exists())
            self.assertFalse((src / "bay/mobile/stale.cc").exists())
            self.assertEqual((src / "content/keep.cc").read_text(), "chromium")

    def test_elf_alignment_reads_load_segments(self):
        header = bytearray(64)
        header[:5] = b"\x7fELF\x02"
        header[0x20:0x28] = (64).to_bytes(8, "little")
        header[0x36:0x38] = (56).to_bytes(2, "little")
        header[0x38:0x3a] = (2).to_bytes(2, "little")
        segments = b""
        for align in (16384, 65536):
            entry = bytearray(56)
            entry[0:4] = (1).to_bytes(4, "little")
            entry[48:56] = align.to_bytes(8, "little")
            segments += bytes(entry)
        with tempfile.TemporaryDirectory() as directory:
            library = Path(directory) / "lib.so"
            library.write_bytes(bytes(header) + segments)
            self.assertEqual(engine.elf_alignment(library), 16384)
            library.write_bytes(b"not an elf")
            self.assertIsNone(engine.elf_alignment(library))

    def test_ids_ignore_key_order(self):
        reordered = dict(reversed(list(engine.LOCK.items())))
        self.assertEqual(engine.base_id(reordered), engine.base_id())


class ParsingTests(unittest.TestCase):
    def test_arm64_pgo_allows_the_webview_toolchain_during_gn_generation(self):
        # With PGO, WebView imports build/timestamp.gni from a non-default
        # toolchain. GN requires secondary ABI support even for an ARM64 AAR.
        self.assertIn("enable_android_secondary_abi = true", engine.args_gn_text().splitlines())
        self.assertEqual(engine.LOCK["gnArgs"]["target_cpu"], "arm64")
        self.assertEqual(engine.LOCK["abi"], "arm64-v8a")

    def test_android_uses_arm64_profile_and_optimized_link(self):
        self.assertEqual(engine.LOCK["gnArgs"]["chrome_pgo_phase"], 2)
        self.assertIn("use_mold = false", engine.args_gn_text().splitlines())
        self.assertIn("use_lld = true", engine.args_gn_text().splitlines())
        self.assertTrue(engine.LOCK["gnArgs"]["use_thin_lto"])
        self.assertTrue(engine.LOCK["gnArgs"]["thin_lto_enable_optimizations"])
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            graph = output / "obj/bay/mobile/libbay_engine.ninja"
            graph.parent.mkdir(parents=True)
            flags = ("cflags = -flto=thin -fprofile-use=../../chrome/android/orderfiles/arm64/pgo_profile.arm64.profdata\n"
                     "  ldflags = -flto=thin -Wl,--lto-O2 -fuse-ld=lld\n")
            graph.write_text(flags)
            engine.check_optimizations(output)
            for linker in ("--ld-path=../../buildtools/third_party/mold/cipd/mold",
                           "-fuse-ld=lld --ld-path=/usr/bin/mold"):
                with self.subTest(linker=linker):
                    graph.write_text(flags.replace("-fuse-ld=lld", linker))
                    with self.assertRaisesRegex(RuntimeError, "LLD.*mold"):
                        engine.check_optimizations(output)
            for flag in ("-flto=thin", "-Wl,--lto-O2", "arm64"):
                graph.write_text(flags.replace(flag, ""))
                with self.assertRaisesRegex(RuntimeError, "optimized ThinLTO"):
                    engine.check_optimizations(output)

    def test_build_fetches_the_pgo_profiles_a_restored_tree_lacks(self):
        steps = mock.Mock()
        with tempfile.TemporaryDirectory() as directory, mock.patch.multiple(
                engine, require_linux_host=mock.DEFAULT, verify_base=mock.DEFAULT, apply_network_patches=mock.DEFAULT,
                apply_overlay=mock.DEFAULT, build_adblock=mock.DEFAULT, generate=steps.generate, run=steps.run):
            root = Path(directory)
            self.assertTrue(engine.build(root, None, None))
        self.assertEqual([call[0] for call in steps.mock_calls], ["run", "run", "generate", "run"])
        arm32, v8 = (call.args[0] for call in steps.run.call_args_list[:2])
        self.assertIn("--target=android-arm32", arm32)
        self.assertEqual(v8[1:3], ["v8/tools/builtins-pgo/download_profiles.py", "download"])
        # A profile of another V8 revision fails here, not hours into the compile.
        self.assertIn("--check-v8-revision", v8)
        for call in steps.run.call_args_list[:2]:
            self.assertEqual(call.kwargs["cwd"], engine.source_dir(root))

    def test_gn_args_are_written_as_gn_literals(self):
        text = engine.gn_args_text({"gnArgs": {"target_os": "android", "is_debug": False, "symbol_level": 0}})
        self.assertEqual(text, 'target_os = "android"\nis_debug = false\nsymbol_level = 0\n')

    def test_args_gn_makes_the_target_a_root(self):
        lock = {"target": "bay/mobile:aar", "gnArgs": {"target_os": "android"}}
        self.assertEqual(engine.args_gn_text(lock), 'target_os = "android"\nroot_extra_deps = ["//bay/mobile:aar"]\n')
        # The root changes no compile: the saved tree stays reusable.
        self.assertNotIn("root_extra_deps", engine.LOCK["gnArgs"])

    def test_unused_gn_args_are_named(self):
        self.assertEqual(engine.unused_gn_args(GN_WARNING), ["enable_bay_magic"])
        self.assertEqual(engine.unused_gn_args("Done. Made 41321 targets\n"), [])

    def test_versions_and_toolchains_are_read_from_the_tree(self):
        with tempfile.TemporaryDirectory() as directory:
            src = Path(directory)
            (src / "chrome").mkdir()
            (src / "chrome/VERSION").write_text("MAJOR=154\nMINOR=0\nBUILD=8037\nPATCH=58\n")
            (src / "build/config/android").mkdir(parents=True)
            (src / "build/config/android/config.gni").write_text("    default_min_sdk_version = 29\n")
            ndk = src / "third_party/android_toolchain/ndk"
            ndk.mkdir(parents=True)
            (ndk / "source.properties").write_text("Pkg.Desc = Android NDK\nPkg.Revision = 29.0.14033849\n")
            (src / "third_party/android_sdk/public/platforms/android-36").mkdir(parents=True)
            self.assertEqual(engine.chromium_version(src), "154.0.8037.58")
            self.assertEqual(engine.min_sdk_version(src), 29)
            found = engine.toolchains(src)
            self.assertEqual(found["ndk"], "29.0.14033849")
            self.assertEqual(found["sdkPlatforms"], ["android-36"])
            self.assertIsNone(found["jdk"])


if __name__ == "__main__":
    unittest.main()
