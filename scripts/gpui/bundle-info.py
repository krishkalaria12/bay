#!/usr/bin/env python3
"""Write the GPUI distribution's identity from the shipping app's plist."""
import argparse
import plistlib
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def distribution_info(version, build, channel):
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-nightly\.\d+)?", version):
        raise ValueError("version must be a stable or nightly version")
    if not re.fullmatch(r"\d+(?:\.\d+)*", build):
        raise ValueError("build must be a dotted numeric build")
    if channel not in ("nightly", "stable"):
        raise ValueError("channel must be nightly or stable")
    with (ROOT / "packaging/macos/Info.plist").open("rb") as file:
        info = plistlib.load(file)
    values = {
        "BAY_UPDATE_CHANNEL": channel,
        "DEVELOPMENT_LANGUAGE": "en",
        "EXECUTABLE_NAME": "Bay",
        "PRODUCT_BUNDLE_IDENTIFIER": "in.krishkalaria.bay",
        "PRODUCT_NAME": "Bay",
        "PRODUCT_BUNDLE_PACKAGE_TYPE": "APPL",
        "MARKETING_VERSION": version,
        "CURRENT_PROJECT_VERSION": build,
        "MACOSX_DEPLOYMENT_TARGET": "14.0",
    }

    def expand(value):
        if isinstance(value, str):
            return re.sub(r"\$\(([^)]+)\)", lambda match: values[match[1]], value)
        if isinstance(value, dict):
            return {key: expand(item) for key, item in value.items()}
        if isinstance(value, list):
            return [expand(item) for item in value]
        return value

    info = expand(info)
    if channel == "nightly":
        # Its own name beside a stable Bay.app: the Dock, the menu bar and Finder all say Bay Nightly.
        info["CFBundleName"] = info["CFBundleDisplayName"] = "Bay Nightly"
    info.pop("RCTNewArchEnabled", None)
    info["CFBundleIconFile"] = "AppIcon.icns"
    info["BayUIRuntime"] = "gpui"
    info["NSHighResolutionCapable"] = True
    info["NSSupportsAutomaticGraphicsSwitching"] = True
    return info


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--build", required=True)
    parser.add_argument("--channel", choices=("nightly", "stable"), required=True)
    args = parser.parse_args()
    with args.output.open("wb") as file:
        plistlib.dump(distribution_info(args.version, args.build, args.channel), file)
