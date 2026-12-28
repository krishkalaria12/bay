"""Native test-runner result handling, without compiling or launching an engine."""

import contextlib
import importlib.util
import io
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock


SPEC = importlib.util.spec_from_file_location("bay_native_unit_tests", Path(__file__).with_name("unit-tests.py"))
runner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(runner)


class ResultTests(unittest.TestCase):
    def invoke(self, times, commands):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            out = root / "chromium_git/chromium/src" / runner.OUTPUT_DIRECTORY
            out.mkdir(parents=True)
            for name in ("first", "second"):
                (out / name).write_bytes(b"fixture")
            with mock.patch.object(runner, "TESTS", {"linux": ["first", "second"]}), \
                 mock.patch.object(runner.time, "monotonic", side_effect=times), \
                 mock.patch.object(runner.subprocess, "run", side_effect=commands) as run, \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                code = runner.main(["--platform", "linux", "--root", str(root), "--minutes", "1"])
            return code, output.getvalue(), run.call_args_list

    def listing(self):
        return SimpleNamespace(stdout="first: phony\nsecond: phony\n", returncode=0)

    def test_no_targets_never_builds_the_default(self):
        code, output, calls = self.invoke([0], [SimpleNamespace(stdout="other: phony\n")])
        self.assertEqual(code, 1)
        self.assertIn("first", output)
        self.assertEqual(len(calls), 1)

    def test_build_timeout_is_incomplete_and_lists_every_unrun_target(self):
        code, output, calls = self.invoke(
            [0, 0], [self.listing(), subprocess.TimeoutExpired("ninja", 60)]
        )
        self.assertEqual(code, runner.INCOMPLETE_EXIT_CODE)
        self.assertIn("Unrun: first, second", output)
        self.assertNotIn("unit tests passed", output)
        self.assertEqual(len(calls), 2)

    def test_deadline_before_execution_never_claims_unrun_binaries_passed(self):
        for times, completed, unrun in [
            ([0, 0, 61], 0, "first, second"),
            ([0, 0, 1, 61], 1, "second"),
        ]:
            with self.subTest(completed=completed):
                code, output, calls = self.invoke(
                    times, [self.listing(), SimpleNamespace(returncode=0)]
                    + [SimpleNamespace(returncode=0)] * completed
                )
                self.assertEqual(code, runner.INCOMPLETE_EXIT_CODE)
                self.assertIn(f"Unrun: {unrun}", output)
                self.assertNotIn("unit tests passed", output)
                self.assertEqual(len(calls), 2 + completed)

    def test_only_a_completed_successful_suite_reports_passed(self):
        code, output, calls = self.invoke(
            [0, 0, 1, 2],
            [self.listing()] + [SimpleNamespace(returncode=0)] * 3,
        )
        self.assertEqual(code, 0)
        self.assertIn("unit tests passed: first, second", output)
        self.assertNotIn("Unrun:", output)
        self.assertEqual(len(calls), 4)


if __name__ == "__main__":
    unittest.main()
