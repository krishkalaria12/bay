#!/usr/bin/env python3
"""Step 3: apply ungoogled-chromium's patch series on top of the CEF-patched tree.

Reproduces the patch set this build ships (logs/ungoogled-final.tsv; the
each exception is explained in the patch list's header):
  - SKIP: not applied, with the reason;
  - PARTIAL_EXCLUDE: applied without the listed files (git apply --exclude);
  - DROP_HUNK: applied without the one hunk CEF already covers;
  - FIXUPS: small edits after the series (CEF build requirements);
  - CONTEXT: a hunk whose context assumes a skipped patch, given the context the tree has;
  - everything else: `git apply` exactly, falling back to `patch -F2`.
Run once on a fresh (CEF-patched) tree.

Usage: 03-ungoogled.py [--dry-run]
"""
import hashlib
import pathlib
import os
import re
import subprocess
import sys
import tempfile

CB = pathlib.Path(os.environ.get('CB', pathlib.Path.home() / 'chromium-build'))
SRC = pathlib.Path(os.environ.get('CHROMIUM_SRC', CB / 'chromium_git/chromium/src'))
UG = CB / 'ungoogled'
UGMAC = CB / 'ungoogled-macos'
REPORT = CB / 'logs/ungoogled-patches.tsv'
dry = '--dry-run' in sys.argv

SB = ('assumes safe_browsing_mode=0 / removed Safe Browsing prefs; Safe Browsing stays compiled in '
      '(CEF needs it) and domain substitution cuts its Google endpoints')
SKIP = {
    'core/ungoogled-chromium/fix-building-with-prunned-binaries.patch': 'assumes pruned binaries (not pruned)',
    'core/inox-patchset/0001-fix-building-without-safebrowsing.patch': SB,
    'core/ungoogled-chromium/fix-building-without-safebrowsing.patch': SB,
    'ungoogled-chromium/macos/fix-disabling-safebrowsing.patch': SB,
    'core/ungoogled-chromium/remove-unused-preferences-fields.patch': SB,
    'core/ungoogled-chromium/move-js-optimizer-unfamiliar-sites.patch': SB,
    'extra/ungoogled-chromium/fix-building-without-mdns-and-service-discovery.patch':
        'build fix for enable_mdns/enable_service_discovery=false (kept enabled)',
    # Bay needs the Chrome Web Store (install + extension auto-updates).
    'core/ungoogled-chromium/disable-webstore-urls.patch':
        'disables the Web Store and extension update checks (Bay needs both)',
    'extra/ungoogled-chromium/enable-extra-locales.patch':
        "breaks CEF's cef_strings.grd output list; not privacy-related",
}
# Linux's sandbox needs these (a PIE chrome-sandbox, and --disable-setuid-sandbox
# left alone); they touch nothing macOS or Windows builds.
LINUX_ONLY = (
    'extra/inox-patchset/0016-chromium-sandbox-pie.patch',
    'extra/ungoogled-chromium/remove-disable-setuid-sandbox-as-bad-flag.patch',
)
if not sys.platform.startswith('linux'):
    SKIP.update({rel: 'Linux-only' for rel in LINUX_ONLY})
