"""Exercise offline release packaging without contacting list providers."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

PACKAGE = Path(__file__).resolve().parents[1] / "packages/chromium"


class FilterListTests(unittest.TestCase):
    def test_security_feeds_keep_the_last_valid_copy(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "scripts").mkdir()
            (root / "macos").mkdir()
            script = root / "scripts/filter-lists.sh"
            shutil.copy2(PACKAGE / "scripts/filter-lists.sh", script)
            incoming = root / "incoming"
            feeds = ["curben-phishing", "urlhaus-1"]
            catalogue = {"lists": [
                {"id": name, "defaultOn": True, "urls": [incoming.as_uri()]} for name in feeds
            ]}
            (root / "macos/filter_lists.json").write_text(json.dumps(catalogue))
            cached = [root / f"vendor/filter-lists/{name}.txt" for name in feeds]

            def package(body, expected=None):
                incoming.write_text(body)
                for path in cached:
                    if path.exists():
                        os.utime(path, (1, 1))
                result = subprocess.run(["bash", script, "--strict"], capture_output=True, text=True)
                self.assertEqual(result.returncode, int(expected is None), result.stderr)
                for path in cached:
                    self.assertEqual(path.read_text() if path.exists() else None, expected)

            def feed(day):
                return f"! Updated: 2026-12-{day}T00:00:00Z\n||blocked.example^$all\n"

            package("! Updated: 2026-12-22T00:00:00Z\n")
            package(feed(22), feed(22))
            package(feed(21), feed(22))
            package("Service unavailable", feed(22))
            package(feed(23), feed(23))
