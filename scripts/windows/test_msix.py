"""The Microsoft Store package: its manifest, logos and place in the Windows build."""
from pathlib import Path
import importlib.util
import re
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ElementTree

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'engine/patches'))
import msix
import series

REPO = Path(__file__).resolve().parents[2]
WORKFLOW = REPO / '.github/workflows/windows-build.yml'
NAMESPACES = {
    'm': 'http://schemas.microsoft.com/appx/manifest/foundation/windows10',
    'uap': 'http://schemas.microsoft.com/appx/manifest/uap/windows10',
    'uap3': 'http://schemas.microsoft.com/appx/manifest/uap/windows10/3',
    'desktop': 'http://schemas.microsoft.com/appx/manifest/desktop/windows10',
    'com': 'http://schemas.microsoft.com/appx/manifest/com/windows10',
    'rescap': 'http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities',
}


def parse(**identity):
    values = {'name': 'BayBrowser.Bay', 'publisher': 'CN=BayBrowser', 'publisher_display_name': 'Bay',
              'display_name': 'Bay'} | identity
    text = msix.manifest('1.7.0', values['name'], values['publisher'], values['publisher_display_name'],
                         msix.toast_activator(), values['display_name'])
    return ElementTree.fromstring(text.encode())


def make_assets():
    spec = importlib.util.spec_from_file_location('make_assets', REPO / 'packaging/windows/msix/make-assets.py')
    module = importlib.util.module_from_spec(spec)
    try:
        spec.loader.exec_module(module)
    except ImportError:
        return None
    return module


class ManifestTests(unittest.TestCase):
    def test_store_versions_end_in_zero(self):
        self.assertEqual(msix.package_version('1.7.0'), '1.7.0.0')
        self.assertEqual(msix.package_version('1.0.0.0'), '1.0.0.0')
        # The Store keeps the last part for itself and rejects a package that sets it.
        for version in ('1.7', '0.1.0.42', '1.7.0.0.1', '1.7.x', '1.70000.0'):
            with self.subTest(version=version), self.assertRaises(ValueError):
                msix.package_version(version)

    def test_identity(self):
        identity = parse().find('m:Identity', NAMESPACES)
        self.assertEqual(identity.attrib, {'Name': 'BayBrowser.Bay', 'Publisher': 'CN=BayBrowser', 'Version': '1.7.0.0',
                                           'ProcessorArchitecture': 'x64'})
        partner_center = 'CN=12345678-90AB-CDEF-1234-567890ABCDEF'
        self.assertEqual(parse(publisher=partner_center).find('m:Identity', NAMESPACES).get('Publisher'), partner_center)
        self.assertEqual(parse(publisher_display_name='Bay & Co').find('m:Properties/m:PublisherDisplayName',
                                                                       NAMESPACES).text,
                         'Bay & Co')
        for field, value in (('name', 'a b'), ('name', 'ab'), ('publisher', 'BayBrowser'),
                             ('publisher_display_name', ' '), ('display_name', ' ')):
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                parse(**{field: value})


    def test_runs_bay_with_full_trust(self):
        root = parse()
        application = root.find('m:Applications/m:Application', NAMESPACES)
        self.assertEqual(application.get('Executable'), 'Bay.exe')
        self.assertEqual(application.get('EntryPoint'), 'Windows.FullTrustApplication')
        self.assertIsNotNone(root.find("m:Capabilities/rescap:Capability[@Name='runFullTrust']", NAMESPACES))




    def test_every_logo_has_each_scale(self):
        assets = make_assets()
        root = parse()
        names = {root.find('m:Properties/m:Logo', NAMESPACES).text}
        for element in root.iter():
            names.update(value for key, value in element.attrib.items() if key.endswith('Logo'))
        files = {path.name for path in msix.ASSETS.iterdir()}
        for name in sorted(names):
            stem = Path(name.replace('\\', '/')).stem
            for scale in (100, 200, 400):
                self.assertIn(f'{stem}.scale-{scale}.png', files)
        for size in (16, 24, 32, 48, 256):
            self.assertIn(f'Square44x44Logo.targetsize-{size}_altform-unplated.png', files)
        if assets:
            expected = {f'{name}.scale-{scale}.png' for name, _, _ in assets.LOGOS for scale in assets.SCALES}
            self.assertLessEqual(expected, files)


class PrepareTests(unittest.TestCase):
    def test_writes_the_layout_and_drops_the_updater(self):
        with tempfile.TemporaryDirectory() as directory:
            stage = Path(directory)
            for name in ('Bay.exe', 'notification_helper.exe', 'update.ps1', 'update-config.json'):
                (stage / name).write_text('fixture')
            manifest = msix.prepare(stage, '1.7.0', 'BayBrowser.Bay', 'CN=BayBrowser', 'Bay')
            self.assertEqual(manifest, stage / 'AppxManifest.xml')
            self.assertIn(b'\r\n', manifest.read_bytes())
            self.assertTrue((stage / 'Assets/StoreLogo.scale-100.png').is_file())
            self.assertFalse((stage / 'update.ps1').exists())
            self.assertTrue((stage / 'update-config.json').exists())

    def test_refuses_a_folder_without_the_app(self):
        with tempfile.TemporaryDirectory() as directory, self.assertRaisesRegex(ValueError, 'no staged Bay.exe'):
            msix.prepare(directory, '1.7.0', 'BayBrowser.Bay', 'CN=BayBrowser', 'Bay')


class EnginePatchTests(unittest.TestCase):
    def added(self):
        patch = (REPO / 'engine/patches/chromium-bay-msix-win.patch').read_text()
        return '\n'.join(line[1:] for line in patch.splitlines() if line.startswith('+') and not line.startswith('+++'))






if __name__ == '__main__':
    unittest.main()
