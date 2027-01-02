#!/usr/bin/env python3
"""Install NNCore: copy //bay/core (//bay/filter is engine/shared's) and apply the macOS layer hooks."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import sys


def load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def chromium_src(here: Path, web_host: bool) -> Path:
    if env := os.environ.get("CHROMIUM_SRC"):
        return Path(env)
    if not web_host:
        if cb := os.environ.get("CB"):
            return Path(cb) / "chromium_git/chromium/src"
        lock = here.parent / "patches/build/mac-engine-lock.json"
        if lock.is_file():
            major = json.loads(lock.read_text())["chromium"].split(".")[0]
            return Path.home() / f"chromium-build-{major}/chromium_git/chromium/src"
    return Path.home() / "chromium-build/chromium_git/chromium/src"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--list-paths", action="store_true")
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    platform = os.environ.get("BAY_ENGINE_PLATFORM",
                              {"win32": "win", "darwin": "mac"}.get(sys.platform, "linux"))
    if platform not in ("mac", "win", "linux"):
        parser.error(f"unknown engine platform: {platform}")
    web_host = platform in ("win", "linux")
    hooks = load_module("bay_nncore_hooks", here / "hooks.py")
    if args.list_paths:
        if web_host:
            print(json.dumps([["bay/core", True]]))
        else:
            patched = sorted({path for path, _, _ in hooks.hooks()} |
                             {path for path, _, _, _ in hooks.layer_hooks()})
            print(json.dumps([["bay/core", True]] + [[p, False] for p in patched if not p.startswith("bay") and not p.endswith("/")]))
        return 0
    root = chromium_src(here, web_host)
    if not web_host:
        # Reject legacy or unprepared trees before syncing the installed layer.
        try:
            hooks.apply_embedding_hooks(root, check=True)
        except (OSError, ValueError) as error:
            print(error, file=sys.stderr)
            return 2
    module = load_module("bay_chromium_apply", here.parent / "chromium/apply.py")
    source, destination = here / "src/bay/core", root / "bay/core"
    if args.check:
        if module.differs(source, destination):
            print("drift: bay/core")
            return 1
        if not web_host and not hooks.check_layer_hooks(root):
            return 1
        return 0
    module.sync(source, destination)
    if not web_host:
        try:
            hooks.apply_layer_hooks(root)
        except (OSError, ValueError) as error:
            print(error, file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
