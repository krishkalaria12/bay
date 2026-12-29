"""Direct Chromium hooks for BayEngine. Validate every anchor before writing."""
import argparse
from pathlib import Path


def hooks():
    public = "chrome/browser/ui/browser_window/public/"
    interface = public + "browser_window_interface.h"
    yield interface, "// This is the public interface for a browser window.", """namespace bay_engine {
class BrowserDelegate;
}
namespace nncore {
class WindowHost;
}

// This is the public interface for a browser window."""
    anchor = "  virtual Type GetType() const = 0;"
    yield interface, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
  virtual bay_engine::BrowserDelegate* bay_delegate() const { return nullptr; }
#endif"""
    params = public + "create_browser_window.h"
    anchor = '#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"'
    yield params, anchor, '#include "base/memory/weak_ptr.h"\n' + anchor
    anchor = "  raw_ref<Profile> profile;"
    yield params, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
  base::WeakPtr<nncore::WindowHost> bay_host;
#endif"""
    browser = "chrome/browser/ui/browser.h"
    anchor = "  Type GetType() const override;"
    yield browser, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
  bay_engine::BrowserDelegate* bay_delegate() const override {
    return bay_delegate_.get();
  }
#endif"""
    anchor = "  const Type type_;"
    yield browser, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
  std::unique_ptr<bay_engine::BrowserDelegate> bay_delegate_;
#endif"""
    features = "chrome/browser/ui/browser_window/internal/browser_window_features.cc"
    impl = "chrome/browser/ui/browser.cc"
    for path in (impl, features):
        anchor = '#include "' + path.replace("/internal/", "/public/")[:-2] + 'h"'
        yield path, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
#include "bay/core/bay_engine_hooks.h"  // nogncheck
#endif"""
    anchor = "    : type_(params.type),"
    yield impl, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
      bay_delegate_(bay_engine::BrowserDelegate::Create(params.bay_host)),
#endif"""
    yield impl, "  if (custom_window) {", """  if (custom_window
#if BUILDFLAG(IS_MAC)
      && !bay_delegate_->is_ours()
#endif
  ) {"""
    anchor = "  browser_web_contents_delegate_ = std::make_unique<BrowserWebContentsDelegate>("
    yield features, anchor, """#if BUILDFLAG(IS_MAC)
  browser_web_contents_delegate_ = bay_engine::CreateWebContentsDelegate(
#else
""" + anchor + """
#endif"""
    for path, locale in (("chrome/app/chrome_main_delegate.cc", "locale"),
                         ("chrome/browser/chrome_resource_bundle_helper.cc", "preferred_locale")):
        anchor = '#include "build/build_config.h"'
        yield path, anchor, anchor + """
#if BUILDFLAG(IS_MAC)
#include "bay/core/nn_strings.h"  // nogncheck
#endif"""
        anchor = locale + ", nullptr, ui::ResourceBundle::LOAD_COMMON_RESOURCES);"
        yield path, anchor, locale + """,
#if BUILDFLAG(IS_MAC)
            nncore::ProductStrings(),
#else
            nullptr,
#endif
            ui::ResourceBundle::LOAD_COMMON_RESOURCES);"""
    # The host owns the NSApplication delegate, menus and initial windows.
    mac = "chrome/browser/chrome_browser_main_mac.mm"
    yield mac, """  // Create the app delegate by requesting the shared AppController.
  CHECK_EQ(nil, NSApp.delegate);
  AppController* app_controller = AppController.sharedController;
  CHECK_NE(nil, NSApp.delegate);

  chrome::BuildMainMenu(NSApp, app_controller,
                        l10n_util::GetStringUTF16(IDS_PRODUCT_NAME),
                        /*is_pwa=*/false,
                        /*is_rtl=*/base::i18n::IsRTL());
  [app_controller mainMenuCreated];""", "  // BayEngine keeps the host's application delegate and menu."
    yield mac, "  [AppController.sharedController didEndMainMessageLoop];", \
        "  // BayEngine signals shutdown through NNBrowserMainExtraParts."
    anchor = "  if (browser_creator_->Start(*base::CommandLine::ForCurrentProcess(),"
    yield "chrome/browser/chrome_browser_main.cc", anchor, """  if (
#if BUILDFLAG(IS_MAC)
      !base::CommandLine::ForCurrentProcess()->HasSwitch(switches::kNoStartupWindow) &&
#endif
      browser_creator_->Start(*base::CommandLine::ForCurrentProcess(),"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("src", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    edits = {}
    for path, old, new in hooks():
        target = args.src / path
        source = edits[target] if target in edits else target.read_text()
        if source.count(new) == 1:
            continue
        if args.check or source.count(old) != 1:
            parser.error(f"{path}: expected one BayEngine anchor for {old.splitlines()[0]!r}")
        edits[target] = source.replace(old, new)
    for path, source in edits.items():
        path.write_text(source)


if __name__ == "__main__":
    main()
