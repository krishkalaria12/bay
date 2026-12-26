"""Run the macOS engine driver against a prepared tree without Chromium or a network."""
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
        for name in ("scripts/agent/engine-build", "engine/patches/build/env.sh"):
            path = self.root / name
            path.parent.mkdir(parents=True)
            shutil.copy(REPO / name, path)
        for layer in ("chromium", "shared", "nncore"):
            path = self.root / "engine" / layer
            path.mkdir()
            (path / "apply.py").touch()
        (self.root / "engine/patches/series.py").touch()
        # Forward through the lock wrapper as on macOS, including all driver options.
        lock = self.root / "scripts/agent/locked"
        lock.write_text('#!/bin/sh\nshift 2\nexec "$@"\n')
        lock.chmod(0o755)
        (self.src / "tools").mkdir()
        (self.src / "tools/update_pgo_profiles.py").write_text("""
from pathlib import Path
import sys
assert sys.argv[1:] == ['--target=mac-arm', 'update',
                        '--gs-url-base=chromium-optimization-profiles/pgo_profiles']
Path('events').write_text('profile\\n')
sys.exit(1 if Path('offline').exists() else 0)
""")
        (self.root / "depot_tools").mkdir()
        for name in ("gn", "autoninja"):
            tool = self.root / "depot_tools" / name
            tool.write_text(f'#!/bin/sh\necho {name} "$@" >> events\n')
            tool.chmod(0o755)

    def build(self, *args, success=True):
        env = {"PATH": os.environ["PATH"], "HOME": str(self.root), "CB": str(self.root)}
        result = subprocess.run([self.root / "scripts/agent/engine-build", *args], env=env,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stderr)
        self.assertEqual(self.baseline.read_text(), "is_official_build=false\n")
        return (self.src / "events").read_text().splitlines()

    def test_standard_build_skips_profile_and_generation(self):
        self.assertEqual(self.build(), [f"autoninja -C {STANDARD} chrome_framework"])

    def test_candidate_inherits_baseline_and_keeps_targets(self):
        self.assertEqual(self.build("--optimized", "--", "-j", "4", "obj/base/base/alias.o"), [
            "profile",
            f'gn gen {OPTIMIZED} --args=import("//{STANDARD}/args.gn")',
            "is_official_build = true",
            "use_thin_lto = true",
            "chrome_pgo_phase = 2",
            f"autoninja -C {OPTIMIZED} -j 4 obj/base/base/alias.o",
        ])

    def test_missing_profile_stops_before_generation(self):
        (self.src / "offline").touch()
        self.assertEqual(self.build("--optimized", success=False), ["profile"])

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
