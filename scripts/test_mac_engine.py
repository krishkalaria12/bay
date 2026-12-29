"""Offline checks for the macOS Stable checkout and build phases."""
import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("mac_engine", Path(__file__).with_name("mac_engine.py"))
engine = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(engine)


class DirectEngineTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.src = self.root / "src"
        self.state = self.root / ".bay-engine"

    def test_wrong_tag_never_checked_out_and_existing_head_preserved(self):
        origin = self.root / "upstream"
        origin.mkdir()
        engine.run(origin, "git", "init", "-q")
        engine.run(origin, "git", "-c", "user.name=Test", "-c", "user.email=test@example.com",
                   "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-qm", "fixture")
        engine.run(origin, "git", "tag", "159.0.0.1")
        pin = engine.git(origin, "rev-parse", "HEAD")
        with self.assertRaisesRegex(SystemExit, "Unexpected revision"):
            engine.checkout(self.src, origin.as_uri(), "0" * 40, "159.0.0.1")
        with self.assertRaises(subprocess.CalledProcessError):
            engine.git(self.src, "rev-parse", "--verify", "--quiet", "HEAD")
        engine.checkout(self.src, origin.as_uri(), pin, "159.0.0.1")
        with self.assertRaisesRegex(SystemExit, "Wrong revision"):
            engine.checkout(self.src, origin.as_uri(), "0" * 40)
        self.assertEqual(engine.git(self.src, "rev-parse", "HEAD"), pin)

    def test_baseline_preserves_media_and_keeps_optimizations_opt_in(self):
        args = subprocess.check_output(["bash", engine.BUILD / "mac-gn.sh"], text=True)
        flags = dict(line.split("=", 1) for line in args.splitlines())
        self.assertEqual(flags["target_cpu"], '"arm64"')
        self.assertEqual(flags["chrome_pgo_phase"], "0")
        self.assertEqual(flags["use_thin_lto"], "false")
        self.assertEqual(flags["enable_rlz"], "false")
        self.assertEqual(flags["proprietary_codecs"], "true")
        self.assertEqual(flags["enable_widevine"], "true")
        self.assertEqual(len(flags["alternate_cdm_storage_id_key"].strip('"')), 32)

    def test_optimized_only_and_standard_framework_selection(self):
        standard = engine.local_framework(self.src)
        self.assertEqual(standard.parent.name, "Release_GN_arm64")
        standard.mkdir(parents=True)
        optimized = self.src / "out/Release_GN_arm64_optimized" / standard.name
        optimized.mkdir(parents=True)
        (optimized / "Chromium Framework").touch()
        self.assertEqual(engine.local_framework(self.src), optimized)
        (standard / "Chromium Framework").touch()
        self.assertEqual(engine.local_framework(self.src), standard)

    def test_phases_and_repeat_generation(self):
        self.src.mkdir()
        with patch.object(engine, "run") as run:
            engine.prepare(self.root, self.src, "synced")
            calls = [c.args for c in run.call_args_list]
            self.assertEqual(Path(calls[0][1]).name, "apply-hooks.sh")
            self.assertEqual([c[-1] for c in calls[1:3]], ["patches", "domains"])
            self.assertEqual([c[3] for c in calls[3:6]], ["capture-base", "apply", "check"])
            self.assertEqual(calls[-1][1:4], ("gn", "gen", "--fail-on-unused-args"))
            self.assertEqual(self.state.read_text(), "ready")
            run.reset_mock()
            engine.prepare(self.root, self.src, "ready")
            self.assertEqual([c.args for c in run.call_args_list], calls[-3:])

    def test_interrupted_substitution_cannot_mark_source_ready(self):
        with patch.object(engine, "run", side_effect=OSError("interrupted")):
            with self.assertRaises(OSError):
                engine.prepare(self.root, self.src, "patches")
        self.assertEqual(self.state.read_text(), "applying-domains")

    def test_hooks_validate_all_files_before_writing_and_detect_drift(self):
        import runpy
        hooks = engine.REPO / "engine/nncore/hooks.py"
        fixtures = {}
        for relative, old, _ in runpy.run_path(str(hooks))["hooks"]():
            fixtures.setdefault(self.src / relative, []).append(old)
        for file, anchors in fixtures.items():
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("\n".join(anchors))
        first, last = next(iter(fixtures)), next(reversed(fixtures))
        original = first.read_bytes()
        last.write_text("upstream changed")
        cmd = [engine.sys.executable, hooks, self.src]
        self.assertNotEqual(subprocess.run(cmd, capture_output=True).returncode, 0)
        self.assertEqual(first.read_bytes(), original)
        last.write_text("\n".join(fixtures[last]))
        subprocess.run(cmd, check=True)
        contents = {path: path.read_bytes() for path in fixtures}
        subprocess.run(cmd, check=True)
        subprocess.run([*cmd, "--check"], check=True)
        self.assertEqual(contents, {path: path.read_bytes() for path in fixtures})
        first.write_bytes(original)
        self.assertNotEqual(subprocess.run([*cmd, "--check"], capture_output=True).returncode, 0)
        self.assertEqual(first.read_bytes(), original)
