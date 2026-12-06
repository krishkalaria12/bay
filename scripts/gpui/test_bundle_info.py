"""Distribution identity must remain compatible with the React Native app."""
import importlib.util
import plistlib
import subprocess
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("bundle-info.py")
SPEC = importlib.util.spec_from_file_location("bundle_info", SCRIPT)
BUNDLE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUNDLE)


class BundleIdentityTests(unittest.TestCase):
    def test_distribution_preserves_update_and_handler_contracts(self):
        with (BUNDLE.ROOT / "apps/browser/macos/Bay-macOS/Info.plist").open("rb") as file:
            shipping = plistlib.load(file)
        actual = BUNDLE.distribution_info("1.5.4-nightly.3", "42.3", "nightly")
        for key in (
            "CFBundleDocumentTypes", "CFBundleURLTypes", "SUPublicEDKey", "SUFeedURL",
            "SUAutomaticallyUpdate", "SUEnableAutomaticChecks", "SUScheduledCheckInterval",
            "NSDockTilePlugIn", "NSUserActivityTypes", "OSAScriptingDefinition",
            "NSCameraUsageDescription", "NSMicrophoneUsageDescription",
            "NSBluetoothAlwaysUsageDescription", "NSLocalNetworkUsageDescription",
            "NSCalendarsFullAccessUsageDescription", "NSAppTransportSecurity",
        ):
            with self.subTest(key=key):
                self.assertEqual(actual[key], shipping[key])
        self.assertEqual(actual["CFBundleIdentifier"], "in.krishkalaria.bay")
        self.assertEqual(actual["CFBundleExecutable"], "Bay")
        self.assertEqual(actual["CFBundleName"], "Bay")
        self.assertEqual(actual["CFBundleShortVersionString"], "1.5.4-nightly.3")
        self.assertEqual(actual["CFBundleVersion"], "42.3")
        self.assertEqual(actual["BayUpdateChannel"], "nightly")
        self.assertEqual(actual["LSMinimumSystemVersion"], "14.0")
        self.assertNotIn("$(", str(actual))

    def test_bad_versions_cannot_reach_release_identity(self):
        for version, build, channel in (("../bad", "42", "nightly"), ("1.5.4", "x", "nightly"), ("1.5.4", "42", "beta")):
            with self.subTest(version=version, build=build, channel=channel):
                with self.assertRaises(ValueError):
                    BUNDLE.distribution_info(version, build, channel)

    def test_gpui_stable_release_stops_before_build_or_signing(self):
        result = subprocess.run(
            ["bash", str(BUNDLE.ROOT / "scripts/release.sh"), "1.7.1", "--runtime", "gpui", "--channel", "stable", "--phase", "build"],
            capture_output=True, text=True, check=False,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("GPUI releases are nightly-only", result.stderr)

    def test_entitlements_keep_existing_chromium_keychain_groups(self):
        path = BUNDLE.ROOT / "apps/browser/macos/Bay-macOS/Bay.entitlements"
        with path.open("rb") as file:
            entitlements = plistlib.load(file)
        groups = entitlements["keychain-access-groups"]
        self.assertEqual(groups, [
            "$(AppIdentifierPrefix)$(PRODUCT_BUNDLE_IDENTIFIER).webauthn",
            "$(AppIdentifierPrefix)$(PRODUCT_BUNDLE_IDENTIFIER).unexportable-keys",
            "$(AppIdentifierPrefix)$(PRODUCT_BUNDLE_IDENTIFIER).secure-payment-confirmation",
        ])
        self.assertNotIn("com.apple.developer.web-browser.public-key-credential", entitlements)


if __name__ == "__main__":
    unittest.main()
