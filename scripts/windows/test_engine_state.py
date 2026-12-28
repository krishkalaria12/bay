"""Exercise the archive that resumes Windows engine jobs across runner stages."""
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
import unicodedata
from unittest import mock


SCRIPT = Path(__file__).with_name("engine-state.py")
SPEC = importlib.util.spec_from_file_location("bay_engine_state", SCRIPT)
state = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(state)
# A multiple of 100ns, the resolution NTFS keeps.
MODIFIED_NS = 1700000000123456700


def make_tree(root):
    (root / "source").mkdir(parents=True)
    source = root / "source/hello ü.txt"
    source.write_text("engine source\n", encoding="utf-8")
    os.utime(source, ns=(MODIFIED_NS, MODIFIED_NS))
    os.link(source, root / "source/hard-link.txt")
    (root / ".build-state").write_text("saved\n")
    (root / "empty").mkdir()
    (root / "file-link").symlink_to("source/hello ü.txt")
    (root / "directory-link").symlink_to("source", target_is_directory=True)
    (root / "dangling-file").symlink_to("missing.txt")
    (root / "dangling-directory").symlink_to("missing-directory", target_is_directory=True)
    return source


def gnu_tar():
    try:
        version = subprocess.run(["tar", "--version"], capture_output=True, text=True).stdout
    except OSError:
        return False
    return "GNU tar" in version and shutil.which("zstd") is not None


