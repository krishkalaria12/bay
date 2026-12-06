"""Cross-platform regression tests for Windows engine artifacts and patch routing."""
import importlib.util
import hashlib
import json
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


engine = load("engine", HERE / "engine.py")
fetch = load("fetch", HERE / "fetch-engine.py")
series = load("series", engine.REPO / "engine/patches/series.py")
build_app = load("build_app", HERE / "build-app.py")
embed_config = load("embed_config", HERE / "embed-update-config.py")


class PackagedSmokeTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("pwsh"), "requires PowerShell")
    def test_signed_gpui_payload_reaches_launch_without_unsigned_app_manifest_or_webui(self):
        with tempfile.TemporaryDirectory() as directory:
            app = pathlib.Path(directory)
            names = ("Bay.exe", "chrome.dll", "chrome_elf.dll", "icudtl.dat", "resources.pak",
                     *build_app.web_artifacts.GPUI_RUNTIME["windows"], "bay-cli/bay.exe", "bay-cli/manifest.json")
            for name in names:
                path = app / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("signed fixture")
            (app / "engine-manifest.json").write_text(json.dumps({"lock": {"runtime": "chrome-gpui"}}))
            driver = app / "check.ps1"
            driver.write_text('param([string]$Smoke, [string]$App)\n'
                              'function Start-Process { throw "fixture reached launch" }\n'
                              'try { & $Smoke -AppPath $App; exit 1 } catch {\n'
                              '  if ($_.Exception.Message -eq "fixture reached launch") { exit 0 }\n'
                              '  throw\n}\n')
            subprocess.run(["pwsh", "-NoProfile", "-NonInteractive", "-File", driver,
                            "-Smoke", HERE / "smoke.ps1", "-App", app / "Bay.exe"],
                           check=True, capture_output=True, text=True)


class SourceCheckoutTests(unittest.TestCase):
    def test_windows_checkout_preserves_vendored_json_checksum(self):
        native = load("test_native", HERE / "test-native.py")
        relative = pathlib.Path("engine/chromium/src/chrome/browser/bay/data/vendor/nlohmann/json.hpp")
        with tempfile.TemporaryDirectory() as directory:
            checkout = pathlib.Path(directory)
            header = checkout / relative
            header.parent.mkdir(parents=True)
            header.write_bytes((engine.REPO / relative).read_bytes())
            (checkout / ".gitattributes").write_bytes((engine.REPO / ".gitattributes").read_bytes())
            def git(*args):
                return subprocess.run(["git", "-c", "core.autocrlf=true", *args],
                                      cwd=checkout, check=True, capture_output=True)
            git("init")
            git("add", ".gitattributes", relative.as_posix())
            header.unlink()
            git("checkout-index", relative.as_posix())
            self.assertEqual(hashlib.sha256(header.read_bytes()).hexdigest(), native.JSON_SHA256)


class PatchPlatformTests(unittest.TestCase):
    def test_mac_data_encryption_patch_stays_mac_only(self):
        mac = {step.name for step in series.read_series("mac")}
        win = {step.name for step in series.read_series("win")}
        self.assertIn("chromium-safe-storage-name.patch", mac)
        self.assertNotIn("chromium-safe-storage-name.patch", win)
        self.assertNotIn("chromium-safe-storage-name-linux.patch", win)
        self.assertNotIn("chromium-safe-storage-name-linux.patch", mac)
        self.assertIn("chromium-bay-layer-win.patch", win)
        self.assertNotIn("chromium-bay-layer-win.patch", mac)
        self.assertIn("chromium-bay-branding-win.patch", win)
        self.assertNotIn("chromium-bay-branding-win.patch", mac)
        self.assertIn("cef-chrome-tabs.patch", mac)
        self.assertNotIn("cef-chrome-tabs.patch", win)
        self.assertFalse(any(step.kind == "cef" for step in series.read_series("win")))
        self.assertIn("chromium-extension-updates.patch", win & mac)
        self.assertEqual({step.name for step in series.read_series()},
                         win | mac | {step.name for step in series.read_series("linux")})

    def test_windows_nncore_has_no_mac_hooks(self):
        step = next(step for step in series.read_series("win") if step.name == "engine/nncore")
        self.assertEqual(step.paths(), [("bay/core", True)])

    def test_windows_exports_patch_applies_to_pinned_target(self):
        step = next(step for step in series.read_series("win") if step.name == "chromium-bay-layer-win.patch")
        original = '\n'.join([
            '      "//chrome/browser:chrome_content_browser_client",',
            '      "//chrome/browser:chrome_process_singleton",',
            '      "//chrome/browser:process_singleton",',
            '      "//chrome/browser:startup_data",',
            '      "//chrome/browser/lifetime",',
            '      "//chrome/browser/win/isolated_browser:isolated_browser_support",', ''])
        with tempfile.TemporaryDirectory() as directory:
            chrome = pathlib.Path(directory) / "chrome"
            chrome.mkdir()
            (chrome / "BUILD.gn").write_text(original)
            self.assertIsNone(series.apply_step(step, directory))
            self.assertTrue(series.is_applied(step, directory))


class WindowsIdentityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        patch = (engine.REPO / "engine/patches/chromium-bay-branding-win.patch").read_text()
        cls.changes = {}
        for section in re.split(r"(?=^diff --git )", patch, flags=re.MULTILINE):
            if not section.startswith("diff --git "):
                continue
            path = section.splitlines()[0].split(" b/", 1)[1]
            cls.changes[path] = "\n".join(
                line[1:] for line in section.splitlines()
                if line.startswith("+") and not line.startswith("+++"))
        cls.installer = (engine.REPO / "packaging/windows/Bay.iss").read_text()
        cls.registry = []
        for line in cls.installer.splitlines():
            if line.startswith("Root:"):
                cls.registry.append({key.lower(): value.replace('""', '"')
                                     for key, value in re.findall(r'(\w+):\s*"((?:""|[^"])*)"', line)})

    def registry_value(self, subkey, name=""):
        return next(row["valuedata"] for row in self.registry
                    if row["subkey"] == subkey and row.get("valuename", "") == name)

    def test_windows_branding_applies_after_repository_branding_creation(self):
        # The Windows baseline is the preceding repository patch. Windows
        # branding changes must preserve its macOS bundle identity.
        steps = series.read_series("win")
        creator = next(step for step in steps if step.name == "chromium-branding.patch")
        branding = next(step for step in steps if step.name == "chromium-bay-branding-win.patch")
        self.assertLess(steps.index(creator), steps.index(branding))
        path = "chrome/app/theme/bay/BRANDING"
        with tempfile.TemporaryDirectory() as directory:
            self.assertIsNone(series.apply_step(creator, directory))
            baseline = (pathlib.Path(directory) / path).read_bytes()
            bundle_id = next(line for line in baseline.decode().splitlines()
                             if line.startswith("MAC_BUNDLE_ID="))
            for arguments in (("--check",), (), ("--reverse", "--check"), ("--reverse",)):
                subprocess.run(["git", "apply", *arguments, f"--include={path}", branding.patch],
                               cwd=directory, capture_output=True, text=True, check=True)
                if not arguments:
                    result = (pathlib.Path(directory) / path).read_text()
                    self.assertIn("PRODUCT_FULLNAME=Bay", result)
                    self.assertIn(bundle_id, result.splitlines())
            self.assertEqual((pathlib.Path(directory) / path).read_bytes(), baseline)

    def test_native_default_browser_identity_matches_installer(self):
        mode = self.changes["chrome/install_static/chromium_install_modes.h"]
        def field(name):
            return re.search(r"\." + name + r'\s*=\s*L"([^"]+)"', mode)[1]
        application = field("base_app_name")
        app_id = field("base_app_id")
        html, pdf = field("browser_prog_id_prefix"), field("pdf_prog_id_prefix")
        capabilities = rf"Software\Clients\StartMenuInternet\{application}\Capabilities"
        self.assertEqual(self.registry_value(r"Software\RegisteredApplications", application), capabilities)
        for scheme in ("http", "https"):
            self.assertEqual(self.registry_value(capabilities + r"\URLAssociations", scheme), html)
        for extension, prog_id in ((".htm", html), (".html", html), (".pdf", pdf)):
            self.assertEqual(self.registry_value(capabilities + r"\FileAssociations", extension), prog_id)
        for prog_id in (html, pdf):
            self.assertEqual(self.registry_value("Software\\Classes\\" + prog_id, "AppUserModelId"), app_id)
            self.assertEqual(self.registry_value("Software\\Classes\\" + prog_id + r"\Application", "AppUserModelId"), app_id)
            self.assertEqual(self.registry_value("Software\\Classes\\" + prog_id + r"\Application", "ApplicationName"), application)
        shortcut_ids = re.findall(r'AppUserModelID: "([^"]+)"', self.installer)
        self.assertTrue(shortcut_ids)
        self.assertEqual(set(shortcut_ids), {app_id})
        self.assertIn(f'L"{app_id}"', self.changes["chrome/installer/util/shell_util.cc"])
        self.assertIn(f'L"{app_id}"', self.changes["chrome/browser/shell_integration_win.cc"])
        self.assertEqual(self.changes["chrome/installer/util/shell_util.cc"].count("if (UsesBayRegistrationIdentity())"), 3)
        # The existing Inno upgrade identity is also Bay's distinct Active Setup
        # identity. Neither registration may inherit Chromium's product GUID.
        app_guid = re.search(r"^AppId=\{\{([A-F0-9-]+)\}", self.installer, re.MULTILINE)[1]
        self.assertIn(f'L"{{{app_guid}}}"', mode)
        self.assertNotIn("7D2B3E1D-D096-4594-9D8F-A6667F12E0AC", mode)

    def test_native_executable_and_shell_commands_match_staged_browser(self):
        constants = self.changes["chrome/common/chrome_constants.cc"]
        names = re.findall(r'FPL\("([^"]+)"\)', constants)
        self.assertEqual(names, ["Bay.exe"] * 4)
        self.assertIn('kChromeExe[] = L"Bay.exe"', self.changes["chrome/installer/util/util_constants.h"])
        self.assertIn("ORIGINAL_FILENAME=Bay.exe", self.changes["chrome/app/chrome_exe.ver"])
        self.assertEqual(self.registry_value(r"Software\Microsoft\Windows\CurrentVersion\App Paths\Bay.exe"), r"{app}\Bay.exe")
        for prog_id in ("Bay.HTML", "Bay.PDF", r"Applications\Bay.exe"):
            self.assertEqual(self.registry_value("Software\\Classes\\" + prog_id + r"\shell\open\command"),
                             r'"{app}\Bay.exe" --single-argument "%1"')
        branding = self.changes["chrome/app/theme/bay/BRANDING"]
        self.assertIn("PRODUCT_FULLNAME=Bay", branding)
        self.assertIn("PRODUCT_SHORTNAME=Bay", branding)
        self.assertEqual(engine.GN_ARGS["branding_file_path"], "//chrome/app/theme/bay/BRANDING")


