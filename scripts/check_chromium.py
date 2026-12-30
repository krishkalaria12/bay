"""Compare the shipping engine with official desktop release metadata."""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

REPO = Path(__file__).resolve().parents[1]
LOCK = REPO / "engine/patches/build/engine-lock.json"
PREBUILTS = REPO / "packages/chromium/prebuilt-engines.tsv"
CANDIDATE = LOCK.with_name("mac-engine-lock.json")
HISTORY = ("https://versionhistory.googleapis.com/v1/chrome/platforms/mac_arm64/channels/stable/"
           "versions/all/releases?filter=fraction%3E0.5,endtime%3Dnone&pageSize=5")
BLOG = "https://chromereleases.googleblog.com"
ATOM = "{http://www.w3.org/2005/Atom}"
SECURITY = BLOG + "/feeds/posts/default/-/Desktop%20Update/Stable%20updates?max-results=25"
UNGOOGLED = "https://api.github.com/repos/ungoogled-software/ungoogled-chromium/releases/latest"
RELEASES = "https://github.com/ungoogled-software/ungoogled-chromium/releases"
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+"
CVE = r"CVE-[0-9]{4}-[0-9]{4,}"
LEVELS = ("Critical", "High", "Medium", "Low")
MARKER = "<!-- bay-chromium-updates -->"


def get(url):
    return subprocess.check_output(
        ["curl", "-fsSL", "--retry", "2", "--retry-max-time", "35", "--max-time", "20", url],
        text=True, timeout=65)


def version(text):
    if not re.fullmatch(VERSION, text):
        raise ValueError("invalid Chromium version")
    return tuple(map(int, text.split(".")))


def patch_version(text):
    base, _, revision = text.partition("-")
    if not re.fullmatch(r"[0-9]+", revision):
        raise ValueError("invalid ungoogled Chromium revision")
    return (*version(base), int(revision))


@dataclass(frozen=True)
class Pin:
    chromium: str
    ungoogled: str

    @classmethod
    def read(cls, path, platform=None):
        data = json.loads(path.read_text())
        if platform == "linux":
            data = {**data, **data.get("platforms", {}).get("linux", {})}
        version(data["chromium"])
        patch_version(data["ungoogledVersion"])
        return cls(data["chromium"], data["ungoogledVersion"])


def stable_version(data):
    # A 0% control group or a staged preview is not the generally served Stable version.
    return max((r["version"] for r in data["releases"]
                if r["fraction"] > 0.5 and not r["serving"].get("endTime")), key=version)


def latest_patch(data):
    if data["prerelease"] or data["draft"]:
        raise ValueError("expected a published ungoogled release")
    patch_version(data["tag_name"])
    return data["tag_name"]


class PostText(HTMLParser):
    def __init__(self, html):
        super().__init__()
        self.parts = []
        self.feed(html)
        self.close()
        self.text = " ".join(" ".join(self.parts).split())

    def handle_data(self, data):
        self.parts.append(data)


@dataclass(frozen=True)
class Bulletin:
    fixed: str
    url: str
    fixes: dict[str, list[str]]
    exploited: list[str]

    @property
    def severity(self):
        return next((level for level in LEVELS if level in self.fixes), "Routine")

    @property
    def urgent(self):
        return bool(self.exploited) or self.severity == "Critical"

    def summary(self):
        details = []
        if self.exploited:
            details.append("exploitation reported in the wild (" + ", ".join(self.exploited) + ")")
        for level in LEVELS:
            ids = self.fixes.get(level, [])
            if ids:
                sample = ", ".join(ids[:4]) + (" …" if len(ids) > 4 else "")
                details.append(f"{level} ({len(ids)}) {sample}")
        return f"- [Chrome {self.fixed}]({self.url}) — " + (" · ".join(details) or "no rated fixes listed")


def desktop_floor(text, platform):
    # Both versions in e.g. "123.0.4.9/.10 for Windows and Mac" include the
    # announced fixes. Only use a version attributed to the requested platform.
    label = {"mac": "Mac(?:OS)?", "linux": "Linux", "windows": "Windows"}[platform]
    matches = re.findall(
        rf"\b({VERSION})(?:\s*/\s*\.?({VERSION}|[0-9]+))?\s+(?:(?:for|on|to)\s+)?"
        rf"\(?(?:(?:Windows|Linux|Mac(?:OS)?)\s*(?:,|/|and|&)\s*)*(?:and\s+)?{label}\b",
        text, re.I)
    if len(set(matches)) != 1:
        raise ValueError(f"cannot identify the {platform} Stable version")
    base, alternate = matches[0]
    if not alternate:
        return base
    if "." not in alternate:
        alternate = base.rsplit(".", 1)[0] + "." + alternate
    if version(alternate)[:3] != version(base)[:3]:
        raise ValueError(f"ambiguous {platform} Stable branches")
    return min(base, alternate, key=version)


