"""winget manifests and the Windows publish step."""
from pathlib import Path
import contextlib
import hashlib
import io
import re
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import publish
import winget

REPO = Path(__file__).resolve().parents[2]
WORKFLOW = REPO / '.github/workflows/windows-build.yml'

try:
    import yaml
except ImportError:
    yaml = None


def installer(directory, version='1.7.0', data=b'fixture installer'):
    path = Path(directory) / f'Bay-{version}-windows-x64-setup.exe'
    path.write_bytes(data)
    return path


def job(name):
    source = WORKFLOW.read_text()
    match = re.search(r'^  ' + re.escape(name) + r':\n(.*?)(?=^  [a-z]+:\n|\Z)', source, re.M | re.S)
    if not match:
        raise AssertionError(f'Missing workflow job: {name}')
    return match.group(1)


class ManifestTests(unittest.TestCase):
    def write(self, directory):
        output = winget.write(installer(directory), '1.7.0', Path(directory) / 'winget', release_date='2026-11-21')
        return {path.name: path.read_text() for path in output.iterdir()}


    def test_writes_the_three_manifests_for_the_release_download(self):
        with tempfile.TemporaryDirectory() as directory:
            files = self.write(directory)
        self.assertEqual(sorted(files), ['BayBrowser.Bay.installer.yaml', 'BayBrowser.Bay.locale.en-US.yaml',
                                         'BayBrowser.Bay.yaml'])
        digest = hashlib.sha256(b'fixture installer').hexdigest().upper()
        text = files['BayBrowser.Bay.installer.yaml']
        self.assertIn('  InstallerUrl: https://github.com/krishkalaria12/bay/releases/download/windows-v1.7.0/'
                      'Bay-1.7.0-windows-x64-setup.exe\n', text)
        self.assertIn(f'  InstallerSha256: {digest}\n', text)
        self.assertIn("\nProductCode: '{C345791D-67B8-4C97-AB2B-D6DDE1F93B72}_is1'\n", text)
        self.assertIn('\nInstallerType: inno\nScope: user\n', text)
        self.assertIn('\nReleaseDate: 2026-11-21\n', text)
        self.assertIn('ReleaseNotesUrl: https://github.com/krishkalaria12/bay/releases/tag/windows-v1.7.0\n',
                      files['BayBrowser.Bay.locale.en-US.yaml'])
        for name, kind in (('BayBrowser.Bay.yaml', 'version'), ('BayBrowser.Bay.installer.yaml', 'installer'),
                           ('BayBrowser.Bay.locale.en-US.yaml', 'defaultLocale')):
            self.assertTrue(files[name].startswith(
                f'# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{winget.MANIFEST_VERSION}.schema.json\n\n'))
            self.assertIn(f'\nManifestType: {kind}\nManifestVersion: {winget.MANIFEST_VERSION}\n', files[name])

    @unittest.skipUnless(yaml, 'PyYAML reads the manifests back')
    def test_manifests_read_back_as_written(self):
        with tempfile.TemporaryDirectory() as directory:
            files = self.write(directory)
        locale = yaml.safe_load(files['BayBrowser.Bay.locale.en-US.yaml'])
        self.assertEqual(locale['PackageVersion'], '1.7.0')
        self.assertEqual(locale['Description'], winget.DESCRIPTION)
        self.assertEqual(locale['Tags'], list(winget.TAGS))
        installer_manifest = yaml.safe_load(files['BayBrowser.Bay.installer.yaml'])
        self.assertEqual(installer_manifest['Installers'][0]['Architecture'], 'x64')
        self.assertEqual(installer_manifest['FileExtensions'], ['htm', 'html', 'pdf'])

    def test_scalars_that_yaml_would_retype_are_quoted(self):
        for value in ('1.7', '42', 'yes', 'No', 'null', 'a: b', '{x}', '#tag', 'trailing '):
            with self.subTest(value=value):
                self.assertEqual(winget.scalar(value), "'" + value + "'")
        self.assertEqual(winget.scalar("it's"), "it's")
        self.assertEqual(winget.scalar('1.7.0'), '1.7.0')
        self.assertEqual(winget.scalar('https://baybrowser.in'), 'https://baybrowser.in')

    def test_refuses_another_version_or_file(self):
        with tempfile.TemporaryDirectory() as directory:
            path = installer(directory)
            for version in ('1.7', '1.7.0.1', 'v1.7.0'):
                with self.subTest(version=version), self.assertRaisesRegex(ValueError, 'X.Y.Z'):
                    winget.write(path, version, Path(directory) / 'out')
            with self.assertRaisesRegex(ValueError, "isn't Bay 1.8.0's installer"):
                winget.write(path, '1.8.0', Path(directory) / 'out')

    def test_keeps_other_manifests_outside_the_version_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / 'winget'
            output.mkdir()
            (output / 'BayBrowser.Bay.stale.yaml').write_text('old')
            current = winget.write(installer(directory), '1.7.0', output)
            self.assertEqual((output / 'BayBrowser.Bay.stale.yaml').read_text(), 'old')
            self.assertEqual(len(list(current.glob('*.yaml'))), 3)


