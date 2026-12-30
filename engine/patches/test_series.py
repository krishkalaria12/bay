"""Portable patch routing and Linux layer installation regressions."""
import importlib.util
import os
from pathlib import Path
import re
import tempfile
import subprocess
from types import SimpleNamespace
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("bay_series_test", HERE / "series.py")
series = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(series)


class PlatformRoutingTests(unittest.TestCase):
    def test_mac_build_uses_only_direct_hooks(self):
        mac = series.read_series("mac")
        self.assertEqual({s.kind for s in mac}, {"chromium", "layer"})
        for step in mac:
            if step.kind == "chromium":
                with self.subTest(patch=step.name):
                    self.assertNotRegex(Path(step.patch).read_text(), r'cef/|cef::|ENABLE_CEF|cef_delegate')
        overrides = set((HERE / "direct").glob("*.patch"))
        self.assertTrue(overrides)
        self.assertLessEqual(overrides, {Path(s.patch) for s in mac})
        for platform in ("win", "android"):
            self.assertFalse(overrides.intersection(Path(s.patch) for s in series.read_series(platform)))

    def test_linux_uses_direct_chromium_hooks(self):
        linux = series.read_series("linux")
        patches = {Path(s.patch) for s in linux if s.kind == "chromium"}
        self.assertLessEqual(set((HERE / "linux-direct").glob("*.patch")), patches)
        self.assertTrue(patches.intersection((HERE / "direct").glob("*.patch")))
        self.assertFalse(any("cef-off" in path.name for path in patches))
        self.assertNotIn("chromium-crashpad-handler-linux.patch", {s.name for s in linux})
        self.assertIn("chromium-safe-browsing-proto.patch", {s.name for s in linux})

    def test_linux_supplies_the_resource_delegates_and_permission_factory(self):
        name = "chromium-bay-direct-hooks-linux.patch"
        step = next(s for s in series.read_series("linux") if s.name == name)
        self.assertEqual(set(step.paths()), {
            ("chrome/app/chrome_main_delegate.cc", False),
            ("chrome/browser/chrome_resource_bundle_helper.cc", False),
            ("chrome/browser/ui/views/permissions/permission_prompt_factory.cc", False),
        })
        # macOS installs these through NNCore, Windows through its CEF checkout.
        for platform in ("mac", "win", "android"):
            self.assertNotIn(name, {s.name for s in series.read_series(platform)})

    def test_linux_selects_shared_host_without_cef_or_windows_patches(self):
        selected = {step.name for step in series.read_series("linux")}
        for name in ("webui-window", "lifecycle", "extension-hooks"):
            self.assertIn(f"chromium-bay-{name}.patch", selected)
        self.assertFalse(any(name.startswith("cef-") or name.endswith("-win.patch") for name in selected))
        self.assertNotIn("chromium-safe-storage-name.patch", selected)
        self.assertIn("chromium-safe-storage-name-linux.patch", selected)
        self.assertNotIn("chromium-safe-storage-name-linux.patch", {step.name for step in series.read_series("win")})
        self.assertNotIn("chromium-bay-layer.patch", selected)
        self.assertEqual({step.name for step in series.read_series()},
                         set().union(*({step.name for step in series.read_series(target)}
                                       for target in ("mac", "win", "linux"))))

    def test_button_layout_portal_patch_is_linux_only(self):
        name = "chromium-window-button-layout-portal-linux.patch"
        self.assertIn(name, {step.name for step in series.read_series("linux")})
        for platform in ("mac", "win"):
            self.assertNotIn(name, {step.name for step in series.read_series(platform)})

    def test_linux_linking_and_branding_are_exclusive_and_follow_shared_branding(self):
        selected = [step.name for step in series.read_series("linux")]
        names = ("chromium-bay-layer-linux.patch", "chromium-bay-branding-linux.patch")
        for name in names:
            self.assertIn(name, selected)
            for platform in ("mac", "win"):
                self.assertNotIn(name, {step.name for step in series.read_series(platform)})
        self.assertLess(selected.index("chromium-branding.patch"), selected.index(names[1]))

    def test_linux_layer_links_browser_executable_and_preserves_helper_targets(self):
        step = next(s for s in series.read_series("linux") if s.name == "chromium-bay-layer-linux.patch")
        original = '\n'.join([
            'executable("chrome_initial") {',
            '    if (is_linux) {',
            '      sources += [',
            '        "app/chrome_main_linux.cc",',
            '        "app/chrome_main_linux.h",',
            '      ]',
            '    }',
            '',
            '    if (is_chrome_for_testing) {',
            '    }',
            '}',
            'group("chrome_sandbox") {}',
            'group("chrome_crashpad_handler") {}', ''])
        with tempfile.TemporaryDirectory() as directory:
            build = Path(directory) / "chrome/BUILD.gn"
            build.parent.mkdir()
            build.write_text(original)
            self.assertIsNone(series.apply_step(step, directory))
            text = build.read_text()
            for dependency in ("//bay/core", "//chrome/browser/bay:exports", "//chrome/browser/bay/desktop:impl"):
                self.assertIn(f'"{dependency}"', text)
            self.assertTrue(text.endswith('group("chrome_sandbox") {}\ngroup("chrome_crashpad_handler") {}\n'))
            self.assertTrue(series.is_applied(step, directory))

    def test_comma_lists_route_to_each_target_in_series_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("common", "host", "linux", "mac"):
                (root / f"{name}.patch").touch()
            (root / "series").write_text("chromium all common.patch\n"
                                         "chromium win,linux host.patch\n"
                                         "chromium linux linux.patch\n"
                                         "chromium mac mac.patch\n")
            with mock.patch.object(series, "HERE", directory):
                self.assertEqual([s.name for s in series.read_series("linux")],
                                 ["common.patch", "host.patch", "linux.patch"])
                self.assertEqual([s.name for s in series.read_series("win")],
                                 ["common.patch", "host.patch"])
                self.assertEqual([s.name for s in series.read_series("mac")],
                                 ["common.patch", "mac.patch"])

    def test_invalid_platform_lists_fail_before_applying(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "fixture.patch").touch()
            for platforms in ("win,", ",linux", "win,,linux", "all,linux", "win,win", "linxu"):
                with self.subTest(platforms=platforms), mock.patch.object(series, "HERE", directory):
                    (root / "series").write_text(f"chromium {platforms} fixture.patch\n")
                    with self.assertRaisesRegex(SystemExit, "invalid kind or platform"):
                        series.read_series("linux")
        with self.assertRaisesRegex(SystemExit, "unknown series platform"):
            series.read_series("linxu")

    def test_windows_linkage_and_shared_host_apply_without_windows_context_on_linux(self):
        names = ("chromium-bay-layer-win.patch", "chromium-bay-webui-window.patch")
        steps = {step.name: step for step in series.read_series("win") if step.name in names}
        # These are the pinned chrome_dll dependency anchors. Only the Windows
        # layer patch may edit this block; the Linux host has no chrome_dll.
        original = '\n'.join([
            '      "//chrome/browser:chrome_content_browser_client",',
            '      "//chrome/browser:chrome_process_singleton",',
            '      "//chrome/browser:process_singleton",',
            '      "//chrome/browser:startup_data",',
            '      "//chrome/browser/lifetime",',
            '      "//chrome/browser/win/isolated_browser:isolated_browser_support",', ''])
        with tempfile.TemporaryDirectory() as directory:
            chrome = Path(directory) / "chrome"
            chrome.mkdir()
            build = chrome / "BUILD.gn"
            build.write_text(original)
            self.assertIsNone(series.apply_step(steps[names[0]], directory))
            self.assertIn('"//chrome/browser/bay/desktop:impl"', build.read_text())
            self.assertIn('"//bay/core"', build.read_text())
            self.assertNotIn(("chrome/BUILD.gn", False), steps[names[1]].paths())


    def test_linux_safe_storage_item_is_bays_own(self):
        step = next(s for s in series.read_series("linux") if s.name == "chromium-safe-storage-name-linux.patch")
        # The pinned non-Chrome-branded names, which every Chromium build shares.
        original = '\n'.join([
            '  static constexpr char kKeyName[] = "Chrome Safe Storage";',
            '  static constexpr char kAppName[] = "chrome";',
            '#else',
            '  static constexpr char kKWalletFolder[] = "Chromium Keys";',
            '  static constexpr char kKeyName[] = "Chromium Safe Storage";',
            '  static constexpr char kAppName[] = "chromium";',
            '#endif',
            '',
            '  void InitializeFreedesktopSecretService();', ''])
        with tempfile.TemporaryDirectory() as directory:
            header = Path(directory) / "components/os_crypt/async/browser/freedesktop_secret_key_provider.h"
            header.parent.mkdir(parents=True)
            header.write_text(original)
            self.assertIsNone(series.apply_step(step, directory))
            text = header.read_text()
            for name in ('kKWalletFolder[] = "Bay Keys"', 'kKeyName[] = "Bay Safe Storage"', 'kAppName[] = "bay"'):
                self.assertIn(name, text)
            self.assertNotIn('"Chromium', text)
            self.assertNotIn('"chromium"', text)
            self.assertTrue(series.is_applied(step, directory))

    def test_mac_keeps_the_key_older_profiles_were_saved_with(self):
        text = (HERE / "chromium-safe-storage-name.patch").read_text()
        # Chromium 158 gives "v10" only to its own default data folder, which Bay's isn't: the cookies and passwords of
        # every earlier version would be dropped.
        self.assertIn('-              "v11", kCustomUserDataSalt));', text)
        self.assertIn("-            features::kKeychainKeyProviderUserDataDirProtection) ||", text)
        # No host decision or a rejected effective directory leaves v10 unavailable.
        self.assertIn("+    if (g_bay_allow_key_provider &&", text)
        self.assertIn("+        g_bay_allow_key_provider(directory)) {", text)
        self.assertIn("          std::make_unique<os_crypt_async::KeychainKeyProvider>());", text)
        self.assertIn('std::make_unique<UnavailableKeyProvider>("v10"));', text)
        for name in ('+const char kDefaultServiceName[] = "Bay Safe Storage"', '+const char kDefaultAccountName[] = "Bay"'):
            self.assertIn(name, text)

    def test_android_takes_no_desktop_step(self):
        steps = series.read_series("android")
        self.assertFalse([step for step in steps if step.kind == "cef"])
        names = {step.name for step in steps}
        self.assertNotIn("chromium-bay-layer.patch", names)
        self.assertNotIn("engine/nncore", names)
        self.assertNotIn("engine/chromium", names)
        self.assertIn("engine/shared", names)

    def test_all_means_every_desktop_platform(self):
        for platform in ("mac", "win", "linux"):
            self.assertTrue(series.selects("all", platform))
        self.assertFalse(series.selects("all", "android"))
        self.assertTrue(series.selects("mac,android", "android"))
        self.assertFalse(series.selects("win,linux", "mac"))

    def test_every_desktop_engine_defines_the_content_hooks(self):
        # Bay's code for every desktop uses these variables, and Chromium's patches define them: one left to a single
        # platform's patch fails the others at their last link, hours into the build.
        header = (HERE.parent / "nncore/src/bay/core/nn_content_hooks.h").read_text(encoding="utf-8")
        hooks = re.findall(r"^extern [^;]*?\b(g_bay_\w+)", header, re.M)
        self.assertIn("g_bay_devtools_target_context", hooks)
        for platform in series.DESKTOP:
            patches = "\n".join(Path(step.patch).read_text(encoding="utf-8", errors="surrogateescape")
                                for step in series.read_series(platform) if step.kind == "chromium")
            for hook in hooks:
                with self.subTest(platform=platform, hook=hook):
                    # At the start of an added line, so not a use inside a function.
                    self.assertRegex(patches, rf"(?m)^\+\w[^\n]*\b{hook}( =|\)\()")

    def test_shared_filter_survives_the_nncore_copy(self):
        # engine/shared puts //bay/filter in first; NNCore's web host copy owns only //bay/core.
        steps = [s for s in series.read_series("linux") if s.kind == "layer"]
        self.assertEqual([s.name for s in steps], ["engine/shared", "engine/chromium", "engine/nncore"])
        shared, nncore = steps[0], steps[2]
        self.assertEqual(shared.paths(), [("bay/filter", True)])
        with tempfile.TemporaryDirectory() as directory:
            self.assertIsNone(series.apply_step(shared, directory))
            self.assertIsNone(series.apply_step(nncore, directory))
            self.assertTrue((Path(directory) / "bay/filter/BUILD.gn").is_file())
            self.assertTrue(series.is_applied(shared, directory))
            self.assertTrue(series.is_applied(nncore, directory))

    def test_linux_nncore_copies_layer_without_mac_hooks_and_detects_drift(self):
        step = next(s for s in series.read_series("linux") if s.name == "engine/nncore")
        self.assertEqual(step.paths(), [("bay/core", True)])
        mac = next(s for s in series.read_series("mac") if s.name == "engine/nncore")
        self.assertGreater(len(mac.paths()), 1)
        with tempfile.TemporaryDirectory() as directory:
            self.assertIsNone(series.apply_step(step, directory))
            self.assertEqual([p.name for p in Path(directory).iterdir()], ["bay"])
            self.assertTrue(series.is_applied(step, directory))
            copied = Path(directory) / "bay/core/BUILD.gn"
            copied.write_text("drift\n")
            self.assertFalse(series.is_applied(step, directory))
            self.assertIsNone(series.apply_step(step, directory))
            self.assertTrue(series.is_applied(step, directory))