class EngineStateTests(unittest.TestCase):
    def test_check_keeps_existing_files_on_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / "state.tar.zst"
            restored = Path(directory) / "state.tar.zst.restored"
            restored.mkdir()
            files = [archive, state.size_record(archive), restored / "other"]
            for path in files:
                path.write_bytes(b"keep")
            with self.assertRaises(ValueError):
                state.check(Path(directory) / "missing", archive)
            for path in files:
                self.assertEqual(path.read_bytes(), b"keep")

    @unittest.skipUnless(shutil.which("zstd"), "Windows engine state requires zstd")
    def test_python_restore_drains_tar_padding_and_checks_zstd(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            source = base / "source.cc"
            source.write_bytes(b"source\n")
            raw = base / "state.tar"
            with tarfile.open(raw, "w") as tar:
                tar.add(source, arcname=source.name)
            # More padding than fits in the pipe, even on hosts with large buffers.
            with raw.open("ab") as padding:
                padding.write(bytes(1024 * 1024))
            archive = base / "state.tar.zst"
            subprocess.run(["zstd", "-q", "--check", str(raw), "-o", str(archive)], check=True)
            restored = base / "restored"
            state.restore_python_zstd(restored, archive)
            self.assertEqual((restored / source.name).read_bytes(), source.read_bytes())

            # A checksum error after the tar end marker must still fail the restore.
            damaged = bytearray(archive.read_bytes())
            damaged[-1] ^= 1
            archive.write_bytes(damaged)
            with self.assertRaisesRegex(OSError, "zstd exited"):
                state.restore_python_zstd(base / "damaged", archive)

    @unittest.skipUnless(gnu_tar(), "GNU tar and zstd write the Linux state archive")
    def test_zstd_round_trip_preserves_links_and_nanosecond_times(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            source = make_tree(root)
            exact = 1700000000123456789
            os.utime(source, ns=(exact, exact))
            archive = base / "state.tar.zst"
            subprocess.run([sys.executable, SCRIPT, "check", "--root", root, "--archive", archive], check=True)
            subprocess.run([sys.executable, SCRIPT, "create", "--root", root, "--archive", archive], check=True)
            restored = base / "restored"
            subprocess.run([sys.executable, SCRIPT, "restore", "--root", restored, "--archive", archive], check=True)
            self.assertEqual((restored / "source/hello ü.txt").stat().st_mtime_ns, exact)
            self.assertEqual(state.describe(restored), state.describe(root))
            self.assertEqual(os.readlink(restored / "dangling-directory"), "missing-directory")

    def test_round_trip_preserves_links_and_exact_times(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            source = make_tree(root)
            archive = base / "state.tar.gz"
            subprocess.run([sys.executable, SCRIPT, "create", "--root", root,
                            "--archive", archive], check=True)
            with tarfile.open(archive) as tar:
                self.assertNotIn("directory-link/hello ü.txt", tar.getnames())
            restored = base / "restored"
            subprocess.run([sys.executable, SCRIPT, "restore", "--root", restored,
                            "--archive", archive], check=True)
            copy = restored / "source/hello ü.txt"
            self.assertEqual(copy.read_bytes(), source.read_bytes())
            self.assertEqual(copy.stat().st_mtime_ns, MODIFIED_NS)
            self.assertEqual((restored / "source/hard-link.txt").read_bytes(), source.read_bytes())
            self.assertEqual((restored / ".build-state").read_text(), "saved\n")
            self.assertTrue((restored / "empty").is_dir())
            for name in ("file-link", "directory-link", "dangling-file", "dangling-directory"):
                with self.subTest(name=name):
                    self.assertTrue((restored / name).is_symlink())
                    # Windows restores native separators; the target must be the same path.
                    self.assertEqual(unicodedata.normalize("NFC", os.path.normpath(os.readlink(restored / name))),
                                     unicodedata.normalize("NFC", os.path.normpath(os.readlink(root / name))))
            # Resuming a build needs restored links that resolve, not just their text.
            self.assertEqual((restored / "file-link").read_bytes(), source.read_bytes())
            self.assertEqual((restored / "directory-link/hello ü.txt").read_bytes(), source.read_bytes())
            self.assertFalse((restored / "dangling-file").exists())
            self.assertFalse((restored / "dangling-directory").exists())
            if os.name == "nt":
                (restored / "missing-directory").mkdir()
                self.assertTrue((restored / "dangling-directory").is_dir())

    @unittest.skipUnless(os.name == "nt", "junctions exist only on Windows")
    def test_junction_is_kept_as_a_link_and_not_entered(self):
        import _winapi
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            (root / "source").mkdir(parents=True)
            (root / "source/file.txt").write_text("through a junction\n")
            _winapi.CreateJunction(str(root / "source"), str(root / "junction"))
            archive = base / "state.tar.gz"
            state.create(root, archive)
            with tarfile.open(archive) as tar:
                self.assertNotIn("junction/file.txt", tar.getnames())
            restored = base / "restored"
            state.restore(restored, archive)
            self.assertEqual((restored / "junction/file.txt").read_text(), "through a junction\n")

    def test_failed_write_keeps_previous_archive_and_removes_partial_output(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            root.mkdir()
            (root / "source.cc").write_text("source\n")
            archive = base / "state.tar.gz"
            state.create(root, archive)
            previous = archive.read_bytes()
            with mock.patch.object(tarfile.TarFile, "addfile", side_effect=OSError("disk full")):
                with self.assertRaisesRegex(OSError, "disk full"):
                    state.create(root, archive)
            self.assertEqual(archive.read_bytes(), previous)
            self.assertEqual(list(base.glob("*.partial")), [])

    def test_unreadable_file_is_reported_and_the_rest_is_saved(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            root.mkdir()
            (root / "held.obj").write_text("held\n")
            (root / "source.cc").write_text("source\n")
            native_open = builtins.open

            def held_open(path, *args, **kwargs):
                if str(path).endswith("held.obj"):
                    raise PermissionError(13, "held by another process")
                return native_open(path, *args, **kwargs)

            archive = base / "state.tar.gz"
            with mock.patch.object(builtins, "open", side_effect=held_open), \
                 mock.patch.object(builtins, "print") as printed:
                state.create(root, archive)
            self.assertIn("held.obj", printed.call_args.args[0])
            self.assertTrue(printed.call_args.args[0].startswith("::warning::"))
            restored = base / "restored"
            state.restore(restored, archive)
            self.assertEqual([path.name for path in restored.iterdir()], ["source.cc"])

    def test_check_proves_the_round_trip_and_leaves_nothing_behind(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            make_tree(root)
            read_only = root / "source/read-only.txt"
            read_only.write_text("pack\n")
            read_only.chmod(stat.S_IREAD)
            scratch = base / "state"
            with mock.patch.object(builtins, "print"):
                state.check(root, scratch / "state.tar.gz")
            self.assertEqual(list(scratch.iterdir()), [])
            self.assertTrue(read_only.exists())

    def test_check_fails_when_the_round_trip_loses_an_entry(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            make_tree(root)
            scratch = base / "state"
            native_restore = state.restore

            def lossy_restore(destination, archive):
                native_restore(destination, archive)
                (destination / ".build-state").unlink()

            with mock.patch.object(state, "restore", side_effect=lossy_restore), \
                 mock.patch.object(builtins, "print"):
                with self.assertRaisesRegex(ValueError, r"1 entries changed.*\.build-state"):
                    state.check(root, scratch / "state.tar.gz")
            self.assertEqual(list(scratch.iterdir()), [])

    def test_check_reports_a_failed_archive_rather_than_its_clean_up(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            with self.assertRaisesRegex(ValueError, "not a directory"):
                state.check(base / "missing", base / "state.tar.gz")

    def test_refuses_missing_input_and_archive_inside_source(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            with self.assertRaisesRegex(ValueError, "not a directory"):
                state.create(base / "missing", base / "state.tar.gz")
            with self.assertRaisesRegex(ValueError, "outside"):
                state.create(base, base / "state.tar.gz")
            with self.assertRaisesRegex(ValueError, "archive is missing"):
                state.restore(base / "restored", base / "missing.tar.gz")

    def test_bad_archive_fails_and_existing_destination_is_not_overwritten(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            archive = base / "invalid.tar.gz"
            archive.write_bytes(b"not an archive")
            result = subprocess.run([sys.executable, SCRIPT, "restore", "--root", base / "restore",
                                     "--archive", archive], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("engine state restore failed", result.stderr)
            root = base / "existing"
            root.mkdir()
            original = root / "source.cc"
            original.write_text("preserve me\n")
            with self.assertRaisesRegex(ValueError, "must be empty"):
                state.restore(root, archive)
            self.assertEqual(original.read_text(), "preserve me\n")

    def test_a_download_cut_short_is_refused_before_restoring(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            root.mkdir()
            (root / "source.cc").write_text("source\n" * 1000)
            archive = base / "state.tar.gz"
            state.create(root, archive)
            self.assertEqual(int((base / "state.tar.gz.size").read_text()), archive.stat().st_size)
            archive.write_bytes(archive.read_bytes()[:-10])
            with self.assertRaisesRegex(ValueError, "incomplete"):
                state.restore(base / "restored", archive)
            self.assertFalse((base / "restored").exists())

    def test_a_failed_restore_leaves_the_destination_empty_for_a_retry(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "engine"
            make_tree(root)
            archive = base / "state.tar.gz"
            state.create(root, archive)
            restored = base / "restored"
            extract = state.extract

            def fail_midway(destination, source):
                extract(destination, source)
                raise EOFError("compressed file ended before the end-of-stream marker was reached")

            with mock.patch.object(state, "extract", fail_midway), self.assertRaises(EOFError):
                state.restore(restored, archive)
            self.assertFalse(restored.exists())
            state.restore(restored, archive)
            self.assertEqual((restored / ".build-state").read_text(), "saved\n")


if __name__ == "__main__":
    unittest.main()
