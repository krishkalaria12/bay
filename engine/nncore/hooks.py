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


# Post-series macOS layer hooks applied by engine/nncore/apply.py.
# Operations: ("before"|"after"|"before_first"|"after_first"|"replace", anchor, text)
# or ("after_scope", scope, anchor, text).
def layer_hooks():
    return [
        ("chrome/BUILD.gn", ('"//bay/core"',), [
            ("after_scope", 'target(_dll_target_type, "chrome_dll")',
             '      "//third_party/cld_3/src/src:cld_3",\n',
             '      "//bay/core",  # Bay: NNCore (engine/nncore)\n'),
        ], "hooked //chrome:chrome_dll"),

        ("chrome/app/chrome_main.cc", ("nncore::NNMainDelegate",), [
            ("replace_first",
             "#else  // BUILDFLAG(IS_WIN)\n  ChromeMainDelegate chrome_main_delegate(\n"
             "      {.exe_entry_point_ticks = base::TimeTicks::Now()});",
             "#else  // BUILDFLAG(IS_WIN)\n  // Bay: NNCore's delegate (engine/nncore), a ChromeMainDelegate.\n"
             "  nncore::NNMainDelegate chrome_main_delegate(\n"
             "      {.exe_entry_point_ticks = base::TimeTicks::Now()});"),
            ("after_first", '#if BUILDFLAG(IS_MAC)\n#include "chrome/app/chrome_main_mac.h"\n',
             '#include "bay/core/nn_main_delegate.h"  // nogncheck\n'),
        ], "hooked ChromeMain"),

        ("chrome/browser/ui/read_anything/read_anything_side_panel_controller.cc", ("Bay: NNCore",), [
            ("replace",
             "    if (!webui_browser::IsWebUIBrowserEnabled()) {\n      CHECK_IS_TEST();\n    }",
             "    // Bay: NNCore's Browsers have no BrowserView, so no side panel UI.\n"
             "    if (!webui_browser::IsWebUIBrowserEnabled() &&\n"
             "        !browser_window_interface->bay_delegate()) {\n      CHECK_IS_TEST();\n    }"),
        ], "hooked ReadAnythingSidePanelController"),

        ("chrome/browser/ui/toasts/toast_controller.cc", ("Bay: NNCore's Browsers",), [
            ("replace",
             "    if (!webui_browser::IsWebUIBrowserEnabled()) {\n      CHECK_IS_TEST();\n    }",
             "    // Bay: NNCore's Browsers have no BrowserView to anchor a toast to.\n"
             "    if (!webui_browser::IsWebUIBrowserEnabled() &&\n"
             "        !(browser_window_interface_ &&\n"
             "          browser_window_interface_->bay_delegate())) {\n      CHECK_IS_TEST();\n    }"),
        ], "hooked ToastController"),

        ("chrome/browser/ui/toasts/toast_controller.cc", ("Bay: NNCore shows no toast",), [
            ("replace", "bool ToastController::MaybeShowToast(ToastParams params) {\n  if (!CanShowToast(params.toast_id)) {",
             """bool ToastController::MaybeShowToast(ToastParams params) {
  // Bay: NNCore shows no toast without an anchor, before any state is set.
  if (browser_window_interface_ && browser_window_interface_->bay_delegate()) {
    const ToastSpecification* spec =
        toast_registry_->GetToastSpecification(params.toast_id);
    if (!spec || !GetAnchorView(spec->is_global_scope())) {
      RecordToastFailedToShow(params.toast_id);
      return false;
    }
  }
  if (!CanShowToast(params.toast_id)) {"""),
        ], "hooked ToastController::MaybeShowToast"),

        ("chrome/browser/ui/browser.cc", ("g_bay_browser_window_factory(this)",), [
            ("before", "Browser::Browser(BrowserWindowCreateParams params)\n",
             "// Bay: NNCore (engine/nncore) supplies the window of a Browser it hosts.\n"
             "BrowserWindow* (*g_bay_browser_window_factory)(Browser*) = nullptr;\n\n"),
            ("replace", """  window_ =
      custom_window
          ? std::unique_ptr<BrowserWindow, BrowserWindowDeleter>(custom_window)
          : BrowserWindow::CreateBrowserWindow(this, user_gesture,
                                               in_tab_dragging);\n""",
             """  // Bay: NNCore may host a Browser Chrome makes itself.
  BrowserWindow* const hosted_window =
      !custom_window && g_bay_browser_window_factory
          ? g_bay_browser_window_factory(this)
          : nullptr;
  window_ =
      custom_window || hosted_window
          ? std::unique_ptr<BrowserWindow, BrowserWindowDeleter>(
                custom_window ? custom_window : hosted_window)
          : BrowserWindow::CreateBrowserWindow(this, user_gesture,
                                               in_tab_dragging);\n"""),
        ], "hooked Browser window creation"),

        ("chrome/browser/ui/sad_tab_controller.cc", ("Bay: NNCore",), [
            ("replace",
             "  BrowserView* browser_view = BrowserView::GetBrowserViewForBrowser(browser);\n"
             "  CHECK(browser_view, base::NotFatalUntil::M162);\n",
             "  BrowserView* browser_view = BrowserView::GetBrowserViewForBrowser(browser);\n"
             "  // Bay: NNCore's Browsers have no BrowserView (engine/nncore).\n"
             "  if (!browser_view) {\n    return nullptr;\n  }\n"),
        ], "hooked SadTabController"),

        ("chrome/browser/ui/autofill/autofill_popup_controller_impl.cc", ("g_bay_autofill_suggestions_shown",), [
            ("before", "void AutofillPopupControllerImpl::Show(\n",
             "// Bay: NNCore (engine/nncore) hears of each dropdown shown.\n"
             "void (*g_bay_autofill_suggestions_shown)(\n"
             "    content::WebContents* web_contents,\n"
             "    base::span<const Suggestion> suggestions) = nullptr;\n\n"),
            ("before", "  delegate_->OnSuggestionsShown(non_filtered_suggestions_, GetPopupMetadata());\n",
             "  // Bay: NNCore\n"
             "  if (g_bay_autofill_suggestions_shown && IsRootPopup() && web_contents_) {\n"
             "    g_bay_autofill_suggestions_shown(web_contents_.get(),\n"
             "                                           non_filtered_suggestions_);\n  }\n"),
        ], None),

        ("chrome/browser/ui/autofill/autofill_popup_controller_impl.cc", ("bay_alive",), [
            ("replace", "    if (!view_->Show(autoselect_first_suggestion)) {\n      return;\n    }\n",
             """    auto bay_alive = GetWeakPtr();
    if (!view_->Show(autoselect_first_suggestion)) {
      // Bay: NNCore hears of a dropdown on screen whose search bar couldn't
      // take focus (an app that isn't active), which Chrome doesn't count as shown.
      if (bay_alive && view_ && g_bay_autofill_suggestions_shown &&
          IsRootPopup() && web_contents_) {
        g_bay_autofill_suggestions_shown(web_contents_.get(),
                                               non_filtered_suggestions_);
      }
      return;
    }\n"""),
        ], "hooked AutofillPopupControllerImpl"),

        ("content/browser/renderer_host/render_widget_host_view_base.cc", ("g_bay_opacity_from_default_color",), [
            ("before", "void RenderWidgetHostViewBase::CopyBackgroundColorIfPresentFrom(\n",
             "// Bay: NNCore (engine/nncore) has a translucent page background.\n"
             "bool g_bay_opacity_from_default_color = false;\n\n"),
            ("replace", """  bool was_opaque = IsBackgroundColorOpaque();
  content_background_color_ = other_base.content_background_color_;
  default_background_color_ = other_base.default_background_color_;
  UpdateBackgroundColor();
  bool opaque = IsBackgroundColorOpaque();\n""",
             """  bool was_opaque = IsBackgroundColorOpaque();
  // Bay: NNCore
  const auto bay_opaque = [this] {
    return !default_background_color_ ||
           SkColorGetA(*default_background_color_) == SK_AlphaOPAQUE;
  };
  if (g_bay_opacity_from_default_color) {
    was_opaque = bay_opaque();
  }
  content_background_color_ = other_base.content_background_color_;
  default_background_color_ = other_base.default_background_color_;
  UpdateBackgroundColor();
  bool opaque = g_bay_opacity_from_default_color ? bay_opaque()
                                                       : IsBackgroundColorOpaque();\n"""),
        ], "hooked RenderWidgetHostViewBase"),

        ("chrome/browser/external_protocol/external_protocol_handler.cc", ("g_bay_external_protocol_dialog(",), [
            ("before_first", "\nnamespace {\n", """
// Bay: NNCore (engine/nncore) shows this dialog itself for the tabs it hosts.
bool (*g_bay_external_protocol_dialog)(
    const GURL& url,
    content::WebContents* web_contents,
    const std::optional<url::Origin>& initiating_origin,
    content::WeakDocumentPtr initiator_document,
    const std::u16string& program_name) = nullptr;\n"""),
            ("replace",
             "  CHECK(web_contents, base::NotFatalUntil::M161);\n  if (delegate) {\n"
             "    delegate->RunExternalProtocolDialog(url, web_contents, page_transition,",
             """  CHECK(web_contents, base::NotFatalUntil::M161);
  // Bay: NNCore
  if (!delegate && g_bay_external_protocol_dialog &&
      g_bay_external_protocol_dialog(url, web_contents, initiating_origin,
                                           initiator_document, program_name)) {
    return;
  }
  if (delegate) {
    delegate->RunExternalProtocolDialog(url, web_contents, page_transition,"""),
        ], "hooked external protocol dialog"),

        ("chrome/browser/history/history_tab_helper.cc", ("g_bay_history_eligible(",), [
            ("before", "bool HistoryTabHelper::IsEligibleTab(\n",
             "// Bay: NNCore (engine/nncore) keeps its own pages out of history.\n"
             "bool (*g_bay_history_eligible)(content::WebContents*) = nullptr;\n\n"),
            ("after", "  if (force_eligible_tab_for_testing_) {\n    return true;\n  }\n",
             "  // Bay: NNCore\n  if (g_bay_history_eligible && web_contents() &&\n"
             "      !g_bay_history_eligible(web_contents())) {\n    return false;\n  }\n"),
        ], "hooked HistoryTabHelper"),

        ("extensions/browser/api/declarative_net_request/action_tracker.cc", ("g_bay_dnr_rule_matched(",), [
            ("before", "namespace extensions::declarative_net_request {\n",
             "// Bay: NNCore (engine/nncore) counts what extensions' rules did to a tab's requests.\n"
             "void (*g_bay_dnr_rule_matched)(\n"
             "    content::BrowserContext* browser_context,\n"
             "    int tab_id,\n"
             "    const extensions::declarative_net_request::RequestAction& action,\n"
             "    const extensions::WebRequestInfo& request) = nullptr;\n\n"),
            ("after", "  const int tab_id =\n      GetTabIdForMatchedRule(browser_context_, request_info.frame_data.tab_id);\n",
             "  // Bay: NNCore\n  if (g_bay_dnr_rule_matched) {\n"
             "    g_bay_dnr_rule_matched(browser_context_, tab_id, request_action,\n"
             "                                 request_info);\n  }\n"),
        ], "hooked declarativeNetRequest's ActionTracker"),

        ("extensions/browser/api/declarative_net_request/rules_monitor_service.cc",
         ("g_bay_dnr_rulesets_in_force(", "Bay: NNCore. A component extension"), [
            ("before", "namespace extensions {\nnamespace declarative_net_request {\n",
             "// Bay: NNCore (engine/nncore) holds a profile's navigations until a content blocker's\n"
             "// rulesets are in force.\n"
             "void (*g_bay_dnr_rulesets_in_force)(\n"
             "    content::BrowserContext* browser_context,\n"
             "    const extensions::ExtensionId& extension_id,\n"
             "    bool all_loaded) = nullptr;\n\n"),
            ("replace",
             "  update_dynamic_or_session_rules_queue_map_[load_data.extension_id]\n"
             "      .SetReadyToExecuteApiCalls();\n}\n\n"
             "void RulesMonitorService::OnNewStaticRulesetsLoaded(\n",
             """  update_dynamic_or_session_rules_queue_map_[load_data.extension_id]
      .SetReadyToExecuteApiCalls();

  // Bay: NNCore
  if (g_bay_dnr_rulesets_in_force) {
    g_bay_dnr_rulesets_in_force(
        context_, load_data.extension_id,
        !notify_ruleset_failed_to_load && !global_rule_limit_exceeded);
  }
}

void RulesMonitorService::OnNewStaticRulesetsLoaded(\n"""),
            ("replace", """      if (!helper.GetStaticRulesetChecksum(extension->id(), source.id(),
                                           expected_ruleset_checksum)) {
        // This might happen on prefs corruption.
        LogLoadRulesetResult(LoadRulesetResult::kErrorChecksumNotFound);
        ruleset_failed_to_load = true;
        continue;
      }

      RulesetInfo static_ruleset(std::move(source));
      static_ruleset.set_expected_checksum(expected_ruleset_checksum);
      load_data.rulesets.push_back(std::move(static_ruleset));\n""",
             """      const bool indexed = helper.GetStaticRulesetChecksum(
          extension->id(), source.id(), expected_ruleset_checksum);
      // Bay: NNCore. A component extension was never installed, so
      // nothing indexed its rulesets: index them now, as for a ruleset
      // enabled after install (no expected checksum), and keep the checksum.
      if (!indexed &&
          !Manifest::IsComponentLocation(extension->location())) {
        // This might happen on prefs corruption.
        LogLoadRulesetResult(LoadRulesetResult::kErrorChecksumNotFound);
        ruleset_failed_to_load = true;
        continue;
      }

      RulesetInfo static_ruleset(std::move(source));
      if (indexed) {
        static_ruleset.set_expected_checksum(expected_ruleset_checksum);
      }
      load_data.rulesets.push_back(std::move(static_ruleset));\n"""),
        ], "hooked declarativeNetRequest's RulesMonitorService"),

        ("chrome/browser/extensions/browser_window_util.cc", ("Bay: NNCore",), [
            ("after", '#include "components/tabs/public/tab_interface.h"\n',
             '\n#include "build/build_config.h"\n#if BUILDFLAG(IS_MAC)\n'
             '#include "bay/core/bay_engine_hooks.h"  // nogncheck\n#endif\n'),
            ("after",
             "  if (restrict_to_normal_browsers &&\n"
             "      browser.GetType() != BrowserWindowInterface::TYPE_NORMAL) {\n    return false;\n  }\n",
             "\n#if BUILDFLAG(IS_MAC)\n"
             "  // Bay: NNCore. The host's own hidden pages are no extension's window.\n"
             "  if (bay_engine::IsHiddenFromExtensions(&browser)) {\n    return false;\n  }\n#endif\n"),
        ], "hooked extensions' browser_window_util"),

        ("chrome/browser/ui/extensions/extension_install_ui_desktop.cc", ("g_bay_extension_installed(",), [
            ("before", "using content::BrowserThread;\n",
             "// Bay: NNCore (engine/nncore) shows the post-install UI for the windows it hosts.\n"
             "bool (*g_bay_extension_installed)(\n"
             "    Profile* profile,\n"
             "    scoped_refptr<const extensions::Extension> extension,\n"
             "    const SkBitmap* icon) = nullptr;\n\n"),
            ("before", "  // Extensions aren't enabled by default in incognito so we confirm\n"
             "  // the install in a normal window.\n",
             "  // Bay: NNCore\n  if (g_bay_extension_installed &&\n"
             "      g_bay_extension_installed(profile(), extension, icon)) {\n    return;\n  }\n\n"),
        ], "hooked the extension post-install UI"),

        ("chrome/browser/download/download_crx_util.cc", ("g_bay_prompts_without_tab",), [
            ("after", "namespace download_crx_util {\n",
             "\n// Bay: NNCore (engine/nncore) shows the install prompt itself, without a tab.\n"
             "bool g_bay_prompts_without_tab = false;\n\n"),
            ("before", "  if (!web_contents) {\n    BrowserWindowInterface* browser =\n",
             """  // Bay: NNCore
  if (!web_contents && g_bay_prompts_without_tab) {
    return std::make_unique<ExtensionInstallPrompt>(
        profile, gfx::NativeWindow(),
        std::make_unique<extensions::InstallPromptData>(
            extensions::InstallPromptData::UNSET_PROMPT_TYPE));
  }\n"""),
        ], "hooked download_crx_util's install prompt"),

        ("components/embedder_support/user_agent_utils.cc", ("g_bay_user_agent_brand",), [
            ("before_first", "namespace embedder_support {\n",
             "// Bay: NNCore (engine/nncore) reports Chrome's brand.\n"
             "const char* g_bay_user_agent_brand = nullptr;\n\n"),
            ("after", "#if !BUILDFLAG(CHROMIUM_BRANDING)\n  brand = version_info::GetProductName();\n#endif\n",
             "  // Bay: NNCore\n  if (g_bay_user_agent_brand) {\n    brand = g_bay_user_agent_brand;\n  }\n"),
        ], "hooked the user agent brand"),

        ("chrome/browser/picture_in_picture/auto_picture_in_picture_tab_strip_observer_helper.h",
         ("BayHostVisibilityChanged",), [
            ("before", " private:\n  void UpdateIsTabActivated(const TabStripModel* tab_strip_model);\n",
             "  // Bay: NNCore's host showed or hid `contents`: if it is this helper's tab, read it\n"
             "  // again, as on a strip change (true).\n"
             "  bool BayHostVisibilityChanged(content::WebContents* contents);\n\n"),
        ], None),

        ("chrome/browser/picture_in_picture/auto_picture_in_picture_tab_strip_observer_helper.cc",
         ("g_bay_tab_shown_by_host",), [
            ("after", '#include "chrome/browser/picture_in_picture/auto_picture_in_picture_tab_strip_observer_helper.h"\n',
             '\n#include <set>\n\n#include "base/no_destructor.h"\n'),
            ("before", "// static\nstd::unique_ptr<AutoPictureInPictureTabObserverHelperBase>\n", """// Bay: NNCore (engine/nncore) shows tabs itself: 1 shown, 0 hidden, -1 the strip decides.
int (*g_bay_tab_shown_by_host)(content::WebContents*) = nullptr;

namespace {
// Bay: NNCore: the helpers observing a strip, to tell of the host's changes.
std::set<AutoPictureInPictureTabStripObserverHelper*>& BayObserving() {
  static base::NoDestructor<std::set<AutoPictureInPictureTabStripObserverHelper*>> helpers;
  return *helpers;
}
}  // namespace

// Bay: NNCore
void BayAutoPictureInPictureHostVisibilityChanged(
    content::WebContents* contents) {
  for (AutoPictureInPictureTabStripObserverHelper* helper : BayObserving()) {
    if (helper->BayHostVisibilityChanged(contents)) {
      return;
    }
  }
}

bool AutoPictureInPictureTabStripObserverHelper::BayHostVisibilityChanged(
    content::WebContents* contents) {
  if (!is_observing_ || GetObservedWebContents() != contents) {
    return false;
  }
  const bool old_is_tab_activated = is_tab_activated_;
  UpdateIsTabActivated(GetCurrentTabStripModel());
  if (is_tab_activated_ != old_is_tab_activated) {
    RunCallback(is_tab_activated_);
  }
  return true;
}

"""),
            ("after", "  is_observing_ = true;\n", "  BayObserving().insert(this);  // Bay: NNCore\n"),
            ("after", "  is_observing_ = false;\n", "  BayObserving().erase(this);  // Bay: NNCore\n"),
            ("replace", "  if (tab_strip_model) {\n    // If there is not currently a selected tab, then the tabstrip is still\n",
             """  if (tab_strip_model) {
    // Bay: NNCore (a split's other pane is shown, a tab under the host's own page isn't)
    const int shown = g_bay_tab_shown_by_host
                          ? g_bay_tab_shown_by_host(GetObservedWebContents())
                          : -1;
    if (shown >= 0) {
      is_tab_activated_ = shown == 1;
      return;
    }
    // If there is not currently a selected tab, then the tabstrip is still\n"""),
            ("replace", "  return observed_tab_strip_model_->GetActiveWebContents();\n}\n",
             """  content::WebContents* active = observed_tab_strip_model_->GetActiveWebContents();
  // Bay: NNCore (a tab the host hides isn't the one the user went to)
  if (active && g_bay_tab_shown_by_host &&
      g_bay_tab_shown_by_host(active) == 0) {
    return nullptr;
  }
  return active;
}\n"""),
        ], "hooked auto picture-in-picture's tab strip observer"),

        ("chrome/browser/ui/views/permissions/permission_prompt_factory.cc", ("g_bay_permission_prompt(web_contents",), [
            ("before",
             "std::unique_ptr<permissions::PermissionPrompt> CreatePermissionPrompt(\n"
             "    content::WebContents* web_contents,\n"
             "    permissions::PermissionPrompt::Delegate* delegate) {\n",
             "std::unique_ptr<permissions::PermissionPrompt> (*g_bay_permission_prompt)(\n"
             "    content::WebContents*, permissions::PermissionPrompt::Delegate*, bool*) = nullptr;\n\n"),
            ("after",
             "std::unique_ptr<permissions::PermissionPrompt> CreatePermissionPrompt(\n"
             "    content::WebContents* web_contents,\n"
             "    permissions::PermissionPrompt::Delegate* delegate) {\n",
             """  if (g_bay_permission_prompt) {
    bool use_chrome = true;
    auto prompt = g_bay_permission_prompt(web_contents, delegate, &use_chrome);
    if (!use_chrome) {
      return prompt;
    }
  }\n\n"""),
        ], None),

        ("components/permissions/permission_request_manager.cc", ("g_bay_permission_tab_shown",), [
            ("before", "namespace permissions {\n",
             "// Bay: NNCore (engine/nncore) shows tabs itself: 1 shown, 0 hidden, -1 the strip decides.\n"
             "int (*g_bay_permission_tab_shown)(content::WebContents*) = nullptr;\n\n"),
            ("after", "namespace permissions {\n", """
namespace {
// Bay: NNCore: whether a tab can prompt, as the host shows it (or `chrome_says`).
bool BayTabActive(content::WebContents* contents, bool chrome_says) {
  const int shown = g_bay_permission_tab_shown && contents
                        ? g_bay_permission_tab_shown(contents)
                        : -1;
  return shown < 0 ? chrome_says : shown == 1;
}
}  // namespace\n"""),
            ("replace", """  // If `tab_subscriptions_` isn't empty, defer to those listeners instead.
  if (!tab_subscriptions_.empty()) {
    return;
  }
  bool prior_tab_is_active_ = tab_is_active_;
  tab_is_active_ = visibility != content::Visibility::HIDDEN;\n""",
             """  // If `tab_subscriptions_` isn't empty, defer to those listeners instead.
  // Bay: NNCore (unless the host says)
  const bool host_says =
      g_bay_permission_tab_shown &&
      g_bay_permission_tab_shown(web_contents()) >= 0;
  if (!tab_subscriptions_.empty() && !host_says) {
    return;
  }
  bool prior_tab_is_active_ = tab_is_active_;
  tab_is_active_ = BayTabActive(
      web_contents(), visibility != content::Visibility::HIDDEN);\n"""),
            ("replace", "  tab_is_active_ = tab_interface->IsActivated();\n",
             "  tab_is_active_ =\n      BayTabActive(web_contents(), tab_interface->IsActivated());  // Bay: NNCore\n"),
            ("replace", "  const bool prior_tab_is_active_ = tab_is_active_;\n  tab_is_active_ = is_active;\n",
             "  const bool prior_tab_is_active_ = tab_is_active_;\n"
             "  tab_is_active_ = BayTabActive(web_contents(), is_active);  // Bay: NNCore\n"),
        ], "hooked the permission request manager's tab activation"),

        ("chrome/browser/ui/views/file_system_access/file_system_access_restore_permission_bubble_view.cc",
         ("g_bay_file_system_restore_prompt",), [
            ("before",
             "void ShowFileSystemAccessRestorePermissionDialog(\n"
             "    const FileSystemAccessPermissionRequestManager::RequestData& request,\n"
             "    base::OnceCallback<void(permissions::PermissionAction)> callback,\n"
             "    content::WebContents* web_contents) {\n",
             "// Bay: NNCore (engine/nncore) asks its host; it takes `callback` when it does.\n"
             "bool (*g_bay_file_system_restore_prompt)(\n"
             "    const FileSystemAccessPermissionRequestManager::RequestData& request,\n"
             "    base::OnceCallback<void(permissions::PermissionAction)>& callback,\n"
             "    content::WebContents* web_contents) = nullptr;\n\n"),
            ("after",
             "void ShowFileSystemAccessRestorePermissionDialog(\n"
             "    const FileSystemAccessPermissionRequestManager::RequestData& request,\n"
             "    base::OnceCallback<void(permissions::PermissionAction)> callback,\n"
             "    content::WebContents* web_contents) {\n",
             "  // Bay: NNCore\n  if (g_bay_file_system_restore_prompt &&\n"
             "      g_bay_file_system_restore_prompt(request, callback, web_contents)) {\n    return;\n  }\n"),
        ], "hooked the File System Access restore prompt"),

        ("chrome/browser/ui/tabs/tab_dialog_manager.cc", ("g_bay_tab_shown_by_host",), [
            ("before", "namespace tabs {\n",
             "// Bay: NNCore (engine/nncore) shows tabs itself: 1 shown, 0 hidden, -1 the strip decides.\n"
             "extern int (*g_bay_tab_shown_by_host)(content::WebContents*);\n\n"),
            ("replace",
             "  return GetWidgetVisibility(tab_interface_->IsVisible(), is_minimized,\n"
             "                             params_->should_show_callback);\n",
             """  // Bay: NNCore (the host's reading, when it gave one)
  const int shown =
      g_bay_tab_shown_by_host
          ? g_bay_tab_shown_by_host(tab_interface_->GetContents())
          : -1;
  return GetWidgetVisibility(
      shown < 0 ? tab_interface_->IsVisible() : shown == 1, is_minimized,
      params_->should_show_callback);\n"""),
            ("replace", "void TabDialogManager::TabWillEnterBackground(TabInterface* tab_interface) {\n  if (widget_) {\n",
             """void TabDialogManager::TabWillEnterBackground(TabInterface* tab_interface) {
  // Bay: NNCore
  if (widget_ && g_bay_tab_shown_by_host &&
      g_bay_tab_shown_by_host(tab_interface_->GetContents()) == 1) {
    return;
  }
  if (widget_) {\n"""),
        ], "hooked TabDialogManager's visibility"),

        ("chrome/browser/performance_manager/user_tuning/cpu_health_tracker.cc",
         ("g_bay_skip_cpu_health_sampling",), [
            ("before", "namespace performance_manager::user_tuning {\n",
             "// Bay: NNCore (engine/nncore) shows no performance-intervention button.\n"
             "bool g_bay_skip_cpu_health_sampling = false;\n\n"),
            ("replace",
             "  std::unique_ptr<system_cpu::CpuProbe> cpu_probe =\n      system_cpu::CpuProbe::Create();\n  if (cpu_probe) {",
             "  std::unique_ptr<system_cpu::CpuProbe> cpu_probe =\n"
             "      g_bay_skip_cpu_health_sampling ? nullptr\n"
             "                                     : system_cpu::CpuProbe::Create();\n  if (cpu_probe) {"),
        ], "hooked CpuHealthTracker's sampling"),

        ("components/memory_pressure/disk_space_memory_pressure_evaluator_mac.cc",
         ("g_bay_disk_space_check_seconds",), [
            ("before", "namespace memory_pressure::mac {\n",
             "// Bay: NNCore (engine/nncore) checks free disk less often while there's plenty.\n"
             "int g_bay_disk_space_check_seconds = 0;\n\n"
             "namespace {\nconstexpr base::ByteSize kBayRelaxedDiskSpace = base::GiB(20);\n}\n\n"),
            ("before", "  UpdatePressureAndManageNotifications(new_disk_vote);\n", """  // Bay: NNCore
  if (g_bay_disk_space_check_seconds > 0) {
    const base::TimeDelta period =
        disk_space_info.has_value() &&
                disk_space_info->available > kBayRelaxedDiskSpace
            ? base::Seconds(g_bay_disk_space_check_seconds)
            : kDiskSpaceCheckPeriod;
    if (disk_space_check_timer_.GetCurrentDelay() != period) {
      disk_space_check_timer_.Start(
          FROM_HERE, period,
          base::BindRepeating(&DiskSpaceMemoryPressureEvaluator::CheckDiskSpace,
                              weak_ptr_factory_.GetWeakPtr()));
    }
  }\n\n"""),
        ], "hooked the disk space check's period"),

        ("device/fido/cable/v2_discovery.h", ("SetHybridUiShown",), [
            ("after", "  void StartInternal() override;\n\n",
             "  // Bay: NNCore. Whether `model`'s sheet shows the phone steps.\n"
             "  static void SetHybridUiShown(const void* model, bool shown);\n\n"),
            ("after", "  bool device_committed_ = false;\n",
             "  // Bay: NNCore. A scan was asked for; it runs while a phone sheet shows.\n"
             "  bool scan_wanted_ = false;\n"),
        ], None),

        ("device/fido/cable/v2_discovery.cc", ("g_bay_hybrid_scan_on_demand",), [
            ("after", '#include "base/metrics/histogram_functions.h"\n', '#include "base/no_destructor.h"\n'),
            ("before", "namespace device::cablev2 {\n\nnamespace {\n",
             "// Bay: NNCore (engine/nncore) scans for a phone only while a phone sheet shows.\n"
             "bool g_bay_hybrid_scan_on_demand = false;\n\n"),
            ("after", "namespace device::cablev2 {\n\nnamespace {\n", """
// Bay: NNCore. The dialog models showing a phone step.
base::flat_set<const void*>& ModelsShowingHybrid() {
  static base::NoDestructor<base::flat_set<const void*>> models;
  return *models;
}

// Bay: NNCore. Discoveries that asked for a scan.
std::vector<base::WeakPtr<Discovery>>& ScanWaiters() {
  static base::NoDestructor<std::vector<base::WeakPtr<Discovery>>> waiters;
  return *waiters;
}\n"""),
            ("replace", "      event_callback_));\n}\n\nvoid Discovery::PairingIsInvalid(",
             "      event_callback_));\n  // Bay: NNCore. A linked phone was contacted: listen for its advert.\n"
             "  if (g_bay_hybrid_scan_on_demand && scan_wanted_ && !discovery_session_) {\n"
             "    StartCableDiscovery();\n  }\n}\n\nvoid Discovery::PairingIsInvalid("),
            ("before", "void Discovery::StartCableDiscovery() {\n", """// static
void Discovery::SetHybridUiShown(const void* model, bool shown) {
  base::flat_set<const void*>& models = ModelsShowingHybrid();
  const bool was_shown = !models.empty();
  if (shown) {
    models.insert(model);
  } else {
    models.erase(model);
  }
  if (was_shown == !models.empty()) {
    return;
  }
  std::vector<base::WeakPtr<Discovery>> live;
  for (const base::WeakPtr<Discovery>& waiter : ScanWaiters()) {
    if (waiter) {
      live.push_back(waiter);
    }
  }
  ScanWaiters() = live;
  for (const base::WeakPtr<Discovery>& discovery : live) {
    if (!discovery) {
      continue;
    }
    if (!models.empty()) {
      discovery->StartCableDiscovery();
    } else if (discovery->tunnels_pending_advert_.empty()) {
      discovery->discovery_session_.reset();
    }
  }
}\n\n"""),
            ("after", "void Discovery::StartCableDiscovery() {\n", """  // Bay: NNCore
  if (g_bay_hybrid_scan_on_demand) {
    if (!scan_wanted_) {
      scan_wanted_ = true;
      std::erase_if(ScanWaiters(), [](const base::WeakPtr<Discovery>& waiter) {
        return !waiter;
      });
      ScanWaiters().push_back(weak_factory_.GetWeakPtr());
    }
    if (ModelsShowingHybrid().empty() && tunnels_pending_advert_.empty()) {
      return;
    }
  }\n"""),
            ("replace", '  FIDO_LOG(DEBUG) << "Discovery session started.";\n  SetDiscoverySession(std::move(session));\n',
             """  FIDO_LOG(DEBUG) << "Discovery session started.";
  // Bay: NNCore. The sheet closed while the session started.
  if (g_bay_hybrid_scan_on_demand && ModelsShowingHybrid().empty() &&
      tunnels_pending_advert_.empty()) {
    return;
  }
  SetDiscoverySession(std::move(session));\n"""),
            ("replace", "Discovery::~Discovery() {\n  if (adapter_) {\n", """Discovery::~Discovery() {
  // Bay: NNCore
  if (scan_wanted_) {
    std::erase_if(ScanWaiters(), [this](const base::WeakPtr<Discovery>& waiter) {
      return !waiter || waiter.get() == this;
    });
  }
  if (adapter_) {\n"""),
            ("after", "}  // namespace device::cablev2\n",
             "\n// Bay: NNCore (the WebAuthn dialog model reports its step).\n"
             "void BaySetHybridUiShown(const void* model, bool shown) {\n"
             "  device::cablev2::Discovery::SetHybridUiShown(model, shown);\n}\n"),
        ], "hooked the hybrid discovery's scan"),

        ("chrome/browser/webauthn/authenticator_request_dialog_model.cc", ("BaySetHybridUiShown",), [
            ("before", "AuthenticatorRequestDialogModel::~AuthenticatorRequestDialogModel() {\n",
             "// Bay: NNCore (engine/nncore): the hybrid discovery scans only while a phone\n"
             "// step shows (device/fido/cable/v2_discovery.cc).\n"
             "extern bool g_bay_hybrid_scan_on_demand;\n"
             "void BaySetHybridUiShown(const void* model, bool shown);\n\n"),
            ("after", "AuthenticatorRequestDialogModel::~AuthenticatorRequestDialogModel() {\n",
             "  BaySetHybridUiShown(this, false);\n"),
            ("after", "  const StepUIType previous_ui_type = step_ui_type(step_);\n  step_ = step;\n",
             "  // Bay: NNCore\n  if (g_bay_hybrid_scan_on_demand) {\n"
             "    BaySetHybridUiShown(this, step_ == Step::kCableV2QRCode ||\n"
             "                                  step_ == Step::kCableV2Connecting ||\n"
             "                                  step_ == Step::kCableV2Connected);\n  }\n"),
        ], "hooked the WebAuthn dialog's phone steps"),

        ("device/bluetooth/bluetooth_low_energy_adapter_apple.h", ("OnLowEnergyCentralManagerStateUpdated",), [
            ("after", "  virtual void TriggerSystemPermissionPrompt() = 0;\n",
             "  // Bay: NNCore. CoreBluetooth's central manager changed state.\n"
             "  virtual void OnLowEnergyCentralManagerStateUpdated() {}\n"),
        ], None),

        ("device/bluetooth/bluetooth_low_energy_adapter_apple.mm", ("OnLowEnergyCentralManagerStateUpdated",), [
            ("replace", "        device_mac->DidDisconnectPeripheral(nullptr);\n      }\n    }\n  }\n}\n",
             "        device_mac->DidDisconnectPeripheral(nullptr);\n      }\n    }\n  }\n"
             "  // Bay: NNCore\n  OnLowEnergyCentralManagerStateUpdated();\n}\n"),
        ], None),

        ("device/bluetooth/bluetooth_adapter_mac.h", ("PollAdapterOnDemand",), [
            ("after", '#include "base/task/single_thread_task_runner.h"', '\n#include "base/time/time.h"'),
            ("after", "  void PollAdapter();\n",
             "  // Bay: NNCore. Polls only while discovering, else on demand.\n"
             "  void PollAdapterOnDemand();\n"
             "  void OnLowEnergyCentralManagerStateUpdated() override;\n\n"
             "  bool poll_pending_ = false;\n  bool poll_dirty_ = false;\n  base::TimeTicks last_poll_completed_;\n"),
        ], None),

        ("device/bluetooth/bluetooth_adapter_mac.mm", ("g_bay_bluetooth_poll_on_demand",), [
            ("before_first", "namespace device {\n",
             "// Bay: NNCore (engine/nncore) polls the adapter only while discovering, else on demand.\n"
             "bool g_bay_bluetooth_poll_on_demand = false;\n\n"),
            ("replace", "void BluetoothAdapterMac::LazyInitialize() {\n  if (lazy_initialized_)\n    return;\n",
             """void BluetoothAdapterMac::LazyInitialize() {
  if (lazy_initialized_) {
    // Bay: NNCore. Someone uses the adapter: let them see its state.
    if (g_bay_bluetooth_poll_on_demand) {
      PollAdapterOnDemand();
    }
    return;
  }\n"""),
            ("replace", "void BluetoothAdapterMac::PollAdapter() {\n  const bool was_present = IsPresent();\n",
             "void BluetoothAdapterMac::PollAdapter() {\n  poll_pending_ = true;\n"
             "  poll_dirty_ = false;\n  const bool was_present = IsPresent();\n"),
            ("replace", """  AddPairedDevices();

  ui_task_runner_->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&BluetoothAdapterMac::PollAdapter,
                     weak_ptr_factory_.GetWeakPtr()),
      base::Milliseconds(kPollIntervalMs));\n""",
             """  AddPairedDevices();

  // Bay: NNCore
  if (g_bay_bluetooth_poll_on_demand && !IsDiscovering()) {
    poll_pending_ = false;
    last_poll_completed_ = base::TimeTicks::Now();
    if (poll_dirty_) {
      PollAdapterOnDemand();
    }
  } else {
    ui_task_runner_->PostDelayedTask(
        FROM_HERE,
        base::BindOnce(&BluetoothAdapterMac::PollAdapter,
                       weak_ptr_factory_.GetWeakPtr()),
        base::Milliseconds(kPollIntervalMs));
  }\n"""),
            ("before", "void BluetoothAdapterMac::ClassicDeviceAdded(\n", """void BluetoothAdapterMac::PollAdapterOnDemand() {
  if (poll_pending_) {
    return;
  }
  poll_pending_ = true;
  const base::TimeDelta wait = last_poll_completed_ +
                               base::Milliseconds(kPollIntervalMs) -
                               base::TimeTicks::Now();
  // PollAdapter now notifies observers synchronously. Never re-enter a
  // caller such as StartScanWithFilter before it has started discovery.
  ui_task_runner_->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&BluetoothAdapterMac::PollAdapter,
                     weak_ptr_factory_.GetWeakPtr()),
      wait.is_positive() ? wait : base::TimeDelta());
}

void BluetoothAdapterMac::OnLowEnergyCentralManagerStateUpdated() {
  if (!g_bay_bluetooth_poll_on_demand || !lazy_initialized_) {
    return;
  }
  if (poll_pending_) {
    poll_dirty_ = true;
    return;
  }
  PollAdapterOnDemand();
}\n\n"""),
        ], "hooked the Bluetooth adapter's polling"),
    ]