PARTIAL_EXCLUDE = {
    # Its webstore_installer.cc hunks stub out Web Store installs; Bay
    # needs them. The default component extensions stay disabled.
    'core/inox-patchset/0005-disable-default-extensions.patch': ['extensions/browser/webstore_installer.cc'],
    'core/inox-patchset/0021-disable-rlz.patch': ['rlz/buildflags/buildflags.gni'],  # CEF requires enable_rlz
    'extra/ungoogled-chromium/add-flag-to-show-avatar-button.patch':
        ['chrome/browser/ui/views/toolbar/toolbar_view.cc'],  # conflicts with CEF's toolbar patch
    'extra/ungoogled-chromium/add-flag-for-incognito-themes.patch':
        ['chrome/browser/ui/views/frame/browser_widget.cc'],  # conflicts with CEF's frame patch
}
# The second security_page.html hunk removes the Advanced Protection link, and its trailing context assumes the
# Safe Browsing disable dialog is gone too (a patch skipped above, SB). macOS's patch takes the hunk with fuzz;
# GNU patch rejects it. Keyed by the upstream patch's SHA-256, so a new pin fails loudly rather than drifting.
CONTEXT = {
    'extra/ungoogled-chromium/remove-uneeded-ui.patch': (
        '7baa040aadda0187f8268cd7f1e46dfed64e6dde5bca8618b76137b8713dde08',
        "@@ -95,10 +90,4 @@ import {HttpsFirstModeSetting} from './s\n"
        '         @click="${this.onManageCertificatesClick_}" external>\n'
        '     </cr-link-row>\n'
        ' \n'
        '-    <cr-link-row id="advancedProtectionProgramLink" class="hr"\n'
        '-        label="$i18n{advancedProtectionProgramTitle}"\n'
        '-        sub-label="$i18n{advancedProtectionProgramDesc}"\n'
        '-        @click="${this.onAdvancedProtectionProgramLinkClick_}"\n'
        '-        external>\n'
        '-    </cr-link-row>\n'
        '   </settings-subpage>\n',
        "@@ -95,12 +90,6 @@ import {HttpsFirstModeSetting} from './s\n"
        '         @click="${this.onManageCertificatesClick_}" external>\n'
        '     </cr-link-row>\n'
        ' \n'
        '-    <cr-link-row id="advancedProtectionProgramLink" class="hr"\n'
        '-        label="$i18n{advancedProtectionProgramTitle}"\n'
        '-        sub-label="$i18n{advancedProtectionProgramDesc}"\n'
        '-        @click="${this.onAdvancedProtectionProgramLinkClick_}"\n'
        '-        external>\n'
        '-    </cr-link-row>\n'
        '     ${this.showDisableSafebrowsingDialog_ ? html`\n'
        '       <settings-simple-confirmation-dialog\n'
        '           title-text="$i18n{safeBrowsingDisableDialog}"\n'),
}
# CEF's components_gcm_disable.patch already stubs GCMClientImpl::Start, so upstream's hunk emptying it cannot
# apply. Dropped from the patch text rather than read back from `patch`'s rejects, which GNU and macOS report
# differently. Keyed by SHA-256 like CONTEXT.
DROP_HUNK = {
    'core/ungoogled-chromium/disable-gcm.patch': (
        'a8bf37e28cf71d996e0ebd4ed811f8e9f77384a566a048df8d18a8b80d96608e',
        ' void GCMClientImpl::Start(StartMode start_mode) {\n',
        'GCMClientImpl::Start hunk (CEF already stubs Start)'),
}
# Small edits after the series: (file, old text, new text).
FIXUPS = [
    # 0006-modify-default-prefs turns off saving/filling passwords, addresses
    # and cards by default; Bay uses Chrome's password manager and
    # autofill (local only). Autosign-in stays off.
    ('components/password_manager/core/browser/password_manager.cc',
     '      prefs::kCredentialsEnableService, false,', '      prefs::kCredentialsEnableService, true,'),
    ('components/autofill/core/common/autofill_prefs.cc',
     '      kAutofillProfileEnabled, false,', '      kAutofillProfileEnabled, true,'),
    ('components/autofill/core/common/autofill_prefs.cc',
     '      kAutofillCreditCardEnabled, false,', '      kAutofillCreditCardEnabled, true,'),
    # disable-ai sets enable_screen_ai_service=false, but the macOS sandbox
    # setup in ChromeContentBrowserClient (linked into libcef) still calls
    # ScreenAIInstallState unconditionally.
    ('chrome/browser/chrome_content_browser_client.cc',
     '  if (sandbox_type == sandbox::mojom::Sandbox::kScreenAI) {\n',
     '#if BUILDFLAG(ENABLE_SCREEN_AI_SERVICE)\n'
     '  if (sandbox_type == sandbox::mojom::Sandbox::kScreenAI) {\n'),
    ('chrome/browser/chrome_content_browser_client.cc',
     '        screen_ai_binary_path.value());\n  }\n',
     '        screen_ai_binary_path.value());\n  }\n'
     '#endif  // BUILDFLAG(ENABLE_SCREEN_AI_SERVICE)\n'),
    # remove-uneeded-ui drops the password leak toggle from security_page.html; the WebUI lint fails on the element
    # map entry left behind (upstream removes it in a Safe Browsing patch skipped above, SB).
    ('chrome/browser/resources/settings/privacy_page/security/security_page.ts',
     '    passwordsLeakToggle: SettingsToggleButtonElement,\n', ''),
    ('chrome/browser/chrome_content_browser_client.cc',
     '#include "services/network/public/cpp/web_sandbox_flags.h"\n',
     '#include "services/network/public/cpp/web_sandbox_flags.h"\n'
     '#include "services/screen_ai/buildflags/buildflags.h"\n'),
]


