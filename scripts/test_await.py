"""Check readiness, backoff and terminal conditions without real sleeps."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


AWAIT = Path(__file__).resolve().parent / "agent/await"


class Await(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        sleep = self.root / "sleep"
        sleep.write_text('#!/bin/sh\necho "$1" >> delays\n')
        sleep.chmod(0o755)

    def wait_for(self, *args):
        return subprocess.run(
            [AWAIT, "--quiet", *args], cwd=self.root, timeout=5, capture_output=True,
            env={**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}"},
        ).returncode

    def test_ready(self):
        self.assertEqual(self.wait_for("--", "true"), 0)
        self.assertFalse((self.root / "delays").exists())

    def test_backoff(self):
        self.assertEqual(self.wait_for("--", "sh", "-c", 'test -f delays && [ "$(wc -l < delays)" -ge 7 ]'), 0)
        self.assertEqual((self.root / "delays").read_text().split(), ["0.05", "0.1", "0.2", "0.5", "1", "2", "2"])

    def test_fixed_interval(self):
        self.assertEqual(self.wait_for("--every", "15", "--", "test", "-f", "delays"), 0)
        self.assertEqual((self.root / "delays").read_text().split(), ["15"])

    def test_fixed_interval_cannot_outlast_deadline(self):
        self.assertEqual(self.wait_for("--timeout", "3", "--every", "60", "--", "test", "-f", "delays"), 0)
        self.assertLessEqual(float((self.root / "delays").read_text()), 3)

    def test_timeout(self):
        self.assertEqual(self.wait_for("--timeout", "0", "--", "false"), 124)

    def test_producer_exited(self):
        child = subprocess.Popen(["true"])
        child.wait()
        self.assertEqual(self.wait_for("--pid", str(child.pid), "--", "false"), 3)