class ArtifactTests(unittest.TestCase):
    def make_artifact(self, directory):
        directory = pathlib.Path(directory)
        (directory / "runtime").mkdir(parents=True)
        binary = directory / "runtime/chrome.dll"
        binary.write_bytes(b"test engine")
        manifest = {"schemaVersion": 1, "id": "fixture", "lock": engine.LOCK,
                    "files": {"runtime/chrome.dll": engine.sha256(binary)}}
        (directory / "manifest.json").write_text(json.dumps(manifest))
        return manifest

    def test_modified_binary_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_artifact(directory)
            fetch.verify(directory, "fixture")
            (pathlib.Path(directory) / "runtime/chrome.dll").write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                fetch.verify(directory, "fixture")

    def test_wrong_pin_and_unlisted_files_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            self.make_artifact(directory)
            with self.assertRaisesRegex(ValueError, "does not match"):
                fetch.verify(directory, "another-engine")
            (pathlib.Path(directory) / "runtime/unlisted.dll").write_bytes(b"unlisted")
            with self.assertRaisesRegex(ValueError, "do not match"):
                fetch.verify(directory, "fixture")

    def test_archive_traversal_and_duplicate_windows_paths_rejected(self):
        for names in (("../outside.dll",), ("runtime/engine.dll", "runtime/ENGINE.dll"), ("C:/escape.dll",)):
            with self.subTest(names=names), tempfile.TemporaryDirectory() as directory:
                archive = pathlib.Path(directory) / "engine.zip"
                with zipfile.ZipFile(archive, "w") as output:
                    for name in names:
                        output.writestr(name, "malicious")
                destination = pathlib.Path(directory) / "staged"
                with self.assertRaises(ValueError):
                    fetch.extract(archive, destination, "fixture")
                self.assertFalse(destination.exists())

    def test_verified_archive_extracted_atomically(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = pathlib.Path(directory)
            source = directory / "source"
            self.make_artifact(source)
            archive = directory / "engine.zip"
            with zipfile.ZipFile(archive, "w") as output:
                for file in source.rglob("*"):
                    if file.is_file():
                        output.write(file, file.relative_to(source).as_posix())
            destination = directory / "staged"
            fetch.extract(archive, destination, "fixture")
            self.assertEqual(fetch.verify(destination, "fixture")["id"], "fixture")
            with self.assertRaisesRegex(ValueError, "already exists"):
                fetch.extract(archive, destination, "fixture")

    def test_concurrent_build_refused_without_deleting_existing_lock(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            with engine.build_lock(root):
                with self.assertRaisesRegex(RuntimeError, "Another build"):
                    with engine.build_lock(root):
                        self.fail("a second build acquired the lock")
                self.assertTrue((root / ".bay-build.lock").exists())
            self.assertFalse((root / ".bay-build.lock").exists())

    def test_chrome_app_staging_preserves_matching_mojo_and_renames_browser(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            artifact, web, destination = root / "engine", root / "web", root / "app"
            manifest = self.make_artifact(artifact)
            for name in ("chrome.exe", engine.VERSION_ASSEMBLY, "chrome_elf.dll", "notification_helper.exe", "resources.pak",
                         "icudtl.dat", "bay-ui/native_host.mojom-webui.js"):
                path = artifact / "runtime" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(name.encode())
                manifest["files"][f"runtime/{name}"] = engine.sha256(path)
            (artifact / "manifest.json").write_text(json.dumps(manifest))
            web.mkdir()
            self.make_web_entry(web)
            (web / "native_host.mojom-webui.js").write_text("stale binding")
            with mock.patch.object(build_app.fetch.engine, "artifact_id", return_value="fixture"):
                build_app.stage(artifact, web, destination)
            self.assertEqual((destination / "Bay.exe").read_bytes(), b"chrome.exe")
            self.assertFalse((destination / "chrome.exe").exists())
            self.assertEqual((destination / "notification_helper.exe").read_bytes(), b"notification_helper.exe")
            # Without it beside Bay.exe, Windows refuses to start the app (side-by-side configuration).
            self.assertTrue((destination / engine.VERSION_ASSEMBLY).is_file())
            self.assertEqual((destination / "bay-ui/native_host.mojom-webui.js").read_text(), "bay-ui/native_host.mojom-webui.js")
            self.assertTrue((destination / "bay-ui/index.html").is_file())
            self.assertEqual(build_app.web_artifacts.verify_manifest(destination)["engineId"], "fixture")

            # A valid artifact manifest can still describe an incomplete
            # runtime. Refuse it before creating an unusable app directory.
            (artifact / "runtime/notification_helper.exe").unlink()
            del manifest["files"]["runtime/notification_helper.exe"]
            (artifact / "manifest.json").write_text(json.dumps(manifest))
            incomplete = root / "missing-helper"
            with mock.patch.object(build_app.fetch.engine, "artifact_id", return_value="fixture"):
                with self.assertRaisesRegex(ValueError, "missing notification_helper.exe"):
                    build_app.stage(artifact, web, incomplete)
            self.assertFalse(incomplete.exists())

    def test_gpui_app_stages_the_runtime_without_a_web_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            artifact, destination = root / "engine", root / "app"
            manifest = self.make_artifact(artifact)
            manifest["lock"] = engine.platform_lock("win", "gpui")
            for name in ("chrome.exe", engine.VERSION_ASSEMBLY, "chrome_elf.dll", "notification_helper.exe", "resources.pak",
                         "icudtl.dat", *build_app.web_artifacts.GPUI_RUNTIME["windows"]):
                path = artifact / "runtime" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(name.encode())
                manifest["files"][f"runtime/{name}"] = engine.sha256(path)
            (artifact / "manifest.json").write_text(json.dumps(manifest))
            cli = root / "cli"
            cli.mkdir()
            (cli / "bay.exe").write_bytes(b"fixture cli")
            (cli / "manifest.json").write_text(json.dumps({"version": "1.0.0", "platform": "windows-x64",
                                                         "sha256": engine.sha256(cli / "bay.exe")}))
            with mock.patch.object(build_app.fetch.engine, "artifact_id", return_value="fixture"):
                with self.assertRaisesRegex(ValueError, "requires a verified CLI"):
                    build_app.stage(artifact, None, destination, ui="gpui")
                self.assertFalse(destination.exists())
                build_app.stage(artifact, None, destination, cli, ui="gpui")
            staged = build_app.web_artifacts.verify_manifest(destination)
            self.assertEqual(staged["runtime"], "gpui")
            self.assertTrue((destination / "Bay.exe").is_file())
            self.assertTrue((destination / "vk_swiftshader_icd.json").is_file())
            self.assertFalse((destination / "bay-ui").exists())
            # A GPUI app with a WebUI bundle beside it is a mixed payload.
            (destination / "bay-ui").mkdir()
            (destination / "bay-ui/index.html").write_text("stale")
            with self.assertRaisesRegex(ValueError, "do not match"):
                build_app.web_artifacts.verify_manifest(destination)

    @staticmethod
    def make_web_entry(directory):
        (directory / "index.html").write_text('<div id="root"></div><script type="module" src="/bay-native-host.js"></script><script defer src="/app.js"></script>')
        (directory / "bay-native-host.js").write_text('import("/native_host.mojom-webui.js");')
        (directory / "app.js").write_text("// app fixture")

    def test_generated_mojo_graph_collects_local_modules_and_shared_runtime(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            (root / "native_host.mojom-webui.js").write_text('import {mojo} from "//resources/mojo/mojo/public/js/bindings.js";\nexport {Kind} from "./types/value.js";')
            (root / "types").mkdir()
            (root / "types/value.js").write_text('import "../native_host.mojom-webui.js";\nexport const Kind = 0;')
            files, shared = build_app.web_artifacts.mojo_files(root)
            self.assertEqual(set(files), {"native_host.mojom-webui.js", "types/value.js"})
            self.assertEqual(shared, ["//resources/mojo/mojo/public/js/bindings.js"])
            (root / "types/value.js").unlink()
            with self.assertRaisesRegex(ValueError, "dependency is missing"):
                build_app.web_artifacts.mojo_files(root)

    def test_generated_mojo_rejects_remote_and_escaping_imports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            for reference in ("https://example.test/module.js", "../../outside.js", "file:///tmp/module.js", "/%2e%2e/outside.js"):
                with self.subTest(reference=reference):
                    (root / "native_host.mojom-webui.js").write_text(f'import "{reference}";')
                    with self.assertRaises(ValueError):
                        build_app.web_artifacts.mojo_files(root)

    def test_web_entry_requires_local_bundle_and_mojo_bootstrap(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            self.make_web_entry(root)
            build_app.web_artifacts.validate_entrypoint(root)
            for html in ('<script src="/app.js"></script>',
                         '<div id="root"></div><script>window.boot()</script>',
                         '<div id="root"></div><script type="module" src="https://example.test/app.js"></script>',
                         '<div id="root"></div><script type="module" src="/bay-native-host.js"></script><script src="/missing.js"></script>'):
                with self.subTest(html=html):
                    (root / "index.html").write_text(html)
                    with self.assertRaises(ValueError):
                        build_app.web_artifacts.validate_entrypoint(root)

    def test_app_manifest_rejects_changed_or_unlisted_ui_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            ui = root / "bay-ui"
            ui.mkdir()
            self.make_web_entry(ui)
            (ui / "native_host.mojom-webui.js").write_text('// Mojo fixture')
            build_app.web_artifacts.write_manifest(root, "fixture")
            build_app.web_artifacts.verify_manifest(root)
            (ui / "app.js").write_text("// changed")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                build_app.web_artifacts.verify_manifest(root)
            build_app.web_artifacts.write_manifest(root, "fixture")
            (ui / "stale.js").write_text("// stale")
            with self.assertRaisesRegex(ValueError, "do not match"):
                build_app.web_artifacts.verify_manifest(root)

    def test_archive_packages_transpiled_mojo_dependency_graph(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
                mock.patch.object(engine, "source_digest", return_value="digest"), \
                mock.patch.object(engine, "artifact_id", return_value="fixture"):
            root = pathlib.Path(directory)
            (root / "bay-engine-build.json").write_text(json.dumps({"lock": engine.LOCK, "sourceDigest": "digest"}))
            binaries = root / "chromium_git/chromium/src" / engine.LOCK["outputDirectory"]
            binaries.mkdir(parents=True)
            for name in ("chrome.exe", engine.VERSION_ASSEMBLY, "chrome.dll", "chrome_elf.dll", "notification_helper.exe",
                         "icudtl.dat", "resources.pak", "chrome.pdb"):
                (binaries / name).write_bytes(name.encode())
            (binaries / "locales").mkdir()
            generated = binaries / "gen/chrome/browser/bay/webui/resources/tsc"
            generated.mkdir(parents=True)
            (generated / "native_host.mojom-webui.js").write_text('import "./helper.js";\nimport "//resources/mojo/mojo/public/js/bindings.js";')
            (generated / "helper.js").write_text("// dependency fixture")
            output = root / "archive"
            engine.archive(root, output)
            with zipfile.ZipFile(output / "fixture.zip") as archive:
                self.assertIn("runtime/bay-ui/helper.js", archive.namelist())
                self.assertIn("runtime/bay-ui/native_host.mojom-webui.js", archive.namelist())
                self.assertIn("runtime/notification_helper.exe", archive.namelist())
                self.assertIn(f"runtime/{engine.VERSION_ASSEMBLY}", archive.namelist())
                self.assertNotIn("runtime/chrome.pdb", archive.namelist())
                self.assertNotIn("runtime/xdg-settings", archive.namelist())
                self.assertNotIn("runtime/xdg-mime", archive.namelist())
                manifest = json.loads(archive.read("manifest.json"))
                self.assertEqual(manifest["mojo"]["sharedImports"], ["//resources/mojo/mojo/public/js/bindings.js"])
            (generated / "helper.js").unlink()
            with self.assertRaisesRegex(ValueError, "dependency is missing"):
                engine.archive(root, root / "missing-output")
            self.assertFalse((root / "missing-output").exists())

    def test_gpui_archive_is_its_own_artifact_without_webui_bindings(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
                mock.patch.object(engine, "source_digest", return_value="digest"):
            root = pathlib.Path(directory)
            lock = engine.platform_lock("win", "gpui")
            (root / "bay-engine-build.json").write_text(json.dumps({"lock": lock, "sourceDigest": "digest"}))
            binaries = root / "chromium_git/chromium/src" / engine.LOCK["outputDirectory"]
            binaries.mkdir(parents=True)
            for name in ("chrome.exe", engine.VERSION_ASSEMBLY, "chrome.dll", "chrome_elf.dll", "notification_helper.exe",
                         "icudtl.dat", "resources.pak", "chrome.pdb"):
                (binaries / name).write_bytes(name.encode())
            (binaries / "locales").mkdir()
            (binaries / "locales/en-US.pak").write_bytes(b"en")
            output = root / "archive"
            # A WebUI stamp doesn't archive as GPUI, nor the reverse.
            with self.assertRaisesRegex(RuntimeError, "sources changed"):
                engine.archive(root, output)
            engine.archive(root, output, runtime="gpui")
            identifier = engine.artifact_id("win", "gpui")
            with zipfile.ZipFile(output / f"{identifier}.zip") as archive:
                names = archive.namelist()
                manifest = json.loads(archive.read("manifest.json"))
            self.assertFalse(any(name.startswith("runtime/bay-ui/") for name in names))
            self.assertIn("runtime/locales/en-US.pak", names)
            self.assertNotIn("mojo", manifest)
            self.assertEqual(manifest["lock"], lock)
            self.assertEqual(manifest["id"], identifier)

    def test_verify_refuses_an_artifact_of_the_other_runtime(self):
        with tempfile.TemporaryDirectory() as directory:
            manifest = self.make_artifact(directory)
            with self.assertRaisesRegex(ValueError, "chrome-webui build, not chrome-gpui"):
                fetch.verify(directory, "fixture", runtime="gpui")
            manifest["lock"] = engine.platform_lock("win", "gpui")
            (pathlib.Path(directory) / "manifest.json").write_text(json.dumps(manifest))
            self.assertEqual(fetch.verify(directory, "fixture", runtime="gpui")["id"], "fixture")
            with self.assertRaisesRegex(ValueError, "chrome-gpui build, not chrome-webui"):
                fetch.verify(directory, "fixture")

    def test_signed_updater_policy_rejects_unsafe_or_incomplete_configuration(self):
        config = {"enabled": True, "version": "1.2.3", "appVersion": "1.2.3", "buildNumber": "0",
                  "channel": "beta", "feedUrl": "https://updates.example.test/beta.json",
                  "publisherThumbprints": ["trusted"], "allowedOrigins": ["https://updates.example.test"],
                  "scriptSha256": "a" * 64}
        self.assertEqual(json.loads(embed_config.validate_config(config))["appVersion"], "1.2.3")
        for change in ({"enabled": "true"}, {"allowedOrigins": []}, {"allowedOrigins": ["http://example.test"]},
                       {"allowedOrigins": ["https://user:password@example.test"]}, {"appVersion": "1.2.2"},
                       {"scriptSha256": ""}, {"scriptSha256": "x" * 64}, {"scriptSha256": 12}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                embed_config.validate_config({**config, **change})

    def test_archive_refuses_stale_or_unbuilt_source(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"):
            with self.assertRaisesRegex(RuntimeError, "sources changed"):
                engine.archive(pathlib.Path(directory), pathlib.Path(directory) / "output")

    def test_fresh_clone_checks_out_pin_instead_of_rejecting_default_head(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            source = root / "source"
            source.mkdir()
            def git(*args):
                return subprocess.check_output(["git", "-c", "user.name=Bay Test", "-c", "user.email=test@example.invalid", *args], cwd=source, text=True).strip()
            git("init", "--quiet")
            (source / "version.txt").write_text("pinned")
            git("add", "version.txt")
            git("commit", "--quiet", "-m", "test: pin fixture")
            revision = git("rev-parse", "HEAD")
            (source / "version.txt").write_text("remote default")
            git("commit", "--quiet", "-am", "test: advance fixture")
            destination = root / "clone"
            engine.clone_pin(str(source), destination, revision)
            self.assertEqual((destination / "version.txt").read_text(), "pinned")
            self.assertEqual(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=destination, text=True).strip(), revision)
            # Reusing a valid pin is permitted, but local tracked edits survive
            # and cause an error rather than being reset by the downloader.
            engine.clone_pin(str(source), destination, revision)
            (destination / "version.txt").write_text("local work")
            with self.assertRaisesRegex(RuntimeError, "modified tracked files"):
                engine.clone_pin(str(source), destination, revision)
            self.assertEqual((destination / "version.txt").read_text(), "local work")

    def test_gn_arguments_use_windows_x64_and_real_symbols(self):
        self.assertEqual(engine.GN_ARGS["target_cpu"], "x64")
        self.assertGreater(engine.GN_ARGS["symbol_level"], 0)
        self.assertIs(engine.GN_ARGS["enable_cef"], False)
        self.assertNotIn("cef_api_version", engine.GN_ARGS)
        with tempfile.TemporaryDirectory() as directory:
            env = engine.environment(pathlib.Path(directory))
            self.assertIn('target_cpu="x64"', env["GN_DEFINES"])
            self.assertIn("is_debug=false", env["GN_DEFINES"])
            self.assertEqual(env["DEPOT_TOOLS_WIN_TOOLCHAIN"], "0")

    def run_until(self, wait):
        process = mock.Mock()
        process.wait.side_effect = wait
        with mock.patch.object(engine.sys, "platform", "win32"), \
                mock.patch.object(engine.subprocess, "Popen", return_value=process), \
                mock.patch.object(engine.subprocess, "CREATE_NEW_PROCESS_GROUP", 512, create=True), \
                mock.patch.object(engine.signal, "CTRL_BREAK_EVENT", 1, create=True), \
                mock.patch.object(engine.subprocess, "run") as run:
            return engine.run_until(["autoninja"], None, {"PATH": ""}, 5), process, run

    def test_timed_build_reports_a_finished_run(self):
        finished, process, _ = self.run_until([0])
        self.assertIs(finished, True)
        process.wait.assert_called_once_with(300)
        process.send_signal.assert_not_called()

    def test_timed_build_interrupts_cleanly_at_its_limit(self):
        timeout = subprocess.TimeoutExpired("autoninja", 300)
        finished, process, run = self.run_until([timeout, 0])
        self.assertIs(finished, False)
        process.send_signal.assert_called_once_with(1)
        run.assert_not_called()

    def test_timed_build_kills_what_ignores_the_interrupt(self):
        timeout = subprocess.TimeoutExpired("autoninja", 300)
        finished, _, run = self.run_until([timeout, timeout, 0])
        self.assertIs(finished, False)
        self.assertEqual(run.call_args.args[0][:3], ["taskkill", "/F", "/T"])

    def test_timed_build_raises_compile_errors(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.run_until([1])


if __name__ == "__main__":
    unittest.main()
