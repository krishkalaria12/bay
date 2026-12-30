"""Run the macOS engine driver against a prepared tree without Chromium or a network."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[1]
STANDARD = "out/Release_GN_arm64"
OPTIMIZED = STANDARD + "_optimized"


class MacEngineTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.src = self.root / "chromium_git/chromium/src"
        (self.src / STANDARD).mkdir(parents=True)
        self.baseline = self.src / STANDARD / "args.gn"
        self.baseline.write_text("is_official_build=false\n")
        for name in ("scripts/agent/engine-build", "scripts/agent/prepare-optimized", "engine/patches/build/env.sh"):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(REPO / name, path)
        for layer in ("chromium", "shared", "nncore"):
            path = self.root / "engine" / layer
            path.mkdir()
            (path / "apply.py").touch()
        (self.root / "engine/patches/series.py").touch()
        (self.root / "scripts/mac_engine.py").write_text(
            'import sys\nassert sys.argv[1:] == ["--verify"]\n'
        )
        # Forward through the lock wrapper as on macOS, including all driver options.
        lock = self.root / "scripts/agent/locked"
        lock.write_text('#!/bin/sh\nshift 2\nexec "$@"\n')
        lock.chmod(0o755)
        (self.src / "events").touch()
        self.pin = self.src / "chrome/build/mac-arm.pgo.txt"
        self.pin.parent.mkdir(parents=True)
        digest = hashlib.sha1(b"profile").hexdigest()
        pin = f"chrome-mac-arm-8127-1234-{digest}-{'a' * 40}.profdata"
        self.pin.write_text(pin + "\n")
        self.profile = self.pin.parent / "pgo_profiles" / pin
        self.profile.parent.mkdir()
        self.profile.write_bytes(b"profile")
        (self.src / "tools").mkdir()
        (self.src / "tools/update_pgo_profiles.py").write_text("""
from pathlib import Path
import sys
assert sys.argv[1:] == ['--target=mac-arm', 'update',
                        '--gs-url-base=chromium-optimization-profiles/pgo_profiles']
Path('events').write_text('profile\\n')
sys.exit(1 if Path('offline').exists() else 0)
""")
        header = self.src / "v8/include/v8-version.h"
        header.parent.mkdir(parents=True)
        header.write_text("#define V8_MAJOR_VERSION 15\n#define V8_MINOR_VERSION 8\n"
                          "#define V8_BUILD_NUMBER 62\n#define V8_PATCH_LEVEL 84\n")
        v8 = self.src / "v8/tools/builtins-pgo"
        (v8 / "profiles").mkdir(parents=True)
        self.meta = v8 / "profiles/meta.json"
        self.meta.write_text(json.dumps({"version": "15.8.62.84", "revision": "b" * 40}))
        self.builtins = v8 / "profiles/x64.profile"
        self.builtins.write_text("block_hint,RecordWriteSaveFP,16,1,0\nbuiltin_hash,RecordWriteSaveFP,79723244\n")
        (v8 / "download_profiles.py").write_text("""
from pathlib import Path
import sys
assert sys.argv[1:5] == ['download', '--depot-tools', 'third_party/depot_tools', '--check-v8-revision']
with Path('events').open('a') as events:
    print('v8', *sys.argv[5:], file=events)
