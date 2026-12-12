"""Exercise the offline builder against the compiled signer without a production key."""

import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import unittest

from catalog import ROOT, build


class CatalogTests(unittest.TestCase):
    def test_reproducible_catalog_and_pin_mismatch(self):
        executable = "plugin-release.exe" if os.name == "nt" else "plugin-release"
        signer = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug" / "examples" / executable
        with tempfile.TemporaryDirectory() as scratch:
            folder = Path(scratch)
            secret = folder / "seed"
            with secret.open("xb") as stream:
                secret.chmod(0o600)
                stream.write(secrets.token_bytes(32))
            pin = folder / "reviewed.pub"
            pin.write_bytes(subprocess.check_output([signer, "public-key", secret]) + b"\n")
            first, second = folder / "first", folder / "second"
            build(signer, secret, pin, first)
            build(signer, secret, pin, second)
            expected = {"publisher.pub", "dashboard.json", "dashboard.bayplugin", "tiling.json", "tiling.bayplugin"}
            self.assertEqual({item.name for item in first.iterdir()}, expected)
            for name in expected:
                self.assertEqual((first / name).read_bytes(), (second / name).read_bytes())
            with self.assertRaises(FileExistsError):
                build(signer, secret, pin, first)
            secret.write_bytes(secrets.token_bytes(32))
            with self.assertRaises(subprocess.CalledProcessError):
                build(signer, secret, pin, folder / "wrong")
            self.assertFalse((folder / "wrong").exists())


if __name__ == "__main__":
    unittest.main()
