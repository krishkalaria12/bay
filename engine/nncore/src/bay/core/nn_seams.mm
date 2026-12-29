// BayEngine routes hosted UI to the app and leaves ordinary windows to Chrome.

#include "bay/core/bay_engine_hooks.h"

#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "content/public/browser/web_contents.h"
#include "bay/core/nn_browser.h"
#include "bay/core/nn_device_chooser.h"
#include "bay/core/nn_cast_dialog.h"
#include "components/tabs/public/tab_interface.h"

namespace bay_engine {

// static
std::unique_ptr<BrowserDelegate> BrowserDelegate::Create(
    base::WeakPtr<nncore::WindowHost> host) {
  return std::make_unique<nncore::NNBrowserDelegate>(host);
}

std::unique_ptr<BrowserWebContentsDelegate>
CreateWebContentsDelegate(
    BrowserWindowInterface* browser,
    ExclusiveAccessManager& exclusive_access_manager,
    chrome::BrowserCommandController& command_controller,
    UnloadController& unload_controller,
    web_app::AppBrowserController* app_browser_controller,
    BrowserWindow& window,
    DesktopBrowserWindowCapabilities& capabilities,
    BrowserUiController& browser_ui_controller) {
  nncore::NNBrowserDelegate* delegate = nncore::DelegateFor(browser);
  if (delegate && delegate->is_ours()) {
    return std::make_unique<nncore::NNWebContentsDelegate>(
        browser, exclusive_access_manager, command_controller,
        unload_controller, app_browser_controller, window, capabilities,
        browser_ui_controller,
        delegate->host() ? delegate->host()->GetWeakPtr()
                         : base::WeakPtr<nncore::WindowHost>());
  }
  return std::make_unique<BrowserWebContentsDelegate>(
      browser, exclusive_access_manager, command_controller, unload_controller,
      app_browser_controller, window, capabilities, browser_ui_controller);
}

bool HandleDeviceChooser(content::RenderFrameHost* owner,
                         std::unique_ptr<permissions::ChooserController>* c,
                         base::OnceClosure* close_closure) {
  return nncore::HandleDeviceChooser(owner, c, close_closure);
}

bool WantsCastDialog(content::WebContents* initiator) {
  return nncore::WantsCastDialog(initiator);
}

bool HandleCastDialog(content::WebContents* initiator,
                      media_router::MediaRouterUI* ui) {
  return nncore::HandleCastDialog(initiator, ui);
}

bool HandleExtensionSidePanel(BrowserWindowInterface* browser_window,
                              content::WebContents* web_contents,
                              const std::string& extension_id,
                              bool open) {
  // An extension opening (chrome.sidePanel.open) or closing its side panel: the host's
  // tabs show it in their own panel.
  content::WebContents* contents = web_contents;
  if (!contents && browser_window && browser_window->GetActiveTabInterface()) {
    contents = browser_window->GetActiveTabInterface()->GetContents();
  }
  BrowserWindowInterface* browser =
      contents ? GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents)
               : browser_window;
  if (!contents || !nncore::WindowHost::ForBrowser(browser)) {
    return false;
  }
  return nncore::HostExtensionSidePanel(contents, extension_id, open);
}

bool IsHiddenFromExtensions(const BrowserWindowInterface* browser) {
  // The host's own hidden pages (the content blocker's extension page, standalone views):
  // never an extension's window, its current one, or where its tabs.create lands.
  nncore::WindowHost* host = nncore::WindowHost::ForBrowser(browser);
  return host && host->internal();
}

bool HandlePasswordBubble(content::WebContents* web_contents) {
  // Chrome's bubble anchors to its toolbar's key icon; the host shows its own prompt.
  BrowserWindowInterface* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(web_contents);
  nncore::NNBrowserDelegate* delegate = nncore::DelegateFor(browser);
  if (!delegate || !delegate->host()) {
    return false;
  }
  return delegate->host()->OfferPasswordSave(web_contents);
}

bool HandleExtensionInstallPrompt(
    Profile* profile,
    content::WebContents* parent,
    const extensions::InstallPromptData& prompt,
    extensions::ExtensionInstallPromptClient::DoneCallback* done_callback) {
  // Chrome's "Add <extension>?" (the Web Store, an extension asking for more permissions):
  // the host asks with its own UI when it wants to.
  return nncore::HostExtensionInstallPrompt(profile, parent, prompt, done_callback);
}

}  // namespace bay_engine
