import unittest

from scripts.check_chromium import report, stable_version


class ChromiumTests(unittest.TestCase):
    def test_active_majority_release_excludes_experiments_and_old_rollouts(self):
        data = {"releases": [
            {"fraction": 0, "version": "161.0.1.1", "serving": {}},
            {"fraction": 0.01, "version": "160.0.2.1", "serving": {}},
            {"fraction": 1, "version": "159.0.3.11", "serving": {"endTime": "yesterday"}},
            {"fraction": 0.99, "version": "159.0.3.10", "serving": {}},
            {"fraction": 1, "version": "159.0.3.9", "serving": {}},
        ]}
        self.assertEqual(stable_version(data), "159.0.3.10")
        with self.assertRaises(ValueError):
            stable_version({"releases": []})

    def test_missing_cef_branch_does_not_hide_lag(self):
        message, behind = report("158.0.8127.108", "159.0.8154.113", None)
        self.assertTrue(behind)
        self.assertIn("no branch 8154", message)

    def test_patch_comparison_is_numeric(self):
        self.assertTrue(report("160.0.8195.9", "160.0.8195.10", "160.0.8195.10")[1])
        self.assertFalse(report("160.0.8195.10", "160.0.8195.10", "160.0.8195.10")[1])
