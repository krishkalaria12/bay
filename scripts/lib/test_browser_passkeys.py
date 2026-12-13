import plistlib
from pathlib import Path
import unittest

from scripts.lib.browser_passkeys import KEY, template, verify


class BrowserPasskeysTests(unittest.TestCase):
    def test_release_templates_match_the_grant(self):
        folder = Path(__file__).resolve().parents[2] / "packaging/macos"
        default = plistlib.loads((folder / "Bay.entitlements").read_bytes())
        self.assertNotIn(KEY, default)
        for permissions in ({}, {KEY: False}, {KEY: True}):
            with self.subTest(permissions=permissions):
                profile = {"Entitlements": permissions}
                signed = plistlib.loads((folder / template(profile)).read_bytes())
                self.assertEqual(signed, {**default, KEY: True} if permissions.get(KEY) else default)
                verify(profile, signed)

    def test_signature_must_match_in_both_directions(self):
        for grant, signed in [(True, {}), (True, {KEY: False}), (False, {KEY: True}),
                              (False, {KEY: False}), (True, {KEY: 1})]:
            with self.subTest(grant=grant, signed=signed), self.assertRaises(ValueError):
                verify({"Entitlements": {KEY: grant}}, signed)

    def test_rejects_malformed_grants(self):
        for value in (1, "true", None):
            with self.subTest(value=value), self.assertRaises(ValueError):
                template({"Entitlements": {KEY: value}})
