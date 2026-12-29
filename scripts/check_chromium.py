"""Report desktop Chromium drift without treating an unported CEF branch as an upgrade."""
import ast
import json
from pathlib import Path
import re
import subprocess
import sys

LOCK = Path(__file__).resolve().parents[1] / "engine/patches/build/engine-lock.json"
HISTORY = ("https://versionhistory.googleapis.com/v1/chrome/platforms/mac_arm64/channels/stable/"
           "versions/all/releases?filter=fraction%3E0.5,endtime%3Dnone&pageSize=5")
CEF = "https://github.com/chromiumembedded/cef.git"


def get(url):
    return subprocess.check_output(["curl", "-fsSL", "--retry", "2", "--max-time", "30", url], text=True)


def version(text):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+", text):
        raise ValueError("invalid Chromium version")
    return tuple(map(int, text.split(".")))


def stable_version(data):
    # A 0% control group or a staged preview is not the generally served Stable version.
    return max((r["version"] for r in data["releases"]
                if r["fraction"] > 0.5 and not r["serving"].get("endTime")), key=version)


def report(pin, stable, cef):
    current, upstream = version(pin), version(stable)
    lines = [f"Bay Chromium {pin}, Chrome Stable for Apple silicon {stable}."]
    if cef is None:
        lines.append(f"CEF has no branch {upstream[2]} for this Chrome milestone.")
    elif version(cef) < upstream:
        lines.append(f"CEF branch {upstream[2]} targets {cef}, behind Chrome Stable.")
    else:
        lines.append(f"CEF branch {upstream[2]} targets {cef}. Check the ungoogled patches and run the desktop builds.")
    if current < upstream:
        lines.append("Review upstream security fixes at https://chromereleases.googleblog.com/search/label/Desktop "
                     "and track outstanding patches until the engine is updated.")
    return "\n".join(lines), current < upstream


def main():
    pin = json.loads(LOCK.read_text())["chromium"]
    stable = stable_version(json.loads(get(HISTORY)))
    branch = version(stable)[2]
    head = subprocess.check_output(["git", "ls-remote", "--heads", CEF, f"refs/heads/{branch}"], text=True)
    cef = None
    if head:
        revision = head.split()[0]
        url = f"https://raw.githubusercontent.com/chromiumembedded/cef/{revision}/CHROMIUM_BUILD_COMPATIBILITY.txt"
        checkout = ast.literal_eval(get(url))["chromium_checkout"]
        cef = checkout.removeprefix("refs/tags/")
    message, behind = report(pin, stable, cef)
    print(message)
    return int(behind)


if __name__ == "__main__":
    sys.exit(main())