def series():
    for line in (UG / 'patches/series').read_text().splitlines():
        line = line.strip()
        if line and not line.startswith('#'):
            yield UG / 'patches', line
    if sys.platform == 'darwin':
        yield UGMAC / 'patches', 'ungoogled-chromium/macos/fix-disabling-safebrowsing.patch'


def run(cmd):
    return subprocess.run(cmd, cwd=SRC, capture_output=True, text=True)


def adjusted(rel, path, scratch):
    """The patch to apply for `rel`: upstream's, or a copy with CONTEXT's hunk or without DROP_HUNK's."""
    entry = CONTEXT.get(rel) or DROP_HUNK.get(rel)
    if entry is None:
        return path
    data = pathlib.Path(path).read_bytes()
    if hashlib.sha256(data).hexdigest() != entry[0]:
        sys.exit(f'{rel} changed upstream; recheck its {"CONTEXT" if rel in CONTEXT else "DROP_HUNK"} entry')
    text = data.decode()
    if rel in CONTEXT:
        _, old, new = entry
        assert text.count(old) == 1, f'CONTEXT hunk missing in {rel}'
        text = text.replace(old, new, 1)
    else:
        # A hunk runs from its @@ line to the next @@ or file header.
        parts = re.split(r'(?m)^(?=@@ |--- )', text)
        hunks = [i for i, part in enumerate(parts) if part.startswith('@@ ') and entry[1] in part]
        assert len(hunks) == 1, f'DROP_HUNK hunk missing in {rel}'
        del parts[hunks[0]]
        text = ''.join(parts)
    out = pathlib.Path(scratch) / pathlib.Path(rel).name
    out.write_text(text)
    return str(out)


scratch_directory = tempfile.TemporaryDirectory(prefix='bay-ungoogled-')
scratch = scratch_directory.name
rows = []
for base, rel in series():
    path = adjusted(rel, str(base / rel), scratch)
    if rel in SKIP:
        rows.append((rel, 'skipped', SKIP[rel]))
        continue
    if rel in PARTIAL_EXCLUDE:
        excl = [f'--exclude={f}' for f in PARTIAL_EXCLUDE[rel]]
        ok = run(['git', 'apply', '--check', '-p1', *excl, path]).returncode == 0
        if ok and not dry:
            run(['git', 'apply', '-p1', *excl, path]).check_returncode()
        rows.append((rel, 'partial' if ok else 'FAILED', 'without ' + ', '.join(PARTIAL_EXCLUDE[rel])))
        continue
    status = ('partial', 'dropped: ' + DROP_HUNK[rel][2]) if rel in DROP_HUNK else None
    if run(['git', 'apply', '--check', '-p1', path]).returncode == 0:
        if not dry:
            run(['git', 'apply', '-p1', path]).check_returncode()
        rows.append((rel, *(status or ('applied', 'exact'))))
        continue
    p = run(['patch', '-p1', '-F2', '--dry-run', '--forward', '-i', path])
    if p.returncode == 0:
        if not dry:
            run(['patch', '-p1', '-F2', '--forward', '--no-backup-if-mismatch', '-i', path]).check_returncode()
        rows.append((rel, *(status or ('applied', 'with fuzz/offset'))))
        continue
    detail = [l for l in (p.stdout + p.stderr).splitlines() if 'failed' in l.lower() or 'No such' in l]
    rows.append((rel, 'FAILED', ' | '.join(detail)[:500]))

if not dry:
    for rel, old, new in FIXUPS:
        f = SRC / rel
        s = f.read_text()
        # Still to do: an insertion's text is missing, or a removal's text is still there.
        pending = (new not in s) if new else (old in s)
        if pending:
            assert s.count(old) == 1, f'fixup anchor missing in {rel}'
            f.write_text(s.replace(old, new, 1))

REPORT.parent.mkdir(parents=True, exist_ok=True)
REPORT.write_text('patch\tstatus\tdetail\n' + ''.join('\t'.join(r) + '\n' for r in rows))
for r in rows:
    if r[1] != 'applied':
        print('%-8s %s  %s' % (r[1], r[0], r[2]))
counts = {s: sum(1 for r in rows if r[1] == s) for s in ('applied', 'partial', 'skipped', 'FAILED')}
print(' '.join(f'{k}={v}' for k, v in counts.items()))
scratch_directory.cleanup()
sys.exit(1 if counts['FAILED'] else 0)
