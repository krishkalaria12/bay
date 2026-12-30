"""Offline tests. No network, repository writes or GitHub credentials required."""
import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

from scripts import check_chromium as check

PIN = "159.0.8154.9"
FIX = "159.0.8154.10"
PATCH = PIN + "-1"
NEW_PATCH = PIN + "-2"
URL = check.BLOG + "/2026/12/stable-channel-update-for-desktop.html"


def entry(text, title="Stable Channel Update for Desktop"):
    return f"""<entry><title>{title}</title>
        <link rel="alternate" href="{URL}"/>
        <content type="html"><![CDATA[{text}]]></content></entry>"""


def feed(*entries):
    return '<feed xmlns="http://www.w3.org/2005/Atom">' + "".join(entries) + "</feed>"


def announcement(fixed, details):
    return entry(f"<p>{fixed}/.11 for Windows and Mac and {fixed} for Linux</p>{details}")


def history(stable):
    return json.dumps({"releases": [{"version": stable, "fraction": 1, "serving": {}}]})


def release(patch):
    return json.dumps({"tag_name": patch, "draft": False, "prerelease": False})


class ChromiumTests(unittest.TestCase):
    def test_active_majority_release_excludes_experiments_and_old_rollouts(self):
        data = {"releases": [
            {"fraction": 0, "version": "161.0.1.1", "serving": {}},
            {"fraction": 0.01, "version": "160.0.2.1", "serving": {}},
            {"fraction": 1, "version": "159.0.3.11", "serving": {"endTime": "yesterday"}},
            {"fraction": 0.99, "version": "159.0.3.10", "serving": {}},
            {"fraction": 1, "version": "159.0.3.9", "serving": {}},
        ]}
        self.assertEqual(check.stable_version(data), "159.0.3.10")
        with self.assertRaises(ValueError):
            check.stable_version({"releases": []})

    def test_ungoogled_version_compares_numeric_revisions(self):
        self.assertGreater(check.patch_version(PIN + "-10"), check.patch_version(PIN + "-9"))
        self.assertGreater(check.patch_version(FIX + "-1"), check.patch_version(PIN + "-10"))
        for value in ("bad-1", PIN, PIN + "-pre", PIN + "-1\n@someone"):
            with self.assertRaises(ValueError):
                check.patch_version(value)
        with self.assertRaises(ValueError):
            check.latest_patch({"prerelease": True, "draft": False, "tag_name": NEW_PATCH})

    def test_mac_release_variants(self):
        for text in (f"{PIN} (Linux) {FIX}/.11 Windows/Mac",
                     f"{FIX}/11 for Windows and Mac and {PIN} to Linux",
                     f"159.0.8154.11/{FIX} for Windows and Mac",
                     f"{FIX} for Mac, {PIN} for Windows",
                     f"{FIX} for Windows, Mac and Linux"):
            self.assertEqual(check.desktop_floor(text, "mac"), FIX)
        with self.assertRaises(ValueError):
            check.desktop_floor(f"{FIX} for Linux and Windows", "mac")

    def test_desktop_platform_release_variants(self):
        for platform in ("linux", "windows", "mac"):
            self.assertEqual(check.desktop_floor(f"{FIX} for Windows, Mac and Linux", platform), FIX)
        self.assertEqual(check.desktop_floor(f"{PIN} (Linux) {FIX}/.11 Windows/Mac", "linux"), PIN)
        self.assertEqual(check.desktop_floor(f"{PIN} (Linux) {FIX}/.11 Windows/Mac", "windows"), FIX)
        with self.assertRaises(ValueError):
            check.desktop_floor(f"{FIX} for Windows and Mac", "linux")

    def test_feed_is_scoped_and_does_not_republish_untrusted_text(self):
        post, = check.bulletins(feed(
            entry("ignore", "Extended Stable Channel Update for Desktop"),
            entry("ignore", "Beta Channel Update for Desktop"),
            announcement(FIX, "<b>High</b>&nbsp;CVE-2026-10001: @someone <br/>High CVE-2026-10001")), [])
        self.assertEqual(post.fixes, {"High": ["CVE-2026-10001"]})
        self.assertNotIn("@someone", post.summary())
        self.assertIn(URL, post.summary())

    def test_only_bot_issues_from_all_pages_are_used(self):
        pages = [[{"user": {"login": "someone"}}], [{"user": {"login": "github-actions[bot]"}}]]
        with mock.patch.object(subprocess, "check_output", return_value=json.dumps(pages)) as command:
            self.assertEqual(check.github("?state=all"), pages[1])
        self.assertIn("--paginate", command.call_args.args[0])


class MonitorTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.lock = Path(directory.name) / "engine-lock.json"
        self.candidate = self.lock.with_name("mac-engine-lock.json")
        self.pin()
        self.sources = {
            check.SECURITY: feed(announcement(PIN, "Critical CVE-2026-10000")),
            check.HISTORY: history(PIN),
            check.UNGOOGLED: release(PATCH),
        }
        self.issues = []
        self.comments = []
        self.writes = []
        self.network = mock.Mock(side_effect=lambda url: self.sources[url])
        for patch in (mock.patch.multiple(check, LOCK=self.lock, CANDIDATE=self.candidate,
                                          github=self.github, get=self.network),
                      mock.patch.dict(os.environ, CHROMIUM_SECURITY_CONTACT="bay/maintainers")):
            patch.start()
            self.addCleanup(patch.stop)

    def pin(self, chromium=PIN, patch=PATCH):
        self.lock.write_text(json.dumps({"chromium": chromium, "ungoogledVersion": patch}))

    def github(self, path, method="GET", **data):
        if method == "GET":
            return self.comments if "/comments?" in path else self.issues
        self.writes.append((path, method))
        if path == "" and method == "POST":
            self.issues.append(dict(data, number=7, state="open"))
            return self.issues[0]
        if path == "/7/comments" and method == "POST":
            self.comments.append(data)
        elif path == "/7" and method == "PATCH":
            self.issues[0].update(data)
        else:
            self.fail(f"unexpected API call {method} {path}")

    def run_check(self, *args):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            status = check.main(args)
        self.output = output.getvalue()
        return status

    def sync(self):
        return self.run_check("--sync-issue")

    def test_publish_gates_ignore_mac_prebuilt_and_use_their_own_fixed_versions(self):
        self.sources[check.SECURITY] = feed(entry(
            f"{PIN} for Mac and Windows and {FIX} for Linux. An exploit exists in the wild."))
        with mock.patch.object(check, "registered_mac_engine", side_effect=AssertionError):
            self.assertEqual(self.run_check("--gate", "--platform", "linux"), 1)
            self.assertEqual(self.run_check("--gate", "--platform", "windows"), 0)
            self.sources[check.SECURITY] = feed(entry(f"{FIX} for Windows and Mac. High CVE-2026-10001"))
            self.assertEqual(self.run_check("--gate", "--platform", "linux"), 2)
            self.assertEqual(self.run_check("--gate", "--platform", "windows"), 1)

    def test_linux_gate_uses_platform_pin_independently_of_windows(self):
        lock = json.loads(self.lock.read_text())
        lock["platforms"] = {"linux": {"chromium": FIX, "ungoogledVersion": FIX + "-1"}}
        self.lock.write_text(json.dumps(lock))
        self.sources[check.SECURITY] = feed(entry(f"{FIX} for Linux, Windows and Mac. High CVE-2026-10001"))
        self.assertEqual(self.run_check("--gate", "--platform", "linux"), 0)
        self.assertEqual(self.run_check("--gate", "--platform", "windows"), 1)

    def test_prebuilt_must_match_committed_engine_tree_and_revision(self):
        commit, tree = "1" * 40, "2" * 40
        self.candidate.write_text(json.dumps({"chromium": FIX, "ungoogledVersion": NEW_PATCH,
                                              "chromiumCommit": commit}))
        table = self.lock.with_name("prebuilt-engines.tsv")
        row = f"{tree}\tengine-{tree[:12]}\tsha\tgit\t{commit}\targs\tbinary\n"
        self.sources[check.SECURITY] = feed(announcement(FIX, "Critical CVE-2026-10000"))
        with mock.patch.object(check, "PREBUILTS", table), mock.patch.object(
                subprocess, "check_output", side_effect=[tree, tree, tree, self.candidate.read_text()]):
            table.write_text(row.replace(commit, "3" * 40))
            self.assertEqual(self.run_check("--gate", "--prebuilt"), 2)
            self.assertEqual(self.run_check("--gate"), 1)
            table.write_text(row)
            self.assertEqual(self.run_check("--gate", "--prebuilt"), 0)

    def test_shipping_pin_controls_gate_even_with_fixed_candidate(self):
        self.candidate.write_text(json.dumps({"chromium": FIX, "ungoogledVersion": NEW_PATCH}))
        self.sources[check.SECURITY] = feed(announcement(FIX, "High CVE-2026-10000"),
                                            announcement("159.0.8154.15", "Low CVE-2026-11111"))
        self.assertEqual(self.run_check("--gate"), 1)
        self.network.assert_called_once_with(check.SECURITY)
        self.assertIn("High", self.output)
        self.assertEqual(self.sync(), 0)
        self.assertIn("candidate only", self.issues[0]["body"])
        self.assertIn("[High]", self.issues[0]["title"])
        self.assertFalse(self.comments)
        self.pin(FIX)
        self.assertEqual(self.run_check("--gate"), 0)
        self.assertNotIn("CVE-2026-10000", self.output)

    def test_routine_drift_and_ungoogled_only_updates_do_not_gate(self):
        self.assertEqual(self.sync(), 0)
        self.assertFalse(self.writes)
        self.sources[check.UNGOOGLED] = release(NEW_PATCH)
        self.assertEqual(self.run_check(), 1)
        self.assertEqual(self.sync(), 0)
        self.assertIn("[Routine]", self.issues[0]["title"])
        self.sources[check.HISTORY] = history(FIX)
        self.sources[check.SECURITY] = feed(announcement(FIX, "Security information pending"))
        self.assertEqual(self.sync(), 0)
        self.assertEqual(self.run_check("--gate"), 0)
        self.assertFalse(self.comments)
        self.assertEqual(len(self.issues), 1)

    def test_one_issue_urgent_dedup_close_and_reopen(self):
        self.sources[check.SECURITY] = feed(announcement(FIX, "Critical CVE-2026-10001"))
        self.assertEqual(self.run_check("--gate"), 1)
        self.assertEqual(self.sync(), 0)
        self.assertEqual(self.sync(), 0)
        self.assertEqual(self.writes, [("", "POST"), ("/7/comments", "POST")])
        self.assertIn("@bay/maintainers", self.comments[0]["body"])
        self.assertIn("[Urgent]", self.issues[0]["title"])
        self.sources[check.SECURITY] = feed(announcement(FIX, "Critical CVE-2026-10002"))
        self.assertEqual(self.sync(), 0)
        self.assertEqual(len(self.comments), 2)
        self.pin(FIX)
        self.assertEqual(self.sync(), 0)
        self.assertEqual(self.issues[0]["state"], "closed")
        self.sources[check.UNGOOGLED] = release(NEW_PATCH)
        self.assertEqual(self.sync(), 0)
        self.assertEqual(self.issues[0]["state"], "open")
        self.assertEqual(len(self.issues), 1)

    def test_active_exploitation_is_urgent_without_guessing_rating(self):
        self.sources[check.SECURITY] = feed(announcement(
            FIX, "Medium CVE-2026-12345. An exploit for CVE-2026-12345 exists in the wild."))
        self.assertEqual(self.sync(), 0)
        self.assertIn("in the wild", self.comments[0]["body"])
        self.assertEqual(self.run_check("--gate"), 1)
        self.assertIn("Release blocked", self.output)
        self.assertIn("Medium (1) CVE-2026-12345", self.output)
        self.sources[check.SECURITY] = feed(announcement(
            FIX, "Medium CVE-2026-12345. An exploit for CVE-2026-12346 exists in the wild."))
        self.assertEqual(self.sync(), 0)
        self.assertEqual(len(self.comments), 2)
        self.assertIn("CVE-2026-12346", self.comments[1]["body"])

    def test_exploitation_blocks_until_fixed_even_without_a_rating_or_cve(self):
        for details, identifier in (
            ("Low CVE-2026-12345. An exploit for CVE-2026-12345 exists in the wild.", "CVE-2026-12345"),
            ("An exploit for CVE-2026-12345 exists in the wild.", "CVE-2026-12345"),
            ("An exploit exists in the wild.", "CVE unspecified"),
        ):
            with self.subTest(details=details):
                self.pin()
                self.sources[check.SECURITY] = feed(announcement(FIX, details))
                self.assertEqual(self.run_check("--gate"), 1)
                self.assertIn(f"exploitation reported in the wild ({identifier})", self.output)
                self.assertNotIn("Incomplete check", self.output)
                self.pin(FIX)
                self.assertEqual(self.run_check("--gate"), 0)

    def test_lower_ratings_alone_do_not_block(self):
        self.sources[check.SECURITY] = feed(announcement(FIX, "Medium CVE-2026-12345. Low CVE-2026-12346."))
        self.assertEqual(self.run_check("--gate"), 0)

    def test_partial_outage_keeps_tracker_and_reports_known_critical_fixes(self):
        self.sources[check.SECURITY] = feed(announcement(FIX, "Critical CVE-2026-10000"))
        self.sources[check.HISTORY] = "{}"
        self.assertEqual(self.sync(), 2)
        self.assertIn("Incomplete check", self.output)
        self.assertEqual(len(self.comments), 1)
        self.pin(FIX)
        self.network.side_effect = OSError("unavailable")
        self.assertEqual(self.sync(), 2)
        self.assertIn("unavailable", self.output)
        self.assertEqual(self.issues[0]["state"], "open")
        self.assertEqual(self.run_check("--gate"), 2)
        self.assertNotIn("Release blocked", self.output)

    def test_disappearing_update_is_not_a_resolution(self):
        self.sources[check.HISTORY] = history(FIX)
        self.assertEqual(self.sync(), 0)
        self.sources[check.HISTORY] = history(PIN)
        self.assertEqual(self.sync(), 2)
        self.assertEqual(self.issues[0]["state"], "open")
        self.pin(FIX)
        self.assertEqual(self.sync(), 0)
        self.assertEqual(self.issues[0]["state"], "closed")

    def test_broken_entry_cannot_hide_a_confirmed_fix(self):
        self.sources[check.SECURITY] = feed(entry("Unrecognized release metadata"),
                                            announcement(FIX, "Critical CVE-2026-10001"))
        self.assertEqual(self.run_check("--gate"), 1)
        self.assertIn("Incomplete check", self.output)
        self.assertIn("Release blocked", self.output)
        self.assertEqual(self.sync(), 2)
        self.assertEqual(len(self.comments), 1)

    def test_malformed_security_metadata_is_explicit(self):
        for xml in ("bad XML", feed(), feed(announcement(FIX, "Unrated CVE-2026-12345")),
                    feed(announcement(FIX, "High CVE-2026-12345")).replace(URL, "https://invalid.example")):
            self.sources[check.SECURITY] = xml
            self.assertEqual(self.run_check("--gate"), 2)
            self.assertIn("Incomplete check", self.output)