class AppliedDetectionTests(unittest.TestCase):
    """A step whose files a later step edits is still recognised, so a retried prepare skips it."""

    CREATE = "\n".join(["diff --git a/BRANDING b/BRANDING", "new file mode 100644", "--- /dev/null",
                        "+++ b/BRANDING", "@@ -0,0 +1,2 @@", "+NAME=Chromium", "+KEEP=1", ""])
    REWRITE = "\n".join(["diff --git a/BRANDING b/BRANDING", "--- a/BRANDING", "+++ b/BRANDING",
                         "@@ -1,2 +1,2 @@", "-NAME=Chromium", "+NAME=Bay", " KEEP=1", ""])
    OTHER = "\n".join(["diff --git a/other.txt b/other.txt", "new file mode 100644", "--- /dev/null",
                       "+++ b/other.txt", "@@ -0,0 +1 @@", "+new", ""])

    def steps(self, directory):
        patches = Path(directory) / "patches"
        patches.mkdir()
        steps = []
        for line, (name, text) in enumerate((("create.patch", self.CREATE), ("rewrite.patch", self.REWRITE),
                                              ("other.patch", self.OTHER)), 1):
            (patches / name).write_text(text)
            steps.append(series.Step("chromium", name, line))
        return patches, steps

    def test_step_rewritten_by_a_later_step_counts_as_applied(self):
        with tempfile.TemporaryDirectory() as directory:
            patches, (create, rewrite, other) = self.steps(directory)
            tree = Path(directory) / "tree"
            tree.mkdir()
            with mock.patch.object(series, "HERE", str(patches)):
                self.assertFalse(series.is_applied(create, str(tree), [rewrite, other]))
                for step in (create, rewrite):
                    self.assertIsNone(series.apply_step(step, str(tree)))
                # A plain reverse check fails: BRANDING no longer reads as create.patch left it.
                self.assertFalse(series.reverses(create, str(tree)))
                self.assertTrue(series.is_applied(create, str(tree), [rewrite, other]))
                self.assertTrue(series.is_applied(rewrite, str(tree), [other]))
                self.assertFalse(series.is_applied(other, str(tree)))
                # The scratch check leaves the tree alone.
                self.assertEqual((tree / "BRANDING").read_text(), "NAME=Bay\nKEEP=1\n")

    def test_created_file_with_other_contents_is_not_applied(self):
        with tempfile.TemporaryDirectory() as directory:
            patches, (create, rewrite, other) = self.steps(directory)
            tree = Path(directory) / "tree"
            tree.mkdir()
            (tree / "BRANDING").write_text("NAME=Elsewhere\nKEEP=0\n")
            with mock.patch.object(series, "HERE", str(patches)):
                self.assertFalse(series.is_applied(create, str(tree), [rewrite, other]))


