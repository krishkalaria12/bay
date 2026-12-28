#!/usr/bin/env python3
"""Bay's changes to the CEF/Chromium tree, in the order `series` gives.

  series.py apply [--phase cef|chromium|layer]   apply to the tree; skips what is already applied
  series.py check [--keep DIR]                   apply the whole series to a scratch copy of the base and
                                                 compare the result with the tree, byte for byte
  series.py capture-base [--phase cef|chromium]  record the files the series touches as they are now (run
                                                 just before applying that phase to a fresh or rebased tree)
  series.py refresh                              bring a built tree up to the series after a step changed: write
                                                 each touched file the series leaves differently, and put back
                                                 the base of each file no step touches any more
  series.py materialize --until NAME DIR         the touched files as the series leaves them after NAME (to
                                                 remake a patch: edit there, diff against --until the line above)
  series.py files                                every path the series touches, by step

The base is the tree as CEF's own patches, ungoogled-chromium and domain substitution leave it, before any line of
`series`: ~/chromium-build/series-base (NN_SERIES_BASE), one file per touched path, relative to chromium/src (CEF's
files under cef/). `check` exits 0 when every step applies strictly (git apply: no fuzz) and the result equals the
tree; 1 with a report otherwise. It writes nothing outside its scratch directory.

Environment: CHROMIUM_SRC (default ~/chromium-build/chromium_git/chromium/src), NN_SERIES_BASE.
"""

import argparse
import filecmp
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
SRC = os.environ.get("CHROMIUM_SRC", os.path.expanduser("~/chromium-build/chromium_git/chromium/src"))
BASE = os.environ.get("NN_SERIES_BASE", os.path.expanduser("~/chromium-build/series-base"))


class Step:
    def __init__(self, kind, name, line, platforms="all"):
        self.kind, self.name, self.line = kind, name, line
        self.platforms = platforms
        self.target = None  # read_series sets the platform being built.

    def __repr__(self):
        return f"{self.kind} {self.name}"

    @property
    def patch(self):
        return os.path.join(HERE, self.name)

    @property
    def root(self):
        """Where the step's paths are relative to, inside a tree."""
        return "cef" if self.kind == "cef" else ""

    def created(self):
        """Paths (relative to chromium/src) the step's patch creates: they aren't in the tree before it."""
        if self.kind not in ("cef", "chromium"):
            return set()
        out, new = set(), False
        for line in Path(self.patch).read_text(encoding="utf-8", errors="surrogateescape").splitlines():
            if line.startswith("--- "):
                new = line.strip() == "--- /dev/null"
            m = re.match(r"^\+\+\+ (?:b/)?(\S+)", line)
            if m and new:
                out.add(os.path.join(self.root, m.group(1)))
        return out

    def paths(self):
        """(path relative to chromium/src, is_dir) for everything the step writes."""
        if self.kind in ("cef", "chromium"):
            out = []
            for line in Path(self.patch).read_text(encoding="utf-8", errors="surrogateescape").splitlines():
                m = re.match(r"^\+\+\+ (?:b/)?(\S+)", line)
                if m and m.group(1) != "/dev/null":
                    out.append((os.path.join(self.root, m.group(1)), False))
            return dedupe(out)
        return layer_paths(os.path.join(REPO, self.name), self.target)


def dedupe(items):
    seen, out = set(), []
    for item in items:
        if item not in seen:
            seen.add(item)
            out.append(item)
    return out


