#!/usr/bin/env python3
"""Checks every `bay computer` tool on a real desktop, against a small app that writes down what reached it.

    scripts/computer/check.py <bay> [--isolated]

It installs the desktop driver, opens test-app.py (Linux) or test-app.ps1 (Windows) and drives it through
`bay computer mcp`. It moves the real pointer, so run it on a spare desktop: CI does, under Xvfb and on Windows.
With --isolated it first turns on Bay's own display and works there.
"""
import json
import os
import pathlib
import queue
import subprocess
import sys
import tempfile
import threading
import time

here = pathlib.Path(__file__).resolve().parent
bay = str(pathlib.Path(sys.argv[1]).resolve())
isolated = ["--isolated"] if "--isolated" in sys.argv else []
work = pathlib.Path(tempfile.mkdtemp())
root = ["--data-dir", str(work / "data")]
state_file = work / "state.json"
windows = os.name == "nt"


def command(*args, ok=True):
    result = subprocess.run([bay, "computer", *args, "--json", *root], capture_output=True, encoding="utf-8", timeout=600)
    if ok and result.returncode:
        sys.exit(f"bay computer {' '.join(args)} failed: {result.stdout}{result.stderr}")
    return result


def until(ready, seconds=20):
    """The first true value of `ready`, or its last one."""
    end = time.time() + seconds
    while True:
        value = ready()
        if value or time.time() > end:
            return value
        time.sleep(0.1)


def state():
    try:
        return json.loads(state_file.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


class Mcp:
    def __init__(self):
        self.process = subprocess.Popen(
            [bay, "computer", "mcp", *isolated, *root], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.lines = queue.Queue()
        threading.Thread(target=lambda: [self.lines.put(line) for line in self.process.stdout], daemon=True).start()
        self.next = 0

    def request(self, method, params):
        self.next += 1
        message = {"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}
        self.process.stdin.write((json.dumps(message) + "\n").encode())
        self.process.stdin.flush()
        return json.loads(self.lines.get(timeout=60))["result"]

    def call(self, tool, **params):
        """The tool's result, or its error as text."""
        result = self.request("tools/call", {"name": tool, "arguments": params})
        text = result["content"][0]["text"]
        return text if result.get("isError") else json.loads(text)


failures = []


def check(name, ok, seen=""):
    print("pass" if ok else "FAIL", name, "" if ok else f"– {str(seen)[:600]}", flush=True)
    if not ok:
        failures.append(name)


refused = command("call", "list_apps", ok=False)
check("tools ask for setup first", "bay computer setup" in refused.stderr, refused)
command("setup")
command("setup")  # a second time replaces the first

app = ["python3", str(here / "test-app.py"), str(state_file)]
if windows:
    script = str(here / "test-app.ps1")
    app = ["powershell", "-ExecutionPolicy", "Bypass", "-STA", "-File", script, "-Out", str(state_file)]
elif isolated:
    command("display", "on")
    # Not through command(): a program name with options must come last.
    app = [bay, "computer", *root, "display", "run", *app]
else:
    entry = pathlib.Path.home() / ".local/share/applications/bay-computer-check.desktop"
    entry.parent.mkdir(parents=True, exist_ok=True)
    launcher = work / "second"
    launcher.write_text(f"#!/bin/sh\nexec python3 '{here / 'test-app.py'}' '{work / 'second.json'}' 'Second App'\n")
    launcher.chmod(0o755)
    entry.write_text(f"[Desktop Entry]\nType=Application\nName=Second App\nExec={launcher}\n")
running = subprocess.Popen(app)
try:
    until(state)
    doctor = command("doctor", *isolated, ok=False)
    check("doctor is content", json.loads(doctor.stdout)["ok"], doctor.stdout)

    mcp = Mcp()
    mcp.request("initialize", {})
    names = [tool["name"] for tool in mcp.request("tools/list", {})["tools"]]
    check("ten tools", len(names) == 10, names)

    found = until(lambda: [w for w in mcp.call("list_windows")["windows"] if w["title"].startswith("Trial App")])
    check("list_windows finds the app", found, mcp.call("list_windows"))
    window = found[0]["window"]
    apps = mcp.call("list_apps")
    check("list_apps finds the app", any(a["pid"] == found[0]["pid"] for a in apps["apps"]), apps)
    check("focus_app", mcp.call("focus_app", app="Trial App").get("window") == window)

    def element(title):
        tree = mcp.call("accessibility_tree", window=window)
        return next(e for e in tree["elements"] if e.get("title") == title)

    def middle(title):
        frame = element(title)["frame"]
        return {"x": frame["x"] + frame["w"] / 2, "y": frame["y"] + frame["h"] / 2}

    def expect(name, reply, ready):
        check(name, until(lambda: ready(state()), 5), (reply, state()))

    shot = mcp.call("screenshot", out=str(work / "screen.png"))
    check("screenshot", (work / "screen.png").read_bytes().startswith(b"\x89PNG") and shot["size"][0] >= 640, shot)
    shot = mcp.call("screenshot", window=window, out=str(work / "window.png"))
    check("window screenshot", shot["size"][0] <= 600, shot)

    button, notes = middle("Count me"), middle("Notes")
    expect("click", mcp.call("click", **button), lambda s: s["clicks"] == 1)
    expect("double click", mcp.call("click", count=2, **button), lambda s: s["clicks"] == 3)
    expect("right click", mcp.call("click", button="right", **button), lambda s: s["right"] == 1)
    mcp.call("click", **notes)
    expect("type_text", mcp.call("type_text", text="Héllo wörld 1"), lambda s: s["text"] == "Héllo wörld 1")
    mcp.call("press_key", key="ctrl+a")
    expect("press_key", mcp.call("press_key", key="backspace"), lambda s: s["text"] == "")
    expect("shifted key", mcp.call("press_key", key="P"), lambda s: s["text"] == "P")
    below = {"x": notes["x"], "y": notes["y"] + 100}
    expect("scroll", mcp.call("scroll", dy=-500, **below), lambda s: s["scroll"] > 0)

    clicked = mcp.call("click", element=element("Count me")["element"])
    expect("click an element", clicked, lambda s: s["clicks"] == 4)
    typed = mcp.call("type_text", element=element("Notes")["element"], text="from element")
    expect("type into an element", typed, lambda s: "from element" in s["text"])
    single = command("call", "click", *isolated, "-p", f"element={element('Count me')['element']}", ok=False)
    expect("a command of its own reuses the element", single, lambda s: s["clicks"] == 5)

    if not isolated:
        name = "notepad" if windows else "Second App"
        opened = mcp.call("open_app", app=name)
        seen = until(lambda: name.lower() in json.dumps(mcp.call("list_windows")).lower())
        check("open_app", seen, (opened, mcp.call("list_windows")))

    mcp.process.stdin.close()
    check("the server ends with its input", mcp.process.wait(15) == 0)
finally:
    if isolated:
        command("display", "off")
    running.kill()
sys.exit(f"{len(failures)} failed: {', '.join(failures)}" if failures else 0)
