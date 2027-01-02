"""Exercise the archive that resumes engine builds across GitHub runner stages."""
import builtins
import importlib.util
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).with_name("engine-state.py")
SPEC = importlib.util.spec_from_file_location("bay_engine_state", SCRIPT)
state = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(state)
# A multiple of 100ns keeps exact parity on NTFS as well as POSIX.
MODIFIED_NS = 1700000000123456700


def gnu_tar():
    try:
        version = subprocess.run(["tar", "--version"], capture_output=True, text=True).stdout
    except OSError:
        return False
    return "GNU tar" in version and shutil.which("zstd") is not None


def make_tree(root: Path):
    (root / "src/out").mkdir(parents=True)
    source = root / "src/main.cc"
    source.write_text("int main() {}\n")
    os.utime(source, ns=(MODIFIED_NS, MODIFIED_NS))
    os.link(source, root / "src/hard-link.cc")
    (root / "src/out/.ninja_log").write_text("# ninja log v7\n")
    (root / "empty").mkdir()
    (root / "link").symlink_to("src/main.cc")
    (root / "dir-link").symlink_to("src", target_is_directory=True)
    (root / "dangling").symlink_to("missing")


class EngineStateTests(unittest.TestCase):
    def test_check_keeps_existing_files_on_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / "state.tar.zst"
            restored = Path(directory) / "state.tar.zst.restored"
            restored.mkdir()
            files = [archive, state.checksum_path(archive), restored / "other"]
            for path in files:
                path.write_bytes(b"keep")
            with self.assertRaises(ValueError):
                state.check(Path(directory) / "missing", archive)
            for path in files:
                self.assertEqual(path.read_bytes(), b"keep")

    def setUp(self):
        self.base = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.base)
        self.root = self.base / "engine"
        make_tree(self.root)

    def test_archive_inside_the_root_is_refused(self):
        with self.assertRaisesRegex(ValueError, "outside the engine root"):
            state.create(self.root, self.root / "state.tar.zst")

    def test_archive_needs_the_zstd_suffix(self):
        with self.assertRaisesRegex(ValueError, "tar.zst"):
            state.create(self.root, self.base / "state.tar.gz")

    def test_restore_needs_an_empty_destination(self):
        archive = self.base / "state.tar.zst"
        archive.write_bytes(b"x")
        with self.assertRaisesRegex(ValueError, "must be empty"):
            state.restore(self.root, archive)

    def test_restore_refuses_a_missing_or_wrong_checksum(self):
        archive = self.base / "state.tar.zst"
        archive.write_bytes(b"not the saved tree")
        with self.assertRaisesRegex(ValueError, "no checksum"):
            state.restore(self.base / "restored", archive)
        state.checksum_path(archive).write_text("0" * 64 + "  state.tar.zst\n")
        with self.assertRaisesRegex(ValueError, "does not match"):
            state.restore(self.base / "restored", archive)
        self.assertFalse((self.base / "restored").exists())

    def test_restore_accepts_legacy_size_sidecar_and_refuses_truncated(self):
        archive = self.base / "state.tar.zst"
        archive.write_bytes(b"short")
        state.size_record(archive).write_text("100\n")
        with self.assertRaisesRegex(ValueError, "incomplete"):
            state.restore(self.base / "restored", archive)
        self.assertFalse((self.base / "restored").exists())

    @unittest.skipUnless(shutil.which("zstd"), "Python zstd path requires zstd")
    def test_python_zstd_round_trip_padding_and_unreadable_file(self):
        archive = self.base / "state.tar.zst"
        state.create_python_zstd(self.root, archive)
        restored = self.base / "restored"
        state.restore_python_zstd(restored, archive)
        self.assertEqual(state.describe(self.root), state.describe(restored))
        self.assertEqual((restored / "src/main.cc").stat().st_mtime_ns, MODIFIED_NS)
        self.assertEqual(os.readlink(restored / "dangling"), "missing")

        # Padding after the tar end marker is drained so zstd still verifies its checksum.
        raw = self.base / "padded.tar"
        with tarfile.open(raw, "w") as tar:
            tar.add(self.root / "src/main.cc", arcname="main.cc")
        with raw.open("ab") as padding:
            padding.write(bytes(1024 * 1024))
        padded = self.base / "padded.tar.zst"
        subprocess.run(["zstd", "-q", "--check", str(raw), "-o", str(padded)], check=True)
        out = self.base / "padded-out"
        state.restore_python_zstd(out, padded)
        self.assertEqual((out / "main.cc").read_text(), "int main() {}\n")

        damaged = bytearray(padded.read_bytes())
        damaged[-1] ^= 1
        padded.write_bytes(damaged)
        with self.assertRaisesRegex(OSError, "zstd exited"):
            state.restore_python_zstd(self.base / "damaged", padded)

        # Unreadable files warn and are skipped rather than aborting the stage.
        held_root = self.base / "held"
        held_root.mkdir()
        (held_root / "held.obj").write_text("held\n")
        (held_root / "source.cc").write_text("source\n")
        native_open = builtins.open

        def held_open(path, *args, **kwargs):
            if str(path).endswith("held.obj"):
                raise PermissionError(13, "held by another process")
            return native_open(path, *args, **kwargs)

        held_archive = self.base / "held.tar.zst"
        with mock.patch.object(builtins, "open", side_effect=held_open), \
             mock.patch.object(builtins, "print") as printed:
            state.create_python_zstd(held_root, held_archive)
        self.assertIn("held.obj", printed.call_args.args[0])
        self.assertTrue(printed.call_args.args[0].startswith("::warning::"))
        held_out = self.base / "held-out"
        state.restore_python_zstd(held_out, held_archive)
        self.assertEqual([p.name for p in held_out.iterdir()], ["source.cc"])

    def test_failed_restore_leaves_destination_empty_for_retry(self):
        archive = self.base / "state.tar.zst"
        archive.write_bytes(b"payload")
        state.checksum_path(archive).write_text(f"{state.sha256(archive)}  state.tar.zst\n")
        restored = self.base / "restored"

        def fail_midway(destination, _source):
            ro = destination / "read-only.txt"
            ro.write_text("partial\n")
            ro.chmod(stat.S_IREAD)
            raise EOFError("truncated stream")

        with mock.patch.object(state, "extract", fail_midway), self.assertRaises(EOFError):
            state.restore(restored, archive)
        self.assertFalse(restored.exists())

    @unittest.skipUnless(gnu_tar() or (os.name == "nt" and shutil.which("zstd")),
                         "GNU tar + zstd (POSIX) or zstd (Windows) write the state archive")
    def test_round_trip_keeps_links_and_nanosecond_times(self):
        archive = self.base / "state/state.tar.zst"
        subprocess.run([sys.executable, SCRIPT, "check", "--root", self.root, "--archive", archive], check=True)
        self.assertFalse(archive.exists())
        state.create(self.root, archive)
        self.assertTrue(state.checksum_path(archive).is_file())
        restored = self.base / "restored"
        state.restore(restored, archive)
        self.assertEqual(state.describe(self.root), state.describe(restored))
        self.assertEqual((restored / "src/main.cc").stat().st_mtime_ns, MODIFIED_NS)
        self.assertEqual(os.readlink(restored / "dangling"), "missing")


if __name__ == "__main__":
    unittest.main()
