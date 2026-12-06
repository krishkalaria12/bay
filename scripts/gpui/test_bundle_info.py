"""Distribution identity must remain compatible with the React Native app."""
import importlib.util
import os
import plistlib
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("bundle-info.py")
SPEC = importlib.util.spec_from_file_location("bundle_info", SCRIPT)
BUNDLE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUNDLE)


class BundleIdentityTests(unittest.TestCase):
    def test_distribution_selects_binary_before_extra_compiler_flags(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            framework = root / "Chromium Framework.framework"
            framework.mkdir()
            binary = framework / "Chromium Framework"
            binary.touch()
            binary.chmod(0o755)
            sparkle = root / "Sparkle.framework"
            sparkle.mkdir()
            (sparkle / "Sparkle").touch()
            capture = root / "cargo-args"
            stub = root / "cargo-stub.sh"
            stub.write_text('cargo() { printf "%s\\n" "$@" > "$BAY_CARGO_CAPTURE"; return 73; }\n')
            result = subprocess.run(
                ["bash", str(SCRIPT.with_name("build-app.sh")), "--distribution", "--out", str(root / "out")],
                env={**os.environ, "BASH_ENV": str(stub), "BAY_CARGO_CAPTURE": str(capture),
                     "NNCORE_FRAMEWORK": str(framework), "SPARKLE_FRAMEWORK": str(sparkle),
                     "BAY_VERSION": "1.5.4-nightly.3", "BAY_BUILD": "42.3", "BAY_UPDATE_CHANNEL": "nightly"},
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 73, result.stderr)
            args = capture.read_text().splitlines()
        compiler_flags = args.index("--")
        self.assertEqual(args[0], "rustc")
        self.assertEqual(args[args.index("--bin") + 1], "bay-gpui")
        self.assertLess(args.index("--bin"), compiler_flags)
        self.assertIn("split-debuginfo=packed", args[compiler_flags + 1:])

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
