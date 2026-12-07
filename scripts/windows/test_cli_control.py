"""Portable CLI control-file discovery and token-file security checks."""
from pathlib import Path
import shutil
import subprocess
import unittest

REPO = Path(__file__).resolve().parents[2]
NODE = shutil.which("node")


@unittest.skipUnless(NODE, "requires Node for Cargo CLI runner")
class CliControlTests(unittest.TestCase):
    def test_endpoint_discovery_and_private_token_file(self):
        subprocess.run(
            [NODE, "scripts/cargo.mjs", "test", "--locked", "-p", "bay-cli", "control_file_security"],
            cwd=REPO / "apps/cli",
            check=True,
            capture_output=True,
        )
