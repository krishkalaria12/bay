"""Build the embedded catalog with an external signing key and a reviewed public pin."""

import argparse
import base64
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
PLUGINS = ("dashboard", "tiling")


def build(signer: Path, seed: Path, pin: Path, output: Path) -> None:
    if output.exists():
        raise FileExistsError("Select a new catalog directory")
    if seed.resolve().is_relative_to(ROOT):
        raise ValueError("Store signing keys outside the checkout")
    public = pin.read_bytes().strip()
    if len(public) != 44 or len(base64.b64decode(public, validate=True)) != 32:
        raise ValueError("Expected a pinned base64 Ed25519 public key")
    with tempfile.TemporaryDirectory(dir=output.parent) as staging:
        directory = Path(staging)
        result = directory / "catalog"
        result.mkdir()
        (result / "publisher.pub").write_bytes(public)
        for plugin in PLUGINS:
            source = ROOT / "docs" / "plugins" / plugin
            release = directory / plugin
            subprocess.run(
                [
                    signer.resolve(strict=True),
                    "sign",
                    seed,
                    result / "publisher.pub",
                    "bay",
                    source,
                    release,
                    ">=0.1.0",
                    "0.1.0",
                    "macos,windows,linux",
                    f"embedded:{plugin}",
                ],
                check=True,
            )
            for suffix in (".bayplugin", ".json"):
                item = release / (plugin + suffix)
                item.rename(result / item.name)
        result.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("signer", "seed", "pin", "output"):
        parser.add_argument(name, type=Path)
    build(**vars(parser.parse_args()))