def layer_paths(layer, target=None):
    """What a layer's apply.sh writes: the directories it mirrors from <layer>/src (copied whole) and each
    Chromium file it hooks (`"$src/<path>"`)."""
    portable = os.path.join(layer, "apply.py")
    if os.path.isfile(portable):
        result = run([sys.executable, portable, "--list-paths"], REPO,
                     dict(os.environ, BAY_ENGINE_PLATFORM=target or host_platform()), check=True)
        return [tuple(item) for item in json.loads(result.stdout)]
    script = open(os.path.join(layer, "apply.sh")).read()
    out = []
    m = re.search(r"^owned=\(([^)]*)\)", script, re.M)
    dirs = m.group(1).split() if m else []
    for path in re.findall(r'"\$src/([A-Za-z0-9_./-]+)"', script):
        path = path.rstrip("/")  # "$src/bay/" (an rsync target) is the directory "bay"
        if os.path.isdir(os.path.join(layer, "src", path)):
            dirs.append(path)
        else:
            out.append((path, False))
    return dedupe([(d, True) for d in dirs] + out)


def host_platform():
    return "win" if sys.platform == "win32" else "mac" if sys.platform == "darwin" else "linux"


DESKTOP = ("mac", "win", "linux")
PLATFORMS = (*DESKTOP, "android")


def selects(platforms, target):
    """Whether a step for `platforms` (a series column) goes into `target`'s tree. `all` means every desktop."""
    if platforms == "all":
        return target in DESKTOP
    return target in platforms.split(",")


