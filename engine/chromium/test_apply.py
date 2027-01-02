"""The package overlay must be reproducible without editing the checkout source."""
import importlib.util
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]


def load_module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


apply = load_module("bay_chromium_apply_test", HERE / "apply.py")


def frozen_checkout(directory):
    """A copy of the overlay's inputs, so concurrent edits in a development checkout cannot look like an overlay
    regression: the copied engine/chromium, its page script and import headers, and where Chromium's tree goes."""
    checkout = directory / "checkout"
    here = checkout / "engine/chromium"
    shutil.copytree(HERE, here, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    page_script = checkout / "packages/chromium/macos/page_script.js"
    page_script.parent.mkdir(parents=True, exist_ok=True)
    page_script.write_bytes((REPO / "packages/chromium/macos/page_script.js").read_bytes())
    adblock = checkout / "crates/core/bay-adblock/include"
    adblock.mkdir(parents=True)
    shutil.copy2(REPO / "crates/core/bay-adblock/include/bay_adblock.h", adblock)
    shutil.copy2(REPO / "crates/core/bay-adblock/include/bay_blocker_hooks.h", adblock)
    lists = checkout / "crates/core/bay-lists/include"
    lists.mkdir(parents=True)
    shutil.copy2(REPO / "crates/core/bay-lists/include/bay_lists.h", lists)
    plugins = checkout / "crates/core/bay-plugins/include"
    plugins.mkdir(parents=True)
    shutil.copy2(REPO / "crates/core/bay-plugins/include/bay_plugins.h", plugins)
    imports = checkout / "crates/core/bay-import/include"
    imports.mkdir(parents=True)
    shutil.copy2(REPO / "crates/core/bay-import/include/bay_import.h", imports)
    root = directory / "chromium"
    return here, page_script, imports, root


class ChromiumLayerTests(unittest.TestCase):
    def test_package_overlay_is_idempotent_and_detects_drift(self):
        with tempfile.TemporaryDirectory(prefix="bay-apply-test-") as directory:
            here, page_script, imports, root = frozen_checkout(Path(directory))
            environment = dict(os.environ, CHROMIUM_SRC=str(root), BAY_ENGINE_PLATFORM="mac")
            command = [sys.executable, str(here / "apply.py")]
            subprocess.run(command, env=environment, check=True, capture_output=True)
            embedded = root / "chrome/browser/bay/desktop/page_script.g.h"
            expected_script = apply.compact_page_script(page_script.read_text(encoding="utf-8"))
            self.assertIn(expected_script, embedded.read_text(encoding="utf-8"))
            header = root / "chrome/browser/bay/desktop/bay_import.h"
            self.assertEqual(header.read_bytes(), (imports / "bay_import.h").read_bytes())
            self.assertFalse((root / "chrome/browser/bay/data").exists())
            # Now Playing shows this one for a page with no artwork; the notification helper wears the other.
            logos = [f"chrome/app/theme/chromium/{name}" for name in ("product_logo_256.png", "mac/app.icns")]
            paths = json.loads(subprocess.check_output([*command, "--list-paths"], env=environment))
            for logo in logos:
                self.assertEqual((root / logo).read_bytes(), (here / "assets/branding" / logo).read_bytes())
                self.assertIn([logo, False], paths)
            (root / logos[0]).write_bytes(b"chromium's logo")
            result = subprocess.run([*command, "--check"], env=environment, capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertIn(logos[0].encode(), result.stdout)
            subprocess.run(command, env=environment, check=True, capture_output=True)
            subprocess.run([*command, "--check"], env=environment, check=True, capture_output=True)
            if sys.platform != "win32":
                # The shell entry point installs the same layer, generated headers included.
                script = str(here / "apply.sh")
                subprocess.run([script, "--check"], env=environment, check=True, capture_output=True)
                subprocess.run([script], env=environment, check=True, capture_output=True)
                self.assertTrue(embedded.is_file() and header.is_file())
            header.write_text("drift\n")
            result = subprocess.run([*command, "--check"], env=environment, capture_output=True)
            self.assertEqual(result.returncode, 1)
            subprocess.run(command, env=environment, check=True, capture_output=True)
            subprocess.run([*command, "--check"], env=environment, check=True, capture_output=True)

    def test_windows_icons_are_owned_as_files_and_other_platforms_leave_them_alone(self):
        with tempfile.TemporaryDirectory(prefix="bay-icon-overlay-test-") as directory:
            here, _, _, root = frozen_checkout(Path(directory))
            environment = dict(os.environ, CHROMIUM_SRC=str(root), BAY_ENGINE_PLATFORM="win")
            command = [sys.executable, str(here / "apply.py")]
            untouched = root / "chrome/app/theme/chromium/win/incognito.ico"
            untouched.parent.mkdir(parents=True)
            untouched.write_bytes(b"upstream privacy icon")
            subprocess.run(command, env=environment, check=True, capture_output=True)
            expected = (here / "assets/windows/bay.ico").read_bytes()
            for path in apply.WINDOWS_ICONS:
                self.assertEqual((root / path).read_bytes(), expected)
            paths = json.loads(subprocess.check_output([*command, "--list-paths"], env=environment))
            for path in apply.WINDOWS_ICONS:
                self.assertIn([path, False], paths)
            modified = {path: (root / path).stat().st_mtime_ns for path in apply.WINDOWS_ICONS}
            subprocess.run(command, env=environment, check=True, capture_output=True)
            self.assertEqual(modified, {path: (root / path).stat().st_mtime_ns
                                       for path in apply.WINDOWS_ICONS})
            target = root / apply.WINDOWS_ICONS[0]
            target.write_bytes(b"drift")
            checked = subprocess.run([*command, "--check"], env=environment, capture_output=True)
            self.assertEqual(checked.returncode, 1)
            self.assertIn(apply.WINDOWS_ICONS[0].encode(), checked.stdout)
            for platform in ("mac", "linux"):
                environment["BAY_ENGINE_PLATFORM"] = platform
                subprocess.run(command, env=environment, check=True, capture_output=True)
                subprocess.run([*command, "--check"], env=environment, check=True, capture_output=True)
                self.assertEqual(target.read_bytes(), b"drift")
                paths = json.loads(subprocess.check_output([*command, "--list-paths"], env=environment))
                self.assertFalse(any(path in apply.WINDOWS_ICONS for path, _ in paths))
            environment["BAY_ENGINE_PLATFORM"] = "win"
            subprocess.run(command, env=environment, check=True, capture_output=True)
            subprocess.run([*command, "--check"], env=environment, check=True, capture_output=True)
            self.assertEqual(target.read_bytes(), expected)
            self.assertEqual(untouched.read_bytes(), b"upstream privacy icon")

    def test_engine_digest_tracks_production_code(self):
        engine = load_module("bay_engine_digest_test", REPO / "scripts/windows/engine.py")
        with tempfile.TemporaryDirectory(prefix="bay-digest-test-") as directory:
            original = engine.REPO
            engine.REPO = Path(directory)
            try:
                crate = engine.REPO / "crates/core/bay-adblock/src/lib.rs"
                crate.parent.mkdir(parents=True)
                crate.write_text("before")
                before = engine.source_digest("linux")
                crate.write_text("after")
                self.assertNotEqual(before, engine.source_digest("linux"))
                script = engine.REPO / "packages/chromium/macos/page_script.js"
                script.parent.mkdir(parents=True)
                script.write_text("before script")
                before = engine.source_digest("linux")
                script.write_text("after script")
                self.assertNotEqual(before, engine.source_digest("linux"))
                icon = engine.REPO / "engine/chromium/assets/windows/bay.ico"
                icon.parent.mkdir(parents=True)
                icon.write_bytes(b"before")
                before = engine.source_digest()
                icon.write_bytes(b"after")
                self.assertNotEqual(before, engine.source_digest())
            finally:
                engine.REPO = original

    def test_compact_page_script_strips_comments_and_preserves_inline_literals(self):
        sample = (
            "// leading comment\n"
            "\n"
            "  \t // indented comment\n"
            "  const re = /^https?:\\/\\//i;  \n"
            '\tconst url = "http://www.w3.org/1999/xhtml";\t\n'
            "  const tpl = `Track ${i + 1} // keep`;\n"
            "   \n"
        )
        self.assertEqual(
            apply.compact_page_script(sample),
            'const re = /^https?:\\/\\//i;\nconst url = "http://www.w3.org/1999/xhtml";\nconst tpl = `Track ${i + 1} // keep`;',
        )
        raw = (REPO / "packages/chromium/macos/page_script.js").read_text(encoding="utf-8")
        compacted = apply.compact_page_script(raw)
        self.assertLess(len(compacted), len(raw))
        self.assertIn("http://www.w3.org/1999/xhtml", compacted)
        self.assertIn("/^https?:\\/\\//i", compacted)
        self.assertIn("`Track ${i + 1}`", compacted)
        self.assertFalse(any(line.startswith("//") or not line for line in compacted.splitlines()))
        node = shutil.which("node")
        if node:
            check = subprocess.run(
                [node, "-e", f"new Function({json.dumps('return ' + compacted)})"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stderr)




if __name__ == "__main__":
    unittest.main()