class PublishTests(unittest.TestCase):
    def release(self, directory, recorded=None):
        path = installer(directory)
        digest = recorded or hashlib.sha256(path.read_bytes()).hexdigest()
        Path(f'{path}.sha256').write_text(f'{digest}  {path.name}\n', encoding='ascii')
        return Path(directory)

    def test_dry_run_writes_the_manifests_and_uploads_nothing(self):
        with tempfile.TemporaryDirectory() as directory:
            release = self.release(directory)
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                publish.publish(release, '1.7.0', dry_run=True)
            self.assertIn('Dry run: nothing uploaded', output.getvalue())
            self.assertEqual(len(list((release / 'winget' / '1.7.0').glob('*.yaml'))), 3)

    def test_refuses_a_checksum_for_another_file(self):
        with tempfile.TemporaryDirectory() as directory:
            release = self.release(directory, recorded='0' * 64)
            with self.assertRaisesRegex(publish.PublishError, "doesn't match"):
                publish.publish(release, '1.7.0', dry_run=True)

    def test_refuses_a_release_without_the_installer(self):
        with tempfile.TemporaryDirectory() as directory, self.assertRaisesRegex(publish.PublishError, 'has no'):
            publish.publish(directory, '1.7.0', dry_run=True)

    def publish_with(self, directory, assets):
        """Runs a real publish against a stand-in gh, returning its calls; assets is None for no release yet."""
        calls = []

        def gh(*args, check=True):
            calls.append(args)
            if args[:2] == ('release', 'view'):
                if assets is None:
                    return mock.Mock(returncode=1, stdout='', stderr='release not found')
                return mock.Mock(returncode=0, stdout=''.join(f'{name}\n' for name in assets), stderr='')
            return mock.Mock(returncode=0, stdout='', stderr='')

        environment = {'GH_TOKEN': 'x', 'WINGET_CREATE_GITHUB_TOKEN': 'x', 'GITHUB_SHA': 'abc123'}
        with mock.patch.object(publish, 'gh', gh), mock.patch.object(publish, 'winget_has', return_value=True), \
                mock.patch.object(publish.sys, 'platform', 'win32'), mock.patch.dict(publish.os.environ, environment), \
                contextlib.redirect_stdout(io.StringIO()):
            publish.publish(self.release(directory), '1.7.0', dry_run=False)
        return calls

    def test_creates_its_own_release_that_isnt_latest(self):
        with tempfile.TemporaryDirectory() as directory:
            calls = self.publish_with(directory, None)
        create = next(call for call in calls if call[:2] == ('release', 'create'))
        self.assertEqual(create[2], 'windows-v1.7.0')
        self.assertIn('--latest=false', create)
        self.assertEqual(create[create.index('--target') + 1], 'abc123')
        self.assertEqual(create[create.index('--title') + 1], 'Bay 1.7.0 for Windows')
        upload = next(call for call in calls if call[:2] == ('release', 'upload'))
        self.assertEqual(upload[2], 'windows-v1.7.0')
        self.assertNotIn('--clobber', upload)

    def test_adds_to_an_existing_release_without_recreating_it(self):
        with tempfile.TemporaryDirectory() as directory:
            calls = self.publish_with(directory, ['notes.txt'])
        self.assertFalse([call for call in calls if call[:2] == ('release', 'create')])
        self.assertTrue([call for call in calls if call[:2] == ('release', 'upload')])

    def test_never_replaces_a_published_installer(self):
        with tempfile.TemporaryDirectory() as directory, \
                self.assertRaisesRegex(publish.PublishError, r'already published \(windows-v1\.7\.0\)'):
            self.publish_with(directory, ['Bay-1.7.0-windows-x64-setup.exe'])

if __name__ == '__main__':
    unittest.main()
