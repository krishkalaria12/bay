#!/usr/bin/env python3
"""Save and restore a resumable engine build tree between GitHub runner stages.

A hosted job ends after six hours, so a long Chromium compile saves its tree and
the next job resumes it. Each archive gets a SHA-256 sidecar that restore checks
before touching the destination.

On Linux/Android, GNU tar's POSIX format pipes into multithreaded zstd directly,
preserving nanosecond times and symlinks. On Windows, tar.exe crashes on the
checked-out tree and 7-Zip cannot store dangling/forward-slash links, so Windows
streams Python's tarfile into multithreaded zstd, keeping exact nanosecond times
and symlink/junction types.
"""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tarfile
import tempfile

# tarfile keeps mtime as a float, which rounds up by a fraction of a microsecond.
# An output newer than ninja's record of it would rebuild, so keep the exact time.
MTIME_NS = "BAY.mtime-ns"
# Windows types a link as a file or a directory when making it.
DIRECTORY_LINK = "BAY.directory-link"
# Saving and restoring take many minutes; show they're moving.
PROGRESS_INTERVAL = 50_000


def report_progress(action: str, count: int):
    if count % PROGRESS_INTERVAL == 0:
        print(f"state archive: {action} {count} entries", flush=True)


def is_link(entry) -> bool:
    return entry.is_symlink() or (hasattr(entry, "is_junction") and entry.is_junction())


def walk(root: Path):
    """Yield each entry under `root` with its archive name, without entering links."""
    pending = [root]
    while pending:
        with os.scandir(pending.pop()) as entries:
            for entry in entries:
                yield entry, Path(entry.path).relative_to(root).as_posix()
                if entry.is_dir(follow_symlinks=False) and not is_link(entry):
                    pending.append(entry.path)


def directory_link(entry) -> bool:
    if os.name == "nt":
        return bool(os.lstat(entry.path).st_file_attributes & stat.FILE_ATTRIBUTE_DIRECTORY)
    return entry.is_dir()


def add_entry(tar: tarfile.TarFile, entry, name: str):
    info = tar.gettarinfo(entry.path, name)
    if info is None:
        return
    if is_link(entry):
        info.type = tarfile.SYMTYPE
        info.linkname = os.readlink(entry.path)
        if directory_link(entry):
            info.pax_headers[DIRECTORY_LINK] = "1"
        tar.addfile(info)
        return
    if not info.isdir():
        info.pax_headers[MTIME_NS] = str(entry.stat(follow_symlinks=False).st_mtime_ns)
    if info.isreg():
        try:
            content = open(entry.path, "rb")
        except OSError as error:
            # A file a stray process still holds shouldn't lose a whole stage. Ninja
            # rebuilds a missing output, and a missing source fails the next compile.
            print(f"::warning::skipped unreadable file {ascii(name)}: {error.strerror}", flush=True)
            return
        with content:
            tar.addfile(info, content)
    else:
        tar.addfile(info)


def checksum_path(archive: Path) -> Path:
    return archive.with_name(archive.name + ".sha256")