def parse_post(entry, platform):
    link = entry.find(ATOM + "link[@rel='alternate']")
    url = link.get("href", "") if link is not None else ""
    if not re.fullmatch(re.escape(BLOG) + r"/[0-9]{4}/[0-9]{2}/[\w.-]+\.html", url):
        raise ValueError("missing official desktop announcement link")
    text = PostText(entry.findtext(ATOM + "content") or "").text
    fixed = desktop_floor(text, platform)
    fixes = {}
    for level, cve in re.findall(rf"\b(Critical|High|Medium|Low)\s*:?\s*({CVE})\b", text, re.I):
        fixes.setdefault(level.title(), set()).add(cve.upper())
    notices = [sentence for sentence in text.lower().split(".")
               if "exploit" in sentence and "in the wild" in sentence]
    exploited = sorted(set(re.findall(CVE, " ".join(notices).upper())))
    if notices and not exploited:
        exploited = ["CVE unspecified"]
    if "CVE-" in text and not fixes and not exploited:
        raise ValueError(f"cannot read security ratings in {url}")
    return Bulletin(fixed, url, {k: sorted(v) for k, v in fixes.items()}, exploited)


def bulletins(xml, errors, platform="mac"):
    posts = []
    for entry in ET.fromstring(xml).findall(ATOM + "entry"):
        title = (entry.findtext(ATOM + "title") or "").strip()
        if title.lower() != "stable channel update for desktop":
            continue
        try:
            posts.append(parse_post(entry, platform))
        except ValueError as exc:
            # Keep known fixes from other entries, even when a post changes format.
            print(f"Chrome announcement check failed: {exc}", file=sys.stderr)
            if "unreadable desktop announcements" not in errors:
                errors.append("unreadable desktop announcements")
    if not posts:
        raise ValueError("no desktop Stable announcements found")
    return sorted(posts, key=lambda post: version(post.fixed), reverse=True)


@dataclass
class Report:
    pin: Pin
    candidate: Pin | None
    stable: str | None
    patch: str | None
    missing: list[Bulletin]
    errors: list[str]

    @property
    def blocked(self):
        return any(post.exploited or post.severity in ("Critical", "High") for post in self.missing)

    @property
    def severity(self):
        if any(post.urgent for post in self.missing):
            return "Urgent"
        return next((level for level in LEVELS if any(p.severity == level for p in self.missing)), "Routine")

    @property
    def target(self):
        chromium = max([self.pin.chromium, self.stable or self.pin.chromium, *(p.fixed for p in self.missing)], key=version)
        patch = max(self.pin.ungoogled, self.patch or self.pin.ungoogled, key=patch_version)
        return Pin(chromium, patch)

    def behind(self, target):
        return (version(self.pin.chromium) < version(target.chromium)
                or patch_version(self.pin.ungoogled) < patch_version(target.ungoogled))

    def markdown(self):
        lines = [f"Shipping Chromium **{self.pin.chromium}**, ungoogled **{self.pin.ungoogled}**."]
        if self.candidate:
            lines.append(f"macOS candidate only — Chromium {self.candidate.chromium}, ungoogled {self.candidate.ungoogled}.")
        if self.stable:
            lines.append(f"[Chrome Stable for Apple silicon]({HISTORY}) {self.stable}.")
        if self.patch:
            lines.append(f"[Latest ungoogled release]({RELEASES}/tag/{self.patch}) {self.patch}.")
        if self.blocked:
            lines.append("**Release blocked** — a newer desktop Stable announcement reports "
                         "exploitation in the wild or a High or Critical fix.")
        if self.missing:
            lines.append("Newer desktop Stable announcements\n\n" + "\n".join(p.summary() for p in self.missing))
        if self.errors:
            lines.append("**Incomplete check** — unavailable metadata from " + ", ".join(self.errors) + ".")
        elif self.behind(self.target):
            lines.append("Review the fixes and ungoogled patches, validate the desktop builds and update the shipping lock.")
        else:
            lines.append(f"No newer updates found in the checked [desktop announcements]({SECURITY}).")
        return "\n\n".join(lines)


def registered_mac_engine():
    """Only a framework recorded for the committed engine tree can replace the shipping pin."""
    if not CANDIDATE.exists() or not PREBUILTS.exists():
        return False
    revision = json.loads(CANDIDATE.read_text()).get("chromiumCommit", "")
    if not re.fullmatch("[0-9a-f]{40}", revision):
        return False
    tree = subprocess.check_output(["git", "rev-parse", "HEAD:engine"], cwd=REPO, text=True).strip()
    rows = [line.split() for line in PREBUILTS.read_text().splitlines() if line.startswith(tree + "\t")]
    if len(rows) != 1 or len(rows[0]) != 7 or rows[0][4] != revision:
        return False
    committed = subprocess.check_output(["git", "show", "HEAD:engine/patches/build/mac-engine-lock.json"],
                                        cwd=REPO, text=True)
    return committed == CANDIDATE.read_text()


