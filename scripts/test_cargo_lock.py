"""Exercise the macOS Cargo lock in isolation without starting a Rust build."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest


LOCKED = Path(__file__).resolve().parent / "agent/locked"


@unittest.skipUnless(shutil.which("lockf"), "requires macOS lockf")
class CargoLockTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.env = dict(os.environ, NN_LOCK_ROOT=temp.name)
        self.env.pop("CARGO_BUILD_JOBS", None)

    def invoke(self, *args):
        return subprocess.run([LOCKED, "cargo", "--wait", "1", "--", *args], cwd=self.root,
                              env=self.env, capture_output=True, text=True, timeout=10)

    def test_child_status_is_not_lock_contention(self):
        for code in (77, 76):
            result = self.invoke("sh", "-c", f"echo ran; exit {code}")
            self.assertEqual(result.stdout.split(), ["ran"])
            self.assertEqual(result.returncode, code)

    def test_budget_and_nested_command_status(self):
        result = self.invoke(LOCKED, "cargo", "--", "sh", "-c", 'echo "$CARGO_BUILD_JOBS"; exit 101')
        self.assertEqual(result.returncode, 101, result.stderr)
        self.assertEqual(result.stdout.strip(), "4")
        self.env["CARGO_BUILD_JOBS"] = "2"
        self.assertEqual(self.invoke("printenv", "CARGO_BUILD_JOBS").stdout.strip(), "2")

    def test_other_worktree_waits_then_acquires_after_release(self):
        other = self.root / "other checkout"
        other.mkdir()
        command = 'touch ready; while [ ! -e done ]; do sleep 0.1; done'
        with subprocess.Popen([LOCKED, "cargo", "--", "sh", "-c", command], cwd=other, env=self.env) as first:
            try:
                deadline = time.monotonic() + 5
                while not (other / "ready").exists():
                    self.assertIsNone(first.poll())
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(0.05)
                blocked = self.invoke("touch", "started")
                self.assertEqual(blocked.returncode, 75, blocked.stderr)
                self.assertFalse((self.root / "started").exists())
            finally:
                (other / "done").touch()
                first.wait(timeout=5)
        self.assertEqual(self.invoke("true").returncode, 0)

    def test_stale_holder_and_terminated_child_release_the_lock(self):
        stem = self.root / f"nn-cargo-{os.getuid()}"
        stem.with_suffix(".lock").mkdir()
        stem.with_suffix(".holder").write_text("pid 99999999 exited\n")
        self.assertEqual(self.invoke("sh", "-c", "kill -TERM $$").returncode, 143)
        self.assertEqual(self.invoke("true").returncode, 0)
