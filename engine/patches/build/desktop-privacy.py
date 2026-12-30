"""Run the direct Chromium privacy phases with the Windows and Linux pin and patches."""
import argparse
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import types

BUILD = Path(__file__).resolve().parent
# direct-privacy.py skips these for macOS.
APPLIED = {
    'win': ('extra/ungoogled-chromium/disable-download-quarantine.patch',),
    'linux': ('extra/inox-patchset/0016-chromium-sandbox-pie.patch',
              'extra/ungoogled-chromium/remove-disable-setuid-sandbox-as-bad-flag.patch'),
}


def run_exact(args, *, input=None, text=False, **options):
    # Text pipes on Windows turn LF into CRLF, and git then rejects the patch.
    if input is not None:
        input = input.encode('utf-8')
    return subprocess.run(args, input=input, **options)


def policy_for(platform):
    # macOS fingerprints the direct policy when preparing a checkout. Keep the
    # other platforms' settings separate and load a private copy for this run.
    spec = importlib.util.spec_from_file_location('direct_privacy', BUILD / 'direct-privacy.py')
    policy = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(policy)
    policy.PIN = json.loads((BUILD / 'engine-lock.json').read_text())['ungoogledCommit']
    policy.SKIP.difference_update(APPLIED[platform])
    policy.subprocess = types.SimpleNamespace(run=run_exact, check_output=subprocess.check_output)
    return policy


if __name__ == '__main__':
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument('--platform', required=True, choices=sorted(APPLIED))
    args, rest = parser.parse_known_args()
    sys.argv[1:] = rest
    policy_for(args.platform).main()
