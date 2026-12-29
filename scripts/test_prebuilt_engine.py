"""Exercise the production fetcher with a tiny archive and no network."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest


class EnginePinTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        script = Path("packages/chromium/scripts/fetch-engine.sh")
        self.fetch = self.root / script
        self.fetch.parent.mkdir(parents=True)
        shutil.copy(Path(__file__).resolve().parents[1] / script, self.fetch)
        self.table = self.fetch.parents[1] / "prebuilt-engines.tsv"
        self.exe = Path("Chromium Framework.framework/Versions/Current/Chromium Framework")
        source = self.root / self.exe
        source.parent.mkdir(parents=True)
        source.write_bytes(b"original")
        self.archive = self.root / "archive"
        with tarfile.open(self.archive, "w:xz") as tar:
            tar.add(source, arcname=str(self.exe))
        self.sha = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.row = ["a"*40, "engine-"+"a"*12, self.sha, "b"*40, "c"*40, "d"*64,
                    hashlib.sha256(source.read_bytes()).hexdigest()]
        for name, body in {
            "git": 'case "$*" in *status*) ;; *HEAD:engine|*' + "b"*40 +
                   ':engine) echo ' + "a"*40 + ';; *) exit 1;; esac',
            "lipo": "exit 0",
            "curl": 'while [ "$1" != -o ]; do shift; done; cp archive "$2"',
        }.items():
            tool = self.root / name
            tool.write_text("#!/bin/sh\n" + body + "\n")
            tool.chmod(0o755)

    def check_fetch(self, success=True):
        self.table.write_text("\t".join(self.row) + "\n")
        result = subprocess.run([self.fetch], cwd=self.root, capture_output=True, text=True,
                                env={"PATH": f"{self.root}:{os.environ['PATH']}"})
        self.assertEqual(result.returncode == 0, success, result.stderr)
        return Path(result.stdout.strip()).parent / self.exe

    def test_reextracts_and_rechecks_cache(self):
        exe = self.check_fetch()
        exe.write_bytes(b"modified")
        self.archive.unlink()
        self.assertEqual(self.check_fetch().read_bytes(), b"original")
        (self.root / "target/nncore/prebuilt" / (self.sha + ".tar.xz")).write_bytes(b"bad")
        self.check_fetch(False)

    def test_rejects_wrong_source_binary_and_partial_record(self):
        for i in (3, 6):
            saved = self.row[i]
            self.row[i] = "0" * len(saved)
            self.check_fetch(False)
            self.row[i] = saved
        self.row.pop()
        self.check_fetch(False)

    def test_legacy_archive_pin(self):
        self.row = self.row[:3]
        self.assertEqual(self.check_fetch().read_bytes(), b"original")
        self.row[2] = "0" * 64
        self.check_fetch(False)
