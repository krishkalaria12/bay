#!/usr/bin/env python3
"""Stage the verified Chrome runtime, with the GPUI app linked into the browser, as the Windows app."""
import argparse
import importlib.util
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("fetch_engine", HERE / "fetch-engine.py")
fetch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fetch)
REPO = HERE.parents[1]
web_spec = importlib.util.spec_from_file_location("bay_web_artifacts", HERE / "web-artifacts.py")
web_artifacts = importlib.util.module_from_spec(web_spec)
web_spec.loader.exec_module(web_artifacts)
cli_spec = importlib.util.spec_from_file_location("build_cli", HERE.parent / "build-cli.py")
cli_bundle = importlib.util.module_from_spec(cli_spec)
cli_spec.loader.exec_module(cli_bundle)


def stage(engine, destination, cli_directory):
    manifest = fetch.verify(engine, fetch.engine.artifact_id("win"))
    runtime = engine / "runtime"
    for name in ("chrome.exe", fetch.engine.VERSION_ASSEMBLY, "chrome.dll", "chrome_elf.dll", "notification_helper.exe",
                 "resources.pak", "icudtl.dat"):
        if not (runtime / name).is_file():
            raise ValueError(f"Chrome engine runtime is missing {name}")
    if any(path.name.lower().startswith(("libcef", "nncore", "bootstrap")) for path in runtime.iterdir() if path.is_file()):
        raise ValueError("CEF runtime files are not supported by the Chrome desktop host")
    web_artifacts.check_gpui_files(runtime, web_artifacts.GPUI_RUNTIME["windows"])
    cli_bundle.validate(cli_directory, "win")
    if destination.exists():
        raise ValueError(f"{destination} already exists; use a fresh output directory to avoid stale runtime files")
    # All verification finishes before creating the app directory.
    shutil.copytree(runtime, destination)
    # Keep the Chrome target's binary unchanged except its browser-facing name.
    (destination / "chrome.exe").rename(destination / "Bay.exe")
    shutil.copy2(engine / "manifest.json", destination / "engine-manifest.json")
    web_artifacts.stage_content_blocker(REPO, destination)
    cli_bundle.stage(cli_directory, destination / "bay-cli", "win")
    web_artifacts.write_manifest(destination, manifest["id"])
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=pathlib.Path)
    parser.add_argument("--verify", type=pathlib.Path, help="verify a staged release")
    parser.add_argument("--output", type=pathlib.Path, default=REPO / "dist/windows-app")
    parser.add_argument("--cli-directory", type=pathlib.Path, help="reuse a verified CLI bundle instead of compiling it")
    parser.add_argument("--cli-version", help="CLI version, default: apps/cli/package.json")
    args = parser.parse_args()
    if args.verify:
        web_artifacts.verify_manifest(args.verify.resolve())
        print(f"Verified staged release: {args.verify}")
        return
    if args.engine is None:
        parser.error("--engine is required unless --verify is supplied")
    web_artifacts.fetch_content_blocker(REPO)
    with tempfile.TemporaryDirectory(prefix="bay-cli-") as directory:
        cli = args.cli_directory.resolve() if args.cli_directory else pathlib.Path(directory) / "bundle"
        if not args.cli_directory:
            cli_bundle.build(cli, "win", args.cli_version)
        stage(args.engine.resolve(), args.output.resolve(), cli)
    print(args.output / "Bay.exe")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
