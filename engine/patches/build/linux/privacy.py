"""Run the direct Chromium privacy phases with Linux's pin and sandbox patches."""
import importlib.util
import json
from pathlib import Path

BUILD = Path(__file__).resolve().parents[1]


def linux_policy():
    # macOS fingerprints the direct policy when preparing a checkout. Keep
    # Linux-only settings separate and load a private copy for this invocation.
    spec = importlib.util.spec_from_file_location('direct_privacy', BUILD / 'direct-privacy.py')
    policy = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(policy)
    lock = json.loads((BUILD / 'engine-lock.json').read_text())['platforms']['linux']
    policy.PIN = lock['ungoogledCommit']
    policy.SKIP.remove('extra/inox-patchset/0016-chromium-sandbox-pie.patch')
    policy.SKIP.remove('extra/ungoogled-chromium/remove-disable-setuid-sandbox-as-bad-flag.patch')
    return policy


if __name__ == '__main__':
    linux_policy().main()