def check(gate, require_prebuilt=False, platform="mac"):
    registered = platform == "mac" and registered_mac_engine()
    if require_prebuilt and not registered:
        raise ValueError("No matching macOS prebuilt and Chromium revision for the committed engine tree")
    pin = Pin.read(CANDIDATE if registered else LOCK, platform)
    errors = []

    def fetch(name, url, parse):
        try:
            return parse(get(url))
        except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, AttributeError, ET.ParseError) as exc:
            print(f"{name} check failed: {exc}", file=sys.stderr)
            errors.append(name)
            return None

    posts = fetch("Chrome security announcements", SECURITY, lambda raw: bulletins(raw, errors, platform))
    missing = [p for p in posts or [] if version(p.fixed) > version(pin.chromium)]
    candidate = stable = patch = None
    if not gate:
        stable = fetch("Chrome Stable", HISTORY, lambda raw: stable_version(json.loads(raw)))
        patch = fetch("ungoogled Chromium", UNGOOGLED, lambda raw: latest_patch(json.loads(raw)))
        if not registered and CANDIDATE.exists():
            candidate = Pin.read(CANDIDATE)
    return Report(pin, candidate, stable, patch, missing, errors)


def github(path, method="GET", **fields):
    args = ["gh", "api", "repos/{owner}/{repo}/issues" + path]
    if method == "GET":
        pages = subprocess.check_output([*args, "--paginate", "--slurp"], text=True)
        return [item for page in json.loads(pages) for item in page
                if (item.get("user") or {}).get("login") == "github-actions[bot]"]
    return json.loads(subprocess.check_output([*args, "--method", method, "--input", "-"],
                                              input=json.dumps(fields), text=True))


def notify(number, posts):
    urgent = [p for p in posts if p.urgent]
    if not urgent:
        return
    path = f"/{number}/comments"
    past = "\n".join(c["body"] for c in github(path + "?per_page=100"))
    alerts = []
    for post in urgent:
        key = json.dumps([post.fixed, post.fixes.get("Critical"), post.exploited])
        marker = f"<!-- bay-alert {hashlib.sha256(key.encode()).hexdigest()} -->"
        if marker not in past:
            alerts.append(f"{post.summary()} {marker}")
            past += marker
    if alerts:
        contact = os.environ["CHROMIUM_SECURITY_CONTACT"].removeprefix("@")
        if not re.fullmatch(r"[A-Za-z0-9-]+(?:/[A-Za-z0-9_-]+)?", contact):
            raise ValueError("invalid CHROMIUM_SECURITY_CONTACT")
        github(path, "POST", body=f"@{contact} **Urgent Chromium security update**\n\n" + "\n".join(alerts))


def sync_issue(report):
    issues = github("?creator=github-actions%5Bbot%5D&state=all&per_page=100")
    issue = next((i for i in issues if "pull_request" not in i and (i["body"] or "").startswith(MARKER)), None)
    target = report.target
    active = report.behind(target)
    if issue and issue["state"] == "open":
        # Never resolve an update because a feed regressed or an announcement disappeared.
        old = re.search(r"<!-- targets (\S+) (\S+) -->", issue["body"])
        if (not old or version(target.chromium) < version(old[1])
                or patch_version(target.ungoogled) < patch_version(old[2])):
            report.errors.append("previously tracked targets")
        if report.errors:
            notify(issue["number"], report.missing)
            return
    elif not active:
        return

    body = f"{MARKER}\n<!-- targets {target.chromium} {target.ungoogled} -->\n\n{report.markdown()}"
    status = report.severity if active else "Resolved"
    fields = {"title": f"[{status}] Chromium security and engine updates", "body": body}
    if issue:
        fields["state"] = "open" if active else "closed"
        if any(issue[k] != v for k, v in fields.items()):
            github(f"/{issue['number']}", "PATCH", **fields)
    else:
        issue = github("", "POST", **fields)
    notify(issue["number"], report.missing)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--gate", action="store_true", help="check shipping security fixes only")
    modes.add_argument("--sync-issue", action="store_true", help="maintain the GitHub tracking issue")
    parser.add_argument("--prebuilt", action="store_true", help="require the registered macOS framework")
    parser.add_argument("--platform", choices=("mac", "linux", "windows"), default="mac",
                        help="desktop platform to check with --gate (default: mac)")
    args = parser.parse_args(argv)
    if args.platform != "mac" and (not args.gate or args.prebuilt):
        parser.error("Linux and Windows require --gate without --prebuilt")
    try:
        report = check(args.gate, args.prebuilt, args.platform)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        print(f"Chromium pin check failed: {exc}", file=sys.stderr)
        return 2
    if args.sync_issue:
        sync_issue(report)
    print(report.markdown())
    if args.gate and report.blocked:
        return 1
    if report.errors:
        return 2
    return int(not args.gate and not args.sync_issue and report.behind(report.target))


if __name__ == "__main__":
    sys.exit(main())
