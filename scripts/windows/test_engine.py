"""Cross-platform regression tests for Windows engine artifacts and patch routing."""
import importlib.util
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
    def test_signed_payload_reaches_launch_without_unsigned_app_manifest(self):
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

    def make_runtime(self, root):
        artifact = root / "engine"
        manifest = self.make_artifact(artifact)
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
        return artifact, manifest, cli

    def test_app_staging_renames_the_browser_and_verifies_its_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            artifact, manifest, cli = self.make_runtime(root)
            destination = root / "app"
            with mock.patch.object(build_app.fetch.engine, "artifact_id", return_value="fixture"):
                build_app.stage(artifact, destination, cli)
            staged = build_app.web_artifacts.verify_manifest(destination)
            self.assertEqual(staged["runtime"], "gpui")
            self.assertEqual(staged["engineId"], "fixture")
            self.assertEqual((destination / "Bay.exe").read_bytes(), b"chrome.exe")
            self.assertFalse((destination / "chrome.exe").exists())
            self.assertEqual((destination / "notification_helper.exe").read_bytes(), b"notification_helper.exe")
            # Without it beside Bay.exe, Windows refuses to start the app (side-by-side configuration).
            self.assertTrue((destination / engine.VERSION_ASSEMBLY).is_file())
            self.assertTrue((destination / "vk_swiftshader_icd.json").is_file())
            (destination / "chrome.dll").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                build_app.web_artifacts.verify_manifest(destination)
            (destination / "chrome.dll").write_bytes(b"test engine")
            (destination / "stale.js").write_text("stale")
            with self.assertRaisesRegex(ValueError, "do not match"):
                build_app.web_artifacts.verify_manifest(destination)

            # A valid artifact manifest can still describe an incomplete
            # runtime. Refuse it before creating an unusable app directory.
            (artifact / "runtime/notification_helper.exe").unlink()
            del manifest["files"]["runtime/notification_helper.exe"]
            (artifact / "manifest.json").write_text(json.dumps(manifest))
            incomplete = root / "missing-helper"
            with mock.patch.object(build_app.fetch.engine, "artifact_id", return_value="fixture"):
                with self.assertRaisesRegex(ValueError, "missing notification_helper.exe"):
                    build_app.stage(artifact, incomplete, cli)
            self.assertFalse(incomplete.exists())

    def test_archive_keeps_the_runtime_without_symbols(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(engine, "verify_checkout"), \
                mock.patch.object(engine, "source_digest", return_value="digest"):
            root = pathlib.Path(directory)
            lock = engine.platform_lock("win")
            (root / "bay-engine-build.json").write_text(json.dumps({"lock": lock, "sourceDigest": "digest"}))
            binaries = root / "chromium_git/chromium/src" / engine.LOCK["outputDirectory"]
            binaries.mkdir(parents=True)
            for name in ("chrome.exe", engine.VERSION_ASSEMBLY, "chrome.dll", "chrome_elf.dll", "notification_helper.exe",
                         "icudtl.dat", "resources.pak", "chrome.pdb"):
                (binaries / name).write_bytes(name.encode())
            (binaries / "locales").mkdir()
            (binaries / "locales/en-US.pak").write_bytes(b"en")
            output = root / "archive"
            engine.archive(root, output)
            identifier = engine.artifact_id("win")
            with zipfile.ZipFile(output / f"{identifier}.zip") as archive:
                names = archive.namelist()
                manifest = json.loads(archive.read("manifest.json"))
            for name in ("notification_helper.exe", engine.VERSION_ASSEMBLY, "locales/en-US.pak"):
                self.assertIn(f"runtime/{name}", names)
            for name in ("chrome.pdb", "xdg-settings", "xdg-mime"):
                self.assertNotIn(f"runtime/{name}", names)
            self.assertEqual(manifest["lock"], lock)
            self.assertEqual(manifest["id"], identifier)

    def test_verify_refuses_an_artifact_of_another_runtime(self):
        with tempfile.TemporaryDirectory() as directory:
            manifest = self.make_artifact(directory)
            self.assertEqual(fetch.verify(directory, "fixture")["id"], "fixture")
            manifest["lock"] = {**manifest["lock"], "runtime": "chrome-webui"}
            (pathlib.Path(directory) / "manifest.json").write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, "chrome-webui build, not chrome-gpui"):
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