def size_record(archive: Path) -> Path:
    return archive.with_name(archive.name + ".size")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(4 * 1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def pipe(producer, consumer):
    """Run producer | consumer, failing if either fails."""
    with subprocess.Popen(producer, stdout=subprocess.PIPE) as first:
        second = subprocess.run(consumer, stdin=first.stdout, check=False)
        first.stdout.close()
    for command, code in ((producer, first.returncode), (consumer, second.returncode)):
        if code:
            raise OSError(f"{command[0]} exited with code {code}")


def create_python_zstd(root: Path, temporary: Path):
    """Stream Python tarfile into multithreaded zstd (avoids buggy Windows tar.exe)."""
    with subprocess.Popen(["zstd", "-T0", "-3", "-q", "-f", "-o", str(temporary)], stdin=subprocess.PIPE) as proc:
        try:
            with tarfile.open(fileobj=proc.stdin, mode="w|") as tar:
                for count, (entry, name) in enumerate(walk(root), 1):
                    add_entry(tar, entry, name)
                    report_progress("saved", count)
        finally:
            if proc.stdin:
                proc.stdin.close()
    if proc.returncode:
        raise OSError(f"zstd exited with code {proc.returncode}")


def restore_python_tar(root: Path, tar: tarfile.TarFile):
    links = []
    for count, member in enumerate(tar, 1):
        report_progress("restored", count)
        if member.issym():
            links.append(member)
            continue
        tar.extract(member, root, filter="fully_trusted")
        # Hard links too: extracting one rewrites the time of the file it shares.
        if MTIME_NS in member.pax_headers:
            modified = int(member.pax_headers[MTIME_NS])
            os.utime(root / member.name, ns=(modified, modified))
    for link in links:
        # Windows can't resolve the forward slashes some checked-in links carry.
        os.symlink(link.linkname.replace("/", os.sep), root / link.name,
                   target_is_directory=DIRECTORY_LINK in link.pax_headers)


def restore_python_zstd(root: Path, archive: Path):
    """Decompress multithreaded zstd directly into Python's tarfile extractor."""
    with subprocess.Popen(["zstd", "-dcq", str(archive)], stdout=subprocess.PIPE) as proc:
        try:
            with tarfile.open(fileobj=proc.stdout, mode="r|") as tar:
                restore_python_tar(root, tar)
            # tarfile stops at the first end marker. Drain the remaining padding
            # so zstd can finish writing and verify its checksum before we close.
            while proc.stdout.read(64 * 1024):
                pass
        finally:
            if proc.stdout:
                proc.stdout.close()
    if proc.returncode:
        raise OSError(f"zstd exited with code {proc.returncode}")


def extract(root: Path, archive: Path):
    if os.name == "nt":
        restore_python_zstd(root, archive)
        return
    pipe(["zstd", "-dcq", str(archive)], ["tar", "--numeric-owner", "-C", str(root), "-xpf", "-"])


def create(root: Path, archive: Path):
    root = root.resolve()
    archive = archive.resolve()
    if not root.is_dir():
        raise ValueError(f"engine root is not a directory: {root}")
    if archive.is_relative_to(root):
        raise ValueError("the state archive must be outside the engine root")
    if not archive.name.endswith(".tar.zst"):
        raise ValueError("the state archive must be named *.tar.zst")
    archive.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(prefix=f"{archive.name}.", suffix=".partial", dir=archive.parent)
    os.close(descriptor)
    temporary = Path(temporary)
    try:
        # Compression streams straight to disk; an uncompressed copy of the tree wouldn't fit.
        if os.name == "nt":
            create_python_zstd(root, temporary)
        else:
            pipe(["tar", "--format=posix", "--numeric-owner", "-C", str(root), "-cf", "-", "."],
                 ["zstd", "-T0", "-3", "-q", "-f", "-o", str(temporary)])
        checksum = sha256(temporary)
        temporary.replace(archive)
        checksum_path(archive).write_text(f"{checksum}  {archive.name}\n", encoding="utf-8")
    finally:
        temporary.unlink(missing_ok=True)


def verify(archive: Path):
    sidecar = checksum_path(archive)
    if sidecar.is_file():
        expected = sidecar.read_text(encoding="utf-8").split()[0]
        actual = sha256(archive)
        if actual != expected:
            raise ValueError(f"state archive checksum {actual} does not match {expected}")
        return
    legacy = size_record(archive)
    if legacy.is_file():
        expected_size = int(legacy.read_text(encoding="utf-8"))
        actual_size = archive.stat().st_size
        if actual_size != expected_size:
            raise ValueError(f"state archive is incomplete: {actual_size} of {expected_size} bytes")
        return
    raise ValueError(f"state archive has no checksum: {sidecar}")


def clear_read_only_and_retry(function, path, _error):
    os.chmod(path, stat.S_IWRITE)
    function(path)


def restore(root: Path, archive: Path):
    root = root.resolve()
    archive = archive.resolve()
    if not archive.is_file():
        raise ValueError(f"state archive is missing: {archive}")
    if root.exists() and (not root.is_dir() or any(root.iterdir())):
        raise ValueError(f"restore destination must be empty: {root}")
    verify(archive)
    root.mkdir(parents=True, exist_ok=True)
    try:
        extract(root, archive)
    except BaseException:
        # Leave the destination empty, so a retry with a fresh download can restore into it.
        shutil.rmtree(root, onexc=clear_read_only_and_retry)
        raise


def describe(root: Path):
    tree = {}
    for entry, name in walk(root):
        if is_link(entry):
            if os.name == "nt":
                tree[name] = ("link", os.readlink(entry.path).replace("/", os.sep), directory_link(entry))
            else:
                tree[name] = ("link", os.readlink(entry.path))
        elif entry.is_dir(follow_symlinks=False):
            tree[name] = ("directory",)
        else:
            status = entry.stat(follow_symlinks=False)
            tree[name] = ("file", status.st_size, status.st_mtime_ns)
    return tree


def check(root: Path, archive: Path):
    """Round-trip the tree, so a problem costs minutes rather than a compile's worth."""
    root = root.resolve()
    archive.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=archive.parent) as directory:
        archive = Path(directory) / archive.name
        restored = archive.with_name(f"{archive.name}.restored")
        create(root, archive)
        print(f"state archive: {archive.stat().st_size / 2**30:.1f} GB", flush=True)
        restore(restored, archive)
        original = describe(root)
        different = sorted({name for name, _ in original.items() ^ describe(restored).items()})
        if different:
            raise ValueError(f"{len(different)} entries changed in a round trip, such as {different[:20]}")
        print(f"state archive: {len(original)} entries restored exactly", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("create", "restore", "check"))
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("--archive", required=True, type=Path)
    args = parser.parse_args()
    try:
        {"create": create, "restore": restore, "check": check}[args.command](args.root, args.archive)
    except (OSError, ValueError, EOFError, tarfile.TarError) as error:
        parser.exit(1, f"engine state {args.command} failed: {error}\n")


if __name__ == "__main__":
    main()
