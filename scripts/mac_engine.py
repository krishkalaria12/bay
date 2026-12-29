"""Fetch a pinned Chromium tag and prepare BayEngine on macOS arm64."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

REPO = Path(__file__).resolve().parents[1]
PATCHES = REPO / "engine/patches"
BUILD = PATCHES / "build"
LOCK = BUILD / "mac-engine-lock.json"
CHROMIUM = "https://chromium.googlesource.com/chromium/src.git"
DEPOT = "https://chromium.googlesource.com/chromium/tools/depot_tools.git"
UNGOOGLED = "https://github.com/ungoogled-software/ungoogled-chromium.git"


def run(cwd, *args):
    subprocess.run(args, cwd=cwd, check=True)


def git(path, *args):
    return subprocess.check_output(["git", *args], cwd=path, text=True).strip()


def checkout(path, url, commit, tag=None):
    """Never reset a previous checkout, even when the selected milestone changed."""
    if not (path / ".git").is_dir():
        path.mkdir(parents=True, exist_ok=True)
        if any(path.iterdir()):
            raise SystemExit(f"Refusing to overwrite {path}")
        run(path, "git", "init", "-q")
        run(path, "git", "remote", "add", "origin", url)
    if git(path, "remote", "get-url", "origin").rstrip("/").removesuffix(".git") != url.removesuffix(".git"):
        raise SystemExit(f"Unexpected origin in {path}")
    if subprocess.run(["git", "rev-parse", "--verify", "--quiet", "HEAD"],
                      cwd=path, stdout=subprocess.DEVNULL).returncode:
        run(path, "git", "fetch", "--no-tags", "--depth=1", "origin",
            f"refs/tags/{tag}" if tag else commit)
        if git(path, "rev-parse", "FETCH_HEAD") != commit:
            raise SystemExit(f"Unexpected revision for {url} at {tag or commit}")
        run(path, "git", "checkout", "--detach", commit)
    if git(path, "rev-parse", "HEAD") != commit:
        raise SystemExit(f"Wrong revision in {path}. Select a fresh CB directory.")


def identity():
    digest = hashlib.sha256()
    for path in (LOCK, BUILD / "direct-privacy.py", BUILD / "domsub-keep-store.txt",
                 REPO / "engine/nncore/hooks.py"):
        digest.update(path.read_bytes())
    return digest.hexdigest()


def sync(root, src, pins):
    checkout(root / "depot_tools", DEPOT, pins["depotToolsCommit"])
    run(root, root / "depot_tools/ensure_bootstrap")
    checkout(root / "ungoogled", UNGOOGLED, pins["ungoogledCommit"], pins["ungoogledVersion"])
    checkout(src, CHROMIUM, pins["chromiumCommit"], pins["chromium"])
    config = src.parent / ".gclient"
    solution = dict(name="src", url=CHROMIUM + "@" + pins["chromium"], managed=False,
                    custom_deps={}, custom_vars={"checkout_pgo_profiles": False})
    data = f"solutions = {[solution]!r}\n"
    if config.exists() and config.read_text() != data:
        raise SystemExit(f"Refusing to replace {config}")
    config.write_text(data)
    run(src.parent, "gclient", "sync", "--no-history", "--nohooks", "-j", "6",
        "-r", "src@" + pins["chromiumCommit"])
    if git(src, "rev-parse", "HEAD") != pins["chromiumCommit"]:
        raise SystemExit("gclient changed the pinned Chromium revision")
    run(src.parent, "gclient", "runhooks")


def baseline_args():
    return subprocess.check_output(["bash", BUILD / "mac-gn.sh"], text=True)


def prepare(root, src, phase):
    state = root / ".bay-engine"
    stages = ("synced", "patches", "domains", "series", "ready")
    for stage in stages[stages.index(phase) + 1:-1]:
        if stage != "series":
            # Both privacy phases mutate files in place. A failed phase must
            # never be mistaken for a complete one or applied a second time.
            state.write_text("applying-" + stage)
            if stage == "patches":
                run(src, REPO / "engine/nncore/apply-hooks.sh", src)
            run(src, sys.executable, BUILD / "direct-privacy.py", "--src", src,
                "--ungoogled", root / "ungoogled", "--phase", stage)
        else:
            for command in ("capture-base", "apply"):
                run(src, sys.executable, PATCHES / "series.py", command, "--platform", "mac")
        state.write_text(stage)
    run(src, sys.executable, PATCHES / "series.py", "check", "--platform", "mac")
    run(src, sys.executable, REPO / "scripts/web-features.py", "check", "--src", src)
    out = Path("out/Release_GN_arm64")
    (src / out).mkdir(parents=True, exist_ok=True)
    (src / out / "args.gn").write_text(baseline_args())
    run(src, "gn", "gen", "--fail-on-unused-args", out)
    state.write_text("ready")


def local_framework(src):
    """Prefer the standard build when available, including when comparing builds."""
    name = "Chromium Framework.framework"
    standard = src / "out/Release_GN_arm64" / name
    optimized = src / "out/Release_GN_arm64_optimized" / name
    if not (standard / "Chromium Framework").is_file() and (optimized / "Chromium Framework").is_file():
        return optimized
    return standard


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_mutually_exclusive_group()
    commands.add_argument("--print-root", action="store_true", help="print the selected build directory")
    commands.add_argument("--print-framework", type=Path, metavar="SRC", help="locate a built macOS framework")
    commands.add_argument("--prepare", action="store_true", help="apply patches and generate the GN build")
    commands.add_argument("--verify", action="store_true", help="verify a prepared tree without syncing")
    args = parser.parse_args()
    if args.print_framework:
        print(local_framework(args.print_framework))
        return
    pins = json.loads(LOCK.read_text())
    default = Path.home() / ("chromium-build-" + pins["chromium"].split(".")[0])
    root = Path(os.environ.get("CB", default)).expanduser().resolve()
    if args.print_root:
        print(root)
        return
    src = root / "chromium_git/chromium/src"
    if (src / "cef").exists():
        parser.error(f"Legacy CEF checkout at {src}. Choose a fresh CB.")
    os.environ.update(CB=str(root), CHROMIUM_SRC=str(src), NN_REPO=str(REPO),
                      NN_SERIES_BASE=str(root / "series-base"),
                      PATH=str(root / "depot_tools") + os.pathsep + os.environ["PATH"],
                      DEPOT_TOOLS_UPDATE="0", DEPOT_TOOLS_METRICS="0")
    os.environ.setdefault("DEVELOPER_DIR", "/Applications/Xcode.app/Contents/Developer")
    state = root / ".bay-engine"
    signature = root / ".bay-engine-inputs"
    if not state.exists() and not args.verify:
        root.mkdir(parents=True, exist_ok=True)
        (root / ".metadata_never_index").touch()
        sync(root, src, pins)
        signature.write_text(identity())
        state.write_text("synced")
    if not signature.is_file() or signature.read_text() != identity():
        parser.error("BayEngine inputs changed or missing. Use a fresh CB and scripts/download-engine --prepare.")
    if not state.is_file():
        parser.error("BayEngine preparation state is missing.")
    phase = state.read_text()
    if phase not in ("synced", "patches", "domains", "series", "ready"):
        parser.error(f"Interrupted at {phase}. Preserve this tree and use a fresh CB.")
    for path, pin in ((src, "chromiumCommit"), (root / "depot_tools", "depotToolsCommit"),
                      (root / "ungoogled", "ungoogledCommit")):
        if git(path, "rev-parse", "HEAD") != pins[pin]:
            parser.error(f"Unexpected revision in {path}")
    version = dict(line.split("=", 1) for line in (src / "chrome/VERSION").read_text().splitlines())
    if ".".join(version[key] for key in ("MAJOR", "MINOR", "BUILD", "PATCH")) != pins["chromium"]:
        parser.error("Chromium version does not match the macOS lock.")
    if args.verify:
        args_file = src / "out/Release_GN_arm64/args.gn"
        if phase != "ready" or not args_file.is_file() or args_file.read_text() != baseline_args():
            parser.error("Run scripts/download-engine --prepare before building.")
    elif args.prepare:
        prepare(root, src, phase)
    print(f"BayEngine {pins['chromium']} in {root} ({state.read_text()})")


if __name__ == "__main__":
    main()