sys.exit(5 if Path('wrong-revision').exists() else 0)
""")
        (self.root / "depot_tools").mkdir()
        for name in ("gn", "autoninja"):
            tool = self.root / "depot_tools" / name
            tool.write_text(f'#!/bin/sh\necho {name} "$@" >> events\n')
            tool.chmod(0o755)
        # Small stand-ins for the actual generated arm64 commands.
        out = self.src / OPTIMIZED
        self.compile = out / "obj/base/base.ninja"
        self.compile.parent.mkdir(parents=True)
        self.compile.write_text(f"cflags = -fprofile-use=../../chrome/build/pgo_profiles/{pin} "
                                "-flto=thin --target=arm64-apple-macos\n")
        self.link = out / "obj/chrome/chrome_framework_shared_library.ninja"
        self.link.parent.mkdir(parents=True)
        self.link.write_text("build framework: link obj/chrome/browser/media/impl/cdm_storage_id.o "
                             "obj/rlz/cdm_machine_id/machine_id_mac.o\n"
                             "  ldflags = -fuse-ld=lld -flto=thin -Wl,--lto-O2 -Wl,-dead_strip\n")
        self.snapshot = out / "toolchain.ninja"
        self.snapshot.write_text("  command = ./mksnapshot --target_os=mac --target_arch=arm64 "
                                 "--turbo-profiling-input ../../v8/tools/builtins-pgo/profiles/x64.profile "
                                 "--abort-on-bad-builtin-profile-data\n")

    def build(self, *args, success=True):
        env = {"PATH": os.environ["PATH"], "HOME": str(self.root), "CB": str(self.root)}
        result = subprocess.run([self.root / "scripts/agent/engine-build", *args], env=env,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stderr)
        self.assertEqual(self.baseline.read_text(), "is_official_build=false\n")
        return (self.src / "events").read_text().splitlines()

    def test_standard_build_skips_profile_and_generation(self):
        self.assertEqual(self.build(), [f"autoninja -C {STANDARD} chrome_framework"])

    def test_prepare_is_callable_from_source_with_another_baseline(self):
        baseline = "out/BayEngine"
        (self.src / STANDARD).rename(self.src / baseline)
        (self.src / OPTIMIZED).rename(self.src / (baseline + "_optimized"))
        env = {"PATH": f"{self.root}/depot_tools:{os.environ['PATH']}"}
        subprocess.run([self.root / "scripts/agent/prepare-optimized", baseline], cwd=self.src,
                       env=env, check=True, capture_output=True)
        events = (self.src / "events").read_text()
        self.assertIn(f'gn gen {baseline}_optimized --fail-on-unused-args --args=import("//{baseline}/args.gn")', events)
        self.assertNotIn("autoninja", events)

    def test_optimized_args_cannot_overwrite_the_baseline(self):
        (self.src / OPTIMIZED / "args.gn").symlink_to(self.baseline)
        self.assertEqual(self.build("--optimized", success=False), [])

    def test_candidate_inherits_baseline_and_keeps_targets(self):
        self.assertEqual(self.build("--optimized", "--", "-j", "4", "obj/base/base/alias.o"), [
            "profile",
            "v8",
            f'gn gen {OPTIMIZED} --fail-on-unused-args --args=import("//{STANDARD}/args.gn")',
            "is_official_build = true",
            "use_lld = true",
            "use_thin_lto = true",
            "thin_lto_enable_optimizations = true",
            "chrome_pgo_phase = 2",
            "v8_enable_builtins_optimization = true",
            "enable_stripping = false",
            "enable_dsyms = false",
            f"autoninja -C {OPTIMIZED} -j 4 obj/base/base/alias.o",
        ])

    def test_missing_profile_stops_before_generation(self):
        (self.src / "offline").touch()
        self.assertEqual(self.build("--optimized", success=False), ["profile"])

    def test_wrong_architecture_pin_stops_before_fetch(self):
        self.pin.write_text(self.pin.read_text().replace("mac-arm", "mac"))
        self.assertEqual(self.build("--optimized", success=False), [])

    def test_corrupt_chromium_profile_stops_before_generation(self):
        self.profile.write_bytes(b"truncated")
        self.assertEqual(self.build("--optimized", success=False), ["profile"])

    def test_v8_revision_failure_stops_before_generation(self):
        (self.src / "wrong-revision").touch()
        self.assertEqual(self.build("--optimized", success=False), ["profile", "v8"])

    def test_stale_v8_version_stops_before_generation(self):
        self.meta.write_text(json.dumps({"version": "15.7.0.1", "revision": "b" * 40}))
        self.assertEqual(self.build("--optimized", success=False), ["profile", "v8"])

    def test_missing_v8_profile_retries_and_rejects_noop_download(self):
        self.builtins.unlink()
        self.assertEqual(self.build("--optimized", success=False), ["profile", "v8 --force"])

    def test_invalid_v8_profile_stops_before_generation(self):
        self.builtins.write_text("corrupt")
        self.assertEqual(self.build("--optimized", success=False), ["profile", "v8"])

    def test_gn_failure_never_reuses_old_optimized_output(self):
        (self.root / "depot_tools/gn").write_text("#!/bin/sh\nexit 9\n")
        self.assertEqual(self.build("--optimized", success=False), ["profile", "v8"])

    def test_incomplete_optimized_graph_never_reaches_ninja(self):
        for path, invalid in [
            (self.compile, "cflags = -flto=thin --target=arm64-apple-macos"),
            (self.compile, self.compile.read_text().replace("arm64", "x86_64")),
            (self.link, self.link.read_text().replace("-Wl,-dead_strip", "-Wcrl,strip,-x,-S")),
            (self.link, self.link.read_text() + "build Framework.dSYM/Contents/Info.plist\n"),
            (self.link, self.link.read_text().replace("-flto=thin", "")),
            (self.link, self.link.read_text().replace("-fuse-ld=lld", "-fuse-ld=ld")),
            (self.link, self.link.read_text().replace("-fuse-ld=lld", "-fuse-ld=lld --ld-path=/usr/bin/ld")),
            (self.link, self.link.read_text().replace("--lto-O2", "--lto-O0")),
            (self.link, self.link.read_text().replace("cdm_machine_id/machine_id_mac.o", "")),
            (self.link, self.link.read_text() + " obj/rlz/rlz_lib/financial_ping.o"),
            (self.snapshot, self.snapshot.read_text().replace("x64.profile", "x86.profile")),
            (self.snapshot, self.snapshot.read_text().replace("--abort-on-bad-builtin-profile-data", "")),
        ]:
            with self.subTest(invalid=invalid):
                original = path.read_text()
                path.write_text(invalid)
                events = self.build("--optimized", success=False)
                self.assertIn(f"gn gen {OPTIMIZED}", events[2])
                self.assertFalse(any(event.startswith("autoninja") for event in events))
                path.write_text(original)

    def test_framework_freshness_checks_mac_and_shared_inputs(self):
        check = self.root / "scripts/lib/engine-fresh.sh"
        check.parent.mkdir()
        shutil.copy(REPO / "scripts/lib/engine-fresh.sh", check)
        framework = self.src / STANDARD / "Chromium Framework.framework"
        binary = framework / "Versions/Current/Chromium Framework"
        binary.parent.mkdir(parents=True)
        binary.touch()
        os.utime(binary, (100, 100))

        def freshness():
            return subprocess.run([check, framework, self.src], capture_output=True, text=True)

        # Syncing the Windows/Linux host leaves the macOS binary untouched.
        for name in ("chrome/browser/bay/gpui/gpui_window.cc", "bay/core/nn_main_delegate_desktop.cc",
                     "bay/core/public/nncore_gpui_host.h"):
            path = self.src / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        result = freshness()
        self.assertEqual(result.returncode, 0, result.stderr)
        for name in ("bay/core/nn_browser.mm", "bay/filter/shared.cc", "chrome/browser/bay/BUILD.gn"):
            with self.subTest(name=name):
                path = self.src / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
                result = freshness()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"{name} is newer", result.stderr)
                path.unlink()
