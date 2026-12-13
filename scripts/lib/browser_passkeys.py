"""Select and verify the browser entitlement against a decoded Developer ID profile."""

import plistlib
import subprocess
import sys

KEY = "com.apple.developer.web-browser.public-key-credential"


def granted(profile):
    granted = profile["Entitlements"].get(KEY, False)
    if not isinstance(granted, bool):
        raise ValueError("invalid browser passkey entitlement in provisioning profile")
    return granted


def template(profile):
    return "Bay-ICloudPasskeys.entitlements" if granted(profile) else "Bay.entitlements"


def verify(profile, signed):
    # Chromium can treat even a false entitlement as present. Omit it entirely.
    if granted(profile):
        if signed.get(KEY) is not True:
            raise ValueError("the profile grants browser passkeys but the app lacks the entitlement")
    elif KEY in signed:
        raise ValueError("the app declares browser passkeys without a grant in its profile")


if __name__ == "__main__":
    mode, path = sys.argv[1:]
    profile = plistlib.loads(subprocess.check_output(["/usr/bin/security", "cms", "-D", "-i", path]))
    if mode == "select":
        print(template(profile))
    elif mode == "verify":
        verify(profile, plistlib.loads(sys.stdin.buffer.read()))
    else:
        sys.exit("expected select or verify")
