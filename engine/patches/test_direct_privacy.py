"""Regression tests for the direct desktop Chromium privacy phases."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parent / 'build/direct-privacy.py'
PRIVACY = runpy.run_path(str(SCRIPT))


class DirectPrivacyTests(unittest.TestCase):
    def test_windows_and_linux_apply_the_patches_macos_skips(self):
        desktop = runpy.run_path(str(SCRIPT.parent / 'desktop-privacy.py'))
        lock = json.loads((SCRIPT.parent / 'engine-lock.json').read_text())
        for platform, applied in desktop['APPLIED'].items():
            with self.subTest(platform=platform):
                policy = desktop['policy_for'](platform)
                self.assertEqual(policy.PIN, lock['ungoogledCommit'])
                self.assertEqual(PRIVACY['SKIP'] - policy.SKIP, set(applied))
                self.assertFalse(policy.SKIP - PRIVACY['SKIP'])

    def test_patches_reach_git_with_their_exact_bytes(self):
        policy = runpy.run_path(str(SCRIPT.parent / 'desktop-privacy.py'))['policy_for']('win')
        with mock.patch.object(subprocess, 'run') as run:
            policy.subprocess.run(['git', 'apply'], cwd='src', input='+caf\u00e9\n', text=True, check=True)
        run.assert_called_once_with(['git', 'apply'], input=b'+caf\xc3\xa9\n', cwd='src', check=True)

    def test_wrong_checkout_rejected_before_either_phase(self):
        for phase in ('patches', 'domains'):
            argv = [str(SCRIPT), '--phase', phase, '--src', '.', '--ungoogled', '.']
            with mock.patch.object(sys, 'argv', argv), \
                 mock.patch.object(subprocess, 'check_output', return_value='0' * 40), \
                 mock.patch.object(subprocess, 'run') as run, \
                 mock.patch('sys.stderr'):
                with self.assertRaises(SystemExit) as result:
                    PRIVACY['main']()
                self.assertEqual(result.exception.code, 2)
                run.assert_not_called()

    def test_store_exception_does_not_exempt_security_feeds(self):
        store = 'extensions/common/extension_urls.cc'
        updater = 'chrome/browser/extensions/updater/extension_updater.cc'
        feed = 'components/safe_browsing/core/browser/db/sb_protocol_manager_util.cc'

        def inspect(args, **kwargs):
            self.assertTrue(kwargs['check'])
            self.assertEqual(Path(args[args.index('-f') + 1]).read_text(), feed + '\n')

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'domain_substitution.list').write_text(f'{store}\n{feed}\n{updater}\n')
            with mock.patch.object(subprocess, 'run', side_effect=inspect) as run:
                PRIVACY['domains'](root, root)
                run.assert_called_once()

    def test_direct_build_keeps_quarantine_and_applies_full_gcm_patch(self):
        series = [
            'extra/ungoogled-chromium/disable-download-quarantine.patch',
            'core/ungoogled-chromium/fix-building-without-safebrowsing.patch',
            'core/ungoogled-chromium/disable-gcm.patch',
        ]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            patches = root / 'patches'
            gcm = patches / series[-1]
            gcm.parent.mkdir(parents=True)
            (patches / 'series').write_text('\n'.join(series))
            gcm.write_text('--- a/gcm.cc\n+++ b/gcm.cc\n@@ -1,3 +1,2 @@\n'
                           ' void GCMClientImpl::Start(StartMode start_mode) {\n'
                           '-  Connect();\n }\n')
            (root / 'gcm.cc').write_text('void GCMClientImpl::Start(StartMode start_mode) {\n'
                                         '  Connect();\n}\n')
            client = root / 'chrome/browser/chrome_content_browser_client.cc'
            client.parent.mkdir(parents=True)
            client.write_text('#include "services/network/public/cpp/web_sandbox_flags.h"\n'
                              '  if (sandbox_type == sandbox::mojom::Sandbox::kScreenAI) {\n'
                              '        screen_ai_binary_path.value());\n  }\n')
            PRIVACY['patches'](root, root)
            self.assertNotIn('Connect()', (root / 'gcm.cc').read_text())
            self.assertIn('#if BUILDFLAG(ENABLE_SCREEN_AI_SERVICE)', client.read_text())

    def test_changed_context_is_fatal(self):
        with self.assertRaisesRegex(SystemExit, 'privacy patch anchor'):
            PRIVACY['adapt']('extra/ungoogled-chromium/remove-uneeded-ui.patch', 'changed')


if __name__ == '__main__':
    unittest.main()