class RefreshTests(unittest.TestCase):
    """A saved tree built with an older patch catches up with the series without a clean build."""

    NEW = "\n".join(["diff --git a/a.txt b/a.txt", "--- a/a.txt", "+++ b/a.txt", "@@ -1 +1 @@", "-a", "+new a", ""])
    KEEP = "\n".join(["diff --git a/c.txt b/c.txt", "--- a/c.txt", "+++ b/c.txt", "@@ -1 +1 @@", "-c", "+kept c", ""])

    def test_changed_step_is_rewritten_and_dropped_file_returns_to_base(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            patches, base, tree = root / "patches", root / "base", root / "tree"
            for folder in (patches, base, tree):
                folder.mkdir()
            for name in ("a", "b", "c"):
                (base / f"{name}.txt").write_text(f"{name}\n")
            (tree / "a.txt").write_text("old a\n")
            (tree / "b.txt").write_text("old b\n")
            (tree / "c.txt").write_text("kept c\n")
            (base / "d.txt").write_text("d\n")
            (tree / "d.txt").write_text("d\n")
            for path in (base / "b.txt", base / "d.txt", tree / "c.txt", tree / "d.txt"):
                os.utime(path, ns=(1_000_000_000, 1_000_000_000))
            (patches / "change.patch").write_text(self.NEW)
            (patches / "keep.patch").write_text(self.KEEP)
            steps = [series.Step("chromium", "change.patch", 1), series.Step("chromium", "keep.patch", 2)]
            with mock.patch.multiple(series, HERE=str(patches), BASE=str(base), SRC=str(tree)), \
                    mock.patch.object(series, "read_series", return_value=steps):
                self.assertFalse(series.is_applied(steps[0], str(tree), steps[1:]))
                series.cmd_refresh(mock.Mock(platform="linux"))
                self.assertTrue(series.is_applied(steps[0], str(tree), steps[1:]))
            self.assertEqual((tree / "a.txt").read_text(), "new a\n")
            self.assertEqual((tree / "b.txt").read_text(), "b\n")
            self.assertEqual((tree / "c.txt").read_text(), "kept c\n")
            # An unchanged file keeps its time, so the build doesn't recompile what it feeds.
            self.assertEqual((tree / "c.txt").stat().st_mtime_ns, 1_000_000_000)
            # A written file is newer than the objects built from its old contents, and a file an earlier
            # refresh put back with the base's time is dated now, so ninja rebuilds what both feed.
            for name in ("a", "b", "d"):
                self.assertGreater((tree / f"{name}.txt").stat().st_mtime_ns, 1_000_000_000)
            self.assertEqual((tree / "d.txt").read_text(), "d\n")


class BaseTests(unittest.TestCase):
    CHANGE = RefreshTests.NEW

    def run_command(self, command, tree, **args):
        """`command` with one step, a change of a.txt, over the files `tree` holds."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for folder in ("patches", "base", "src", "out"):
                (root / folder).mkdir()
            (root / "patches/change.patch").write_text(self.CHANGE)
            for path, text in tree.items():
                (root / path).write_text(text)
            steps = [series.Step("chromium", "change.patch", 1)]
            with mock.patch.multiple(series, HERE=str(root / "patches"), BASE=str(root / "base"),
                                     SRC=str(root / "src")), \
                    mock.patch.object(series, "read_series", return_value=steps):
                result = command(SimpleNamespace(platform="linux", dir=str(root / "out"), **args))
            return result, {name: (root / name).read_text() for name in ("base/a.txt", "out/a.txt")
                            if (root / name).is_file()}

    def test_materialize_fails_when_a_patch_does(self):
        run = lambda text: self.run_command(series.cmd_materialize, {"base/a.txt": text}, until="change.patch")
        self.assertFalse(run("a\n")[0])
        self.assertTrue(run("something else\n")[0])

    def test_capture_names_a_file_the_tree_lacks(self):
        with self.assertRaisesRegex(SystemExit, "a.txt"):
            self.run_command(series.cmd_capture_base, {"base/a.txt": "stale\n"}, phase=None, force=True)
        _, files = self.run_command(series.cmd_capture_base, {"src/a.txt": "a\n"}, phase=None, force=False)
        self.assertEqual(files["base/a.txt"], "a\n")


class WindowsLineEndingTests(unittest.TestCase):
    RELATIVE = "chrome/browser/chrome_content_browser_client.cc"
    SOURCE = """blink::mojom::AutoplayPolicy DetermineWebContentsAutoplayPolicy(
    content::WebContents* web_contents,
    blink::mojom::AutoplayPolicy current_policy) {
  return current_policy;
}
"""
    PATCH = """diff --git a/chrome/browser/chrome_content_browser_client.cc b/chrome/browser/chrome_content_browser_client.cc
--- a/chrome/browser/chrome_content_browser_client.cc
+++ b/chrome/browser/chrome_content_browser_client.cc
@@ -1,5 +1,7 @@
 blink::mojom::AutoplayPolicy DetermineWebContentsAutoplayPolicy(
     content::WebContents* web_contents,
     blink::mojom::AutoplayPolicy current_policy) {
+  if (web_contents)
+    return current_policy;
   return current_policy;
 }
"""

    def test_patch_replays_crlf_baseline_without_mutating_it(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            patch_path = root / "fixture.patch"
            patch_path.write_text(self.PATCH, encoding="utf-8")
            with mock.patch.object(series, "HERE", str(root)):
                step = series.Step("chromium", "fixture.patch", 1, "win")
                step.target = "win"
                base = root / "base"
                target = base / self.RELATIVE
                target.parent.mkdir(parents=True)
                original = self.SOURCE.replace("\n", "\r\n").encode()
                target.write_bytes(original)
                failed = subprocess.run(["git", "apply", "--check", step.patch],
                                        cwd=base, capture_output=True)
                self.assertNotEqual(failed.returncode, 0)
                snapshot = root / "snapshot"
                with mock.patch.object(series, "BASE", str(base)):
                    self.assertEqual(series.materialize([step], str(snapshot)), [])
                applied = (snapshot / self.RELATIVE).read_bytes()
                self.assertIn(b"if (web_contents)", applied)
                self.assertNotIn(b"\r\n", applied)
                self.assertEqual(target.read_bytes(), original)
                # Live application and scratch replay must reproduce identical bytes.
                with mock.patch.object(series, "SRC", str(base)), \
                     mock.patch.object(series, "read_series", return_value=[step]):
                    args = SimpleNamespace(platform="win", phase=None)
                    series.cmd_apply(args)
                    self.assertEqual(target.read_bytes(), applied)
                    modified = target.stat().st_mtime_ns
                    series.cmd_apply(args)
                    self.assertEqual(target.stat().st_mtime_ns, modified)

    def test_binary_files_are_never_line_ending_normalized(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            patch_path = root / "fixture.patch"
            patch_path.write_text(self.PATCH, encoding="utf-8")
            with mock.patch.object(series, "HERE", str(root)):
                step = series.Step("chromium", "fixture.patch", 1, "win")
                step.target = "win"
                path = root / self.RELATIVE
                path.parent.mkdir(parents=True)
                data = b"binary\0\r\ncontent"
                path.write_bytes(data)
                series.normalize_windows_patch_files(step, directory)
                self.assertEqual(path.read_bytes(), data)


class HookCheckTests(unittest.TestCase):
    def test_the_check_covers_every_file_the_hooks_edit(self):
        script = (HERE.parent / "nncore" / "apply.sh").read_text()
        check, hooks = script.split('mkdir -p "$src/bay/core"')
        files = re.compile(r'"\$src/([\w./-]+\.\w+)"')
        self.assertEqual(set(files.findall(hooks)) - set(files.findall(check)), set())


if __name__ == "__main__":
    unittest.main()