def read_series(target=None):
    """The steps in order: every one, or only those `target` takes."""
    supported = set(PLATFORMS)
    if target is not None and target not in supported:
        sys.exit(f"unknown series platform: {target}")
    steps = []
    for n, raw in enumerate(Path(HERE, "series").read_text(encoding="utf-8").splitlines(), 1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        fields = line.split()
        if len(fields) != 3:
            sys.exit(f"series:{n}: expected `cef|chromium|layer all|mac|win|linux|android[,platform...] <name>`: {raw.rstrip()}")
        kind, platforms, name = fields
        selected = platforms.split(",")
        if (kind not in ("cef", "chromium", "layer") or
                (platforms != "all" and not set(selected) <= supported) or
                len(selected) != len(set(selected))):
            sys.exit(f"series:{n}: invalid kind or platform: {raw.rstrip()}")
        step = Step(kind, name, n, platforms)
        step.target = target or host_platform()
        if kind != "layer" and not os.path.isfile(step.patch):
            sys.exit(f"series:{n}: no such patch {name}")
        if kind == "layer" and not any(os.path.isfile(os.path.join(REPO, name, f"apply.{extension}")) for extension in ("sh", "py")):
            sys.exit(f"series:{n}: no {name}/apply.sh")
        steps.append(step)
    names = [s.name for s in steps if s.kind != "layer"]
    unlisted = sorted(set(f for f in os.listdir(HERE) if f.endswith(".patch")) - set(names))
    if unlisted:
        sys.exit("patches missing from series: " + ", ".join(unlisted))
    return [step for step in steps if target is None or selects(step.platforms, target)]


def layer_command(step):
    layer = os.path.join(REPO, step.name)
    script = os.path.join(layer, "apply.py")
    if os.path.isfile(script):
        return [sys.executable, script]
    if sys.platform == "win32":
        sys.exit(f"{step.name}: a cross-platform apply.py is required on Windows")
    return [os.path.join(layer, "apply.sh")]


def run(cmd, cwd, env=None, check=False):
    p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    if check and p.returncode:
        sys.exit(f"{' '.join(cmd)} (in {cwd}): {p.stderr or p.stdout}")
    return p


def normalize_windows_patch_files(step, tree):
    # CEF's Windows patcher can leave CRLF in a file even with autocrlf off.
    # Use the patches' LF bytes in both the live tree and scratch replay, so
    # strict validation sees the same input as application. Never touch layers
    # or binary files, or alter the recorded pre-patch baseline.
    if step.kind not in ("cef", "chromium") or step.target != "win":
        return
    for relative, _ in step.paths():
        path = Path(tree, relative)
        if path.is_file():
            content = path.read_bytes()
            if b"\r\n" in content and b"\0" not in content:
                path.write_bytes(content.replace(b"\r\n", b"\n"))


def apply_step(step, tree, strict=True):
    """Applies one step to `tree` (a chromium/src or a scratch copy of its touched files). Returns an error or
    None. strict: git apply (exact context, offsets allowed, no fuzz)."""
    if step.kind == "layer":
        env = dict(os.environ, CHROMIUM_SRC=tree, BAY_ENGINE_PLATFORM=step.target)
        p = run(layer_command(step), REPO, env)
        return None if p.returncode == 0 else (p.stderr or p.stdout).strip()
    normalize_windows_patch_files(step, tree)
    cwd = os.path.join(tree, step.root)
    p = run(["git", "apply", "--whitespace=nowarn", step.patch], cwd)
    if p.returncode == 0:
        return None
    if strict:
        return p.stderr.strip()
    # Dry run first: on a tree where the patch is partly in already (later patches moved its context), a real run
    # would skip those hunks and apply the rest a second time.
    p = run(["patch", "-p1", "--forward", "--dry-run", "-s", "-i", step.patch], cwd)
    if p.returncode != 0:
        return (p.stdout + p.stderr).strip()
    p = run(["patch", "-p1", "--forward", "-s", "-i", step.patch], cwd)
    return None if p.returncode == 0 else (p.stdout + p.stderr).strip()


def reverses(step, tree):
    cwd = os.path.join(tree, step.root)
    return run(["git", "apply", "--check", "-R", step.patch], cwd).returncode == 0 or \
        run(["patch", "-p1", "--dry-run", "-R", "-s", "-f", "-i", step.patch], cwd).returncode == 0


def is_applied(step, tree, later=()):
    """Whether `step` is in `tree`. `later` are the steps after it in series, applied or not."""
    if step.kind == "layer":
        p = run([*layer_command(step), "--check"], REPO, dict(os.environ, CHROMIUM_SRC=tree, BAY_ENGINE_PLATFORM=step.target))
        return p.returncode == 0
    if reverses(step, tree):
        return True
    # A later step that edits the same files hides this one from a reverse check: chromium-branding.patch creates
    # BRANDING and the Linux branding patch rewrites it. Undo the later steps that share files, on a scratch copy.
    paths = {path for path, _ in step.paths()}
    overlapping = []
    for other in later:
        if other.kind != "layer" and other.root == step.root and paths & {path for path, _ in other.paths()}:
            overlapping.append(other)
            paths |= {path for path, _ in other.paths()}
    if not overlapping:
        return False
    with tempfile.TemporaryDirectory(prefix="nn-applied-") as scratch:
        for path in paths:
            copy_path(tree, scratch, path, False)
        for other in reversed(overlapping):
            # A later step that isn't in the tree doesn't reverse; it leaves the copy as it is.
            run(["git", "apply", "-R", "--whitespace=nowarn", other.patch], os.path.join(scratch, other.root))
        return reverses(step, scratch)


def phase_of(step):
    """Step 2 applies CEF's tree; step 4 (after ungoogled and domain substitution) the rest."""
    return "cef" if step.kind == "cef" else "chromium"


def touched(steps):
    out = []
    for step in steps:
        out.extend(step.paths())
    return dedupe(out)


def copy_path(src_root, dst_root, path, is_dir, missing_ok=True):
    src, dst = os.path.join(src_root, path), os.path.join(dst_root, path)
    if is_dir:
        if os.path.isdir(src):
            shutil.copytree(src, dst, symlinks=True, dirs_exist_ok=True)
        return
    if not os.path.exists(src):
        if missing_ok:
            return
        sys.exit(f"missing {src}")
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copy2(src, dst)


def base_from_git(path, out):
    """A touched file the base doesn't have (a hook added after the base was captured): the checkout's own
    git HEAD, right when nothing upstream (CEF's patches, ungoogled, domain substitution) changes it."""
    repo, rel = (os.path.join(SRC, "cef"), path[4:]) if path.startswith("cef/") else (SRC, path)
    p = subprocess.run(["git", "show", f"HEAD:{rel}"], cwd=repo, capture_output=True)
    if p.returncode:
        return False
    os.makedirs(os.path.dirname(os.path.join(out, path)), exist_ok=True)
    open(os.path.join(out, path), "wb").write(p.stdout)
    return True


# Commands


def cmd_files(args):
    for step in read_series(args.platform):
        print(f"{step}:")
        for path, is_dir in step.paths():
            print(f"  {path}{'/' if is_dir else ''}")


def cmd_apply(args):
    steps = read_series(args.platform)
    for index, step in enumerate(steps):
        if args.phase and phase_of(step) != args.phase:
            continue
        normalize_windows_patch_files(step, SRC)
        if step.kind != "layer" and is_applied(step, SRC, steps[index + 1:]):
            print(f"already applied {step.name}")
            continue
        error = apply_step(step, SRC, strict=False)
        if error:
            sys.exit(f"error: {step} does not apply:\n{error}")
        print(f"applied {step}")


def cmd_capture_base(args):
    steps = [s for s in read_series(args.platform) if not args.phase or phase_of(s) == args.phase]
    created = set().union(*(s.created() for s in steps))
    # Not a layer's own directory, or a file a patch adds: absent before the series.
    paths = [path for path, is_dir in touched(steps) if not is_dir and path not in created and
             (args.force or not os.path.exists(os.path.join(BASE, path)))]
    missing = [path for path in paths if not os.path.exists(os.path.join(SRC, path))]
    if missing:
        sys.exit(f"nothing captured, missing from {SRC}:\n" + "\n".join(missing))
    for path in paths:
        copy_path(SRC, BASE, path, False)
    print(f"captured {len(paths)} files into {BASE}")


def materialize(steps, out, until=None, report=None):
    """Copies the base into `out` and applies `steps` in order (stopping after `until`). Returns errors."""
    paths = touched(steps)
    for path, is_dir in paths:
        if is_dir:
            continue
        if os.path.exists(os.path.join(BASE, path)):
            copy_path(BASE, out, path, False)
        elif base_from_git(path, out):
            print(f"note: {path} isn't in the base; using the checkout's git HEAD (capture-base it before hooking it)")
    errors = []
    for step in steps:
        error = apply_step(step, out, strict=True)
        if error:
            errors.append(f"{step} (series:{step.line}) does not apply cleanly:\n    " + error.replace("\n", "\n    "))
            apply_step(step, out, strict=False)  # Keep going to report every problem.
        elif report:
            report(f"ok  {step}")
        if until and step.name == until:
            break
    return errors


def cmd_materialize(args):
    steps = read_series(args.platform)
    if args.until not in [s.name for s in steps]:
        sys.exit(f"{args.until} isn't in series")
    os.makedirs(args.dir, exist_ok=True)
    errors = materialize(steps, args.dir, until=args.until)
    print("\n".join(errors) or f"{args.dir}: the touched files after {args.until}")
    return 1 if errors else 0


def cmd_check(args):
    if not os.path.isdir(BASE):
        sys.exit(f"no base at {BASE}: run `series.py capture-base` on a tree before its series is applied")
    steps = read_series(args.platform)
    scratch = args.keep or tempfile.mkdtemp(prefix="nn-series-")
    os.makedirs(scratch, exist_ok=True)
    try:
        errors = materialize(steps, scratch, report=print if args.verbose else None)
        differ = []
        for path, is_dir in touched(steps):
            a, b = os.path.join(scratch, path), os.path.join(SRC, path)
            if is_dir:
                cmp = filecmp.dircmp(a, b) if os.path.isdir(a) and os.path.isdir(b) else None
                if cmp is None or tree_differs(cmp):
                    differ.append(path + "/")
            elif os.path.exists(a) != os.path.exists(b) or (os.path.exists(a) and not filecmp.cmp(a, b, shallow=False)):
                differ.append(path)
        for path in differ:
            errors.append(f"{path}: the series doesn't reproduce the tree's file"
                          f"\n    diff -u {os.path.join(scratch, path)} {os.path.join(SRC, path)}")
        files = sum(1 for p, d in touched(steps))
        if errors:
            print("\n".join(errors))
            print(f"FAIL: {len(steps)} steps, {files} paths, {len(errors)} problems (scratch kept: {scratch})")
            args.keep = scratch
            return 1
        print(f"OK: {len(steps)} steps apply in order to the base and reproduce the tree's {files} touched paths")
        return 0
    finally:
        if not args.keep:
            shutil.rmtree(scratch, ignore_errors=True)


def cmd_refresh(args):
    """A saved tree carries the series it was built with. A step whose patch changed since then neither applies
    nor reverses there, so write the files as the series leaves them now; files the series no longer touches go
    back to the base. Only files that differ are written, so the next build recompiles only what they feed. Each
    written file takes the current time: a copy keeps its source's, which ninja would read as older than the
    objects built from the old contents."""
    if not os.path.isdir(BASE):
        sys.exit(f"no base at {BASE}: run `series.py capture-base` on a tree before its series is applied")
    steps = read_series(args.platform)
    with tempfile.TemporaryDirectory(prefix="nn-refresh-") as scratch:
        errors = materialize(steps, scratch)
        if errors:
            # Leave the tree alone; apply and check report each problem.
            print("refresh skipped: the series doesn't apply to the base cleanly")
            return 0
        touched_files = {path for path, is_dir in touched(steps) if not is_dir}
        written = []
        for path in sorted(touched_files):
            source = os.path.join(scratch, path)
            if os.path.exists(source) and not same_file(source, os.path.join(SRC, path)):
                write_now(scratch, path)
                written.append(path)
        for directory, _, names in os.walk(BASE):
            for name in names:
                base = os.path.join(directory, name)
                path = os.path.relpath(base, BASE).replace(os.sep, "/")
                # A file put back with the base's own time (by an earlier refresh) never rebuilt what it feeds.
                if path not in touched_files and (not same_file(base, os.path.join(SRC, path)) or
                                                  not newer(os.path.join(SRC, path), base)):
                    write_now(BASE, path)
                    written.append(path)
    for path in written:
        print(f"refreshed {path}")
    print(f"refresh: {len(written)} files written")
    return 0


def same_file(a, b):
    return os.path.isfile(b) and filecmp.cmp(a, b, shallow=False)


def newer(path, than):
    return os.stat(path).st_mtime_ns > os.stat(than).st_mtime_ns


def write_now(root, path):
    copy_path(root, SRC, path, False)
    os.utime(os.path.join(SRC, path))


def tree_differs(cmp):
    if cmp.left_only or cmp.right_only or cmp.funny_files:
        return True
    _, mismatch, errors = filecmp.cmpfiles(cmp.left, cmp.right, cmp.common_files, shallow=False)
    if mismatch or errors:
        return True
    return any(tree_differs(sub) for sub in cmp.subdirs.values())


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("apply")
    p.add_argument("--phase", choices=["cef", "chromium"])
    p = sub.add_parser("check")
    p.add_argument("--keep", metavar="DIR", help="scratch directory to keep")
    p.add_argument("-v", "--verbose", action="store_true")
    sub.add_parser("refresh")
    p = sub.add_parser("capture-base")
    p.add_argument("--phase", choices=["cef", "chromium"])
    p.add_argument("--force", action="store_true", help="replace files already captured")
    p = sub.add_parser("materialize")
    p.add_argument("--until", required=True)
    p.add_argument("dir")
    sub.add_parser("files")
    # Put --platform after the subcommand, like --phase.
    for command_parser in sub.choices.values():
        command_parser.add_argument("--platform", choices=list(PLATFORMS), default=host_platform())
    args = parser.parse_args()
    handler = {"apply": cmd_apply, "check": cmd_check, "capture-base": cmd_capture_base, "refresh": cmd_refresh,
               "materialize": cmd_materialize, "files": cmd_files}[args.command]
    sys.exit(handler(args) or 0)


if __name__ == "__main__":
    main()
