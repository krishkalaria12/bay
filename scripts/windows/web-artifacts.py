"""Validate the staged app: a GPUI build's runtime files and its release manifest."""
from __future__ import annotations

import importlib.util
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import posixpath
import urllib.parse

_cli_spec = importlib.util.spec_from_file_location("build_cli", pathlib.Path(__file__).resolve().parents[1] / "build-cli.py")
_cli_bundle = importlib.util.module_from_spec(_cli_spec)
_cli_spec.loader.exec_module(_cli_bundle)

APP_MANIFEST = "app-manifest.json"
# What the GPUI browser build (scripts/engine.py) needs beside its executable, on top of what each
# platform's staging already requires: the scale and locale resources, V8's snapshot, and the GPU fallbacks (ANGLE and
# SwiftShader) that pages, and GPUI's own renderer, start on when the hardware path fails. Linux's bundled Vulkan loader
# is the one GPUI's renderer opens through bay-wrapper's library path. Codecs are compiled into the browser binary.
GPUI_RUNTIME = {
    "windows": ("chrome_100_percent.pak", "chrome_200_percent.pak", "v8_context_snapshot.bin", "locales/en-US.pak",
                "libEGL.dll", "libGLESv2.dll", "d3dcompiler_47.dll", "vk_swiftshader.dll", "vk_swiftshader_icd.json"),
    "linux": ("chrome_100_percent.pak", "chrome_200_percent.pak", "v8_context_snapshot.bin", "locales/en-US.pak",
              "libEGL.so", "libGLESv2.so", "libvulkan.so.1", "libvk_swiftshader.so", "vk_swiftshader_icd.json",
              "xdg-mime"),
}
# The staged browser executable and helpers each platform's staging renames or adds.
GPUI_APP = {"windows": ("Bay.exe", "chrome.dll", "chrome_elf.dll", "notification_helper.exe", "resources.pak",
                        "icudtl.dat", "bay-cli/bay.exe", "bay-cli/manifest.json"),
            "linux": ("bay", "bay-wrapper", "chrome-sandbox", "chrome_crashpad_handler", "resources.pak",
                      "icudtl.dat", "xdg-settings", "bay-cli/bay", "bay-cli/manifest.json")}


def digest(path):
    result = hashlib.sha256()
    with pathlib.Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(chunk)
    return result.hexdigest()


def local_reference(reference, parent=""):
    parsed = urllib.parse.urlsplit(reference)
    if parsed.scheme or parsed.netloc:
        raise ValueError(f"application file must be local: {reference}")
    path = urllib.parse.unquote(parsed.path)
    if not path or "\\" in path or ":" in path or "\0" in path:
        raise ValueError(f"invalid application file path: {reference}")
    # URL resolution permits parent traversal within the bundle, but never out.
    path = posixpath.normpath(path.lstrip("/") if path.startswith("/") else posixpath.join(parent, path))
    if path in (".", "..") or path.startswith("../"):
        raise ValueError(f"application file escapes its directory: {reference}")
    return path


def git_bash():
    """Git's bash: on Windows, plain `bash` can be WSL's."""
    if sys.platform != "win32":
        return "bash"
    return str(pathlib.Path(shutil.which("git")).resolve().parents[1] / "bin/bash.exe")


def fetch_content_blocker(repository):
    """The default filter lists and the pinned scriptlet resources, as scripts/gpui/build-app.sh gets them on macOS."""
    scripts = repository / "packages/chromium/scripts"
    # Git Bash has no unzip; blocker-resources.sh extracts with this Python instead.
    env = {**os.environ, "PYTHON": pathlib.Path(sys.executable).as_posix()}
    for script in ("filter-lists.sh", "blocker-resources.sh"):
        subprocess.run([git_bash(), (scripts / script).as_posix()], cwd=repository, check=True, env=env)
    compile_stand_in(repository)


def compile_stand_in(repository):
    """An engine of those lists, already compiled: a new profile blocks with it while its own compiles."""
    package = repository / "packages/chromium"
    subprocess.run(["cargo", "run", "--locked", "--profile", "app", "--package", "bay-lists", "--example",
                    "stand-in-engine", "--", package / "vendor/filter-lists", package / "macos/filter_lists.json"],
                   cwd=repository, check=True)


def stage_content_blocker(repository, destination):
    """Files the blocker reads beside the binary: webui/content_blocker.cc's ContentBlocker folder."""
    package = repository / "packages/chromium"
    target = destination / "ContentBlocker"
    target.mkdir(parents=True)
    shutil.copy2(package / "macos/filter_lists.json", target)
    resources = package / "vendor/blocker-resources"
    if resources.is_dir():
        for path in resources.iterdir():
            if path.is_file() and not path.name.startswith("."):
                shutil.copy2(path, target)
    lists = sorted((package / "vendor/filter-lists").glob("*.txt"))
    if lists:
        (target / "FilterLists").mkdir()
        for path in lists:
            shutil.copy2(path, target / "FilterLists")
        for name in ("engine.dat", "engine.json"):
            if (package / "vendor/filter-lists" / name).is_file():
                shutil.copy2(package / "vendor/filter-lists" / name, target / "FilterLists")


def check_gpui_files(directory, names):
    """Every file a GPUI payload needs is present."""
    directory = pathlib.Path(directory)
    missing = [name for name in names if not (directory / name).is_file()]
    if missing:
        raise ValueError("the GPUI runtime is missing " + ", ".join(missing))


def write_manifest(directory, engine_id, platform="windows"):
    directory = pathlib.Path(directory)
    check_gpui_files(directory, (*GPUI_APP[platform], *GPUI_RUNTIME[platform]))
    _cli_bundle.validate(directory / "bay-cli", "win" if platform == "windows" else "linux")
    manifest = {"schemaVersion": 1, "engineId": engine_id, "platform": platform, "architecture": "x64", "runtime": "gpui"}
    manifest["files"] = {path.relative_to(directory).as_posix(): digest(path) for path in sorted(directory.rglob("*"))
                         if path.is_file() and path.relative_to(directory).as_posix() != APP_MANIFEST}
    (directory / APP_MANIFEST).write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return manifest


def verify_manifest(directory):
    directory = pathlib.Path(directory)
    manifest = json.loads((directory / APP_MANIFEST).read_text(encoding="utf-8"))
    if manifest.get("schemaVersion") != 1:
        raise ValueError("unsupported application manifest schema")
    names = {path.relative_to(directory).as_posix() for path in directory.rglob("*") if path.is_file()}
    if names != {*manifest["files"], APP_MANIFEST}:
        raise ValueError("application files do not match the release manifest")
    for name, checksum in manifest["files"].items():
        if local_reference(name) != name or digest(directory / name) != checksum:
            raise ValueError(f"application checksum mismatch: {name}")
    if manifest.get("runtime") != "gpui":
        raise ValueError(f"unsupported application runtime: {manifest.get('runtime')}")
    platform = manifest.get("platform")
    if platform not in GPUI_APP:
        raise ValueError(f"unsupported application platform: {platform}")
    check_gpui_files(directory, (*GPUI_APP[platform], *GPUI_RUNTIME[platform]))
    _cli_bundle.validate(directory / "bay-cli", "win" if platform == "windows" else "linux")
    return manifest