def apply_embedding_hooks(src: Path, check: bool = False) -> None:
    edits = {}
    for path, old, new in hooks():
        target = src / path
        source = edits[target] if target in edits else target.read_text()
        if source.count(new) == 1:
            continue
        if check or source.count(old) != 1:
            raise ValueError(f"{path}: expected one BayEngine anchor for {old.splitlines()[0]!r}")
        edits[target] = source.replace(old, new)
    for path, source in edits.items():
        path.write_text(source)


def check_layer_hooks(src: Path) -> bool:
    for path, markers, _, _ in layer_hooks():
        target = src / path
        if not target.is_file():
            return False
        text = target.read_text()
        if not all(marker in text for marker in markers):
            return False
    return True


def apply_edit(path: str, text: str, edit) -> str:
    kind = edit[0]
    if kind == "after_scope":
        _, scope, anchor, insert = edit
        at = text.index(anchor, text.index(scope)) + len(anchor)
        return text[:at] + insert + text[at:]
    _, anchor, payload = edit
    if kind in ("before", "after", "replace"):
        if text.count(anchor) != 1:
            raise ValueError(f"{path}: expected one anchor for {anchor.splitlines()[0]!r}")
        replacement = payload + anchor if kind == "before" else anchor + payload if kind == "after" else payload
        return text.replace(anchor, replacement)
    if kind in ("before_first", "after_first", "replace_first"):
        if anchor not in text:
            raise ValueError(f"{path}: missing anchor {anchor.splitlines()[0]!r}")
        replacement = payload + anchor if kind == "before_first" else anchor + payload if kind == "after_first" else payload
        return text.replace(anchor, replacement, 1)
    raise ValueError(f"{path}: unknown edit kind {kind!r}")


def apply_layer_hooks(src: Path) -> None:
    for path, markers, edits, label in layer_hooks():
        target = src / path
        text = target.read_text()
        if all(marker in text for marker in markers):
            continue
        for edit in edits:
            text = apply_edit(path, text, edit)
        target.write_text(text)
        if label:
            print(label)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("src", type=Path)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--layer", action="store_true")
    args = parser.parse_args()
    try:
        if args.layer:
            if args.check:
                if not check_layer_hooks(args.src):
                    raise SystemExit(1)
            else:
                apply_layer_hooks(args.src)
        else:
            apply_embedding_hooks(args.src, check=args.check)
    except ValueError as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
