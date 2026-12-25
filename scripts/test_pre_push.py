"""Exercise the real pre-push selection against diverging Git histories."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


HOOK = Path(__file__).resolve().parents[1] / ".githooks/pre-push"


class PrePush(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "test@example.org")
        self.git("config", "user.name", "Test")
        self.git("config", "core.hooksPath", "/dev/null")
        self.git("config", "commit.gpgSign", "false")
        self.commit("README.md")
        self.git("branch", "topic")
        self.commit("Cargo.lock")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.git("switch", "-q", "topic")
        for name in ["node_modules/.bin/oxlint", "node_modules/.bin/oxfmt", ".cargo/bin/cargo"]:
            tool = self.root / name
            tool.parent.mkdir(parents=True, exist_ok=True)
            tool.write_text('#!/bin/sh\necho "$1" >> calls\n')
            tool.chmod(0o755)

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.root, check=True)

    def commit(self, name):
        (self.root / name).write_text("change")
        self.git("add", name)
        self.git("commit", "-qm", "test: add fixture")

    def checks(self):
        subprocess.run([HOOK], cwd=self.root, env={**os.environ, "HOME": str(self.root)}, check=True)
        calls = (self.root / "calls").read_text().splitlines()
        self.assertEqual(calls[:3], ["--deny-warnings", "--check", "fmt"])
        return calls[3:]

    def test_main_only_rust_change(self):
        self.commit("notes.md")
        self.assertEqual(self.checks(), [])

    def test_same_rust_change_on_both_branches(self):
        self.commit("notes.md")
        self.commit("Cargo.lock")
        self.assertIn("clippy", self.checks())

    def test_existing_upstream(self):
        self.commit("Cargo.toml")
        self.git("branch", "published")
        self.git("branch", "-q", "--set-upstream-to=published")
        self.commit("notes.md")
        self.assertEqual(self.checks(), [])

    def test_missing_base(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.assertIn("clippy", self.checks())
