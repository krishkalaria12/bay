#!/usr/bin/env python3
"""Apply Bay's direct Chromium privacy policy once per fresh Chromium tree.

Run patches after the host hooks, then domains before the Bay series. The
driver owns checkout and recovery. Discard a partially patched tree on error.
"""
import argparse
import fnmatch
import json
from pathlib import Path
import subprocess
import sys
import tempfile

SKIP = {
    # Keep Safe Browsing compiled for Bay's local feeds. Reporting patches
    # still apply and domain substitution cuts the Google endpoints.
    'core/inox-patchset/0001-fix-building-without-safebrowsing.patch',
    'core/ungoogled-chromium/fix-building-without-safebrowsing.patch',
    'core/ungoogled-chromium/remove-unused-preferences-fields.patch',
    'core/ungoogled-chromium/move-js-optimizer-unfamiliar-sites.patch',
    # No binary pruning, and mDNS and service discovery remain enabled.
    'core/ungoogled-chromium/fix-building-with-prunned-binaries.patch',
    'extra/ungoogled-chromium/fix-building-without-mdns-and-service-discovery.patch',
    # Preserve macOS quarantine and store installs/updates.
    'extra/ungoogled-chromium/disable-download-quarantine.patch',
    'core/ungoogled-chromium/disable-webstore-urls.patch',
}
LINUX_ONLY = {
    'extra/inox-patchset/0016-chromium-sandbox-pie.patch',
    'extra/ungoogled-chromium/remove-disable-setuid-sandbox-as-bad-flag.patch',
}
EXCLUDE = {
    # Both hunks disable local autofill.
    'extra/inox-patchset/0006-modify-default-prefs.patch':
        'components/autofill/core/common/autofill_prefs.cc',
    'core/inox-patchset/0005-disable-default-extensions.patch':
        'extensions/browser/webstore_installer.cc',
}


def replace_once(text, old, new):
    if text.count(old) != 1:
        raise SystemExit(f'Expected one privacy patch anchor: {old!r}')
    return text.replace(old, new)


def adapt(name, patch):
    if name == 'extra/ungoogled-chromium/remove-uneeded-ui.patch':
        # The skipped preferences patch would have removed this dialog.
        patch = replace_once(
            patch,
            '-  </cr-link-row>\n </settings-subpage>\n <!--_html_template_end_-->`;\n }\n',
            '-  </cr-link-row>\n   ${this.showDisableSafebrowsingDialog_ ? html`\n'
            '     <settings-simple-confirmation-dialog\n'
            '         title-text="$i18n{safeBrowsingDisableDialog}"\n')
    if name == 'extra/inox-patchset/0006-modify-default-prefs.patch':
        # Keep local password saving and autofill. Auto sign-in stays off.
        patch = replace_once(
            patch,
            '-      prefs::kCredentialsEnableService, true,\n'
            '+      prefs::kCredentialsEnableService, false,\n',
            '       prefs::kCredentialsEnableService, true,\n')
    return patch


def patches(src, ug, platform='mac'):
    root = ug / 'patches'
    names = [line.strip() for line in (root / 'series').read_text().splitlines()
             if line.strip() and not line.lstrip().startswith('#')]
    for name in names:
        if name in SKIP or (name in LINUX_ONLY and platform != 'linux'):
            print('Skipping', name)
            continue
        print('Applying', name, flush=True)
        args = ['git', 'apply', '-p1']
        if name in EXCLUDE:
            args.append('--exclude=' + EXCLUDE[name])
        subprocess.run(args, cwd=src, input=adapt(name, (root / name).read_text()),
                       text=True, check=True)

    # disable-ai turns off ScreenAI but the macOS sandbox still links it.
    client = src / 'chrome/browser/chrome_content_browser_client.cc'
    text = client.read_text()
    include = '#include "services/network/public/cpp/web_sandbox_flags.h"\n'
    start = '  if (sandbox_type == sandbox::mojom::Sandbox::kScreenAI) {\n'
    end = '        screen_ai_binary_path.value());\n  }\n'
    text = replace_once(text, include, include + '#include "services/screen_ai/buildflags/buildflags.h"\n')
    text = replace_once(text, start, '#if BUILDFLAG(ENABLE_SCREEN_AI_SERVICE)\n' + start)
    client.write_text(replace_once(text, end, end + '#endif  // BUILDFLAG(ENABLE_SCREEN_AI_SERVICE)\n'))


def domains(src, ug):
    keep = Path(__file__).with_name('domsub-keep-store.txt')
    patterns = [line.strip() for line in keep.read_text().splitlines()
                if line.strip() and not line.lstrip().startswith('#')]
    paths = (ug / 'domain_substitution.list').read_text().splitlines()
    with tempfile.TemporaryDirectory(prefix='bay-domains-') as scratch:
        filtered = Path(scratch) / 'domains.list'
        filtered.write_text(''.join(path + '\n' for path in paths if path and
                                    not any(fnmatch.fnmatchcase(path, p) for p in patterns)))
        subprocess.run([sys.executable, 'utils/domain_substitution.py', 'apply',
                        '-r', 'domain_regex.list', '-f', filtered, src], cwd=ug, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--platform', choices=('mac', 'linux'), default='mac')
    parser.add_argument('--src', required=True, type=Path)
    parser.add_argument('--ungoogled', required=True, type=Path)
    parser.add_argument('--phase', required=True, choices=('patches', 'domains'))
    args = parser.parse_args()
    ug = args.ungoogled.resolve(strict=True)
    head = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ug, text=True).strip()
    if args.platform == 'linux':
        lock = json.loads(Path(__file__).with_name('engine-lock.json').read_text())['platforms']['linux']
    else:
        lock = json.loads(Path(__file__).with_name('mac-engine-lock.json').read_text())
    pin = lock['ungoogledCommit']
    if head != pin:
        parser.error(f'expected ungoogled-chromium {pin}, got {head}')
    src = args.src.resolve(strict=True)
    if args.phase == 'patches':
        patches(src, ug, args.platform)
    else:
        domains(src, ug)


if __name__ == '__main__':
    main()
