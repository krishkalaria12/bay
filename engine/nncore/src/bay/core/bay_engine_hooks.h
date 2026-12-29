// BayEngine hooks called by Chromium's macOS browser and UI.
#ifndef BAY_CORE_BAY_ENGINE_HOOKS_H_
#define BAY_CORE_BAY_ENGINE_HOOKS_H_

#include <memory>
#include <string>

#include "base/functional/callback_forward.h"
#include "base/memory/weak_ptr.h"
#include "extensions/browser/extension_install_prompt_client.h"

class BrowserUiController;
class BrowserWebContentsDelegate;
class BrowserWindow;
class BrowserWindowInterface;
class DesktopBrowserWindowCapabilities;
class ExclusiveAccessManager;
class Profile;
class UnloadController;
namespace chrome {
class BrowserCommandController;
}
namespace content {
class RenderFrameHost;
class WebContents;
}
namespace extensions {
class InstallPromptData;
}
namespace media_router {
class MediaRouterUI;
}
namespace nncore {
class WindowHost;
}
namespace permissions {
class ChooserController;
}
namespace web_app {
class AppBrowserController;
}

namespace bay_engine {

class BrowserDelegate {
 public:
  static std::unique_ptr<BrowserDelegate> Create(
      base::WeakPtr<nncore::WindowHost> host);
  virtual ~BrowserDelegate() = default;
  virtual bool is_ours() const = 0;
  virtual bool KeepsWindowWithoutTabs() const = 0;
  virtual bool AllowsDockedDevTools() const = 0;
  virtual void DevToolsDockChanged(content::WebContents* inspected,
                                   content::WebContents* devtools) = 0;
};

std::unique_ptr<BrowserWebContentsDelegate> CreateWebContentsDelegate(
    BrowserWindowInterface* browser,
    ExclusiveAccessManager& exclusive_access_manager,
    chrome::BrowserCommandController& command_controller,
    UnloadController& unload_controller,
    web_app::AppBrowserController* app_browser_controller,
    BrowserWindow& window,
    DesktopBrowserWindowCapabilities& capabilities,
    BrowserUiController& browser_ui_controller);

bool IsHiddenFromExtensions(const BrowserWindowInterface* browser);
bool HandleDeviceChooser(content::RenderFrameHost* owner,
                         std::unique_ptr<permissions::ChooserController>* controller,
                         base::OnceClosure* close_closure);
bool WantsCastDialog(content::WebContents* initiator);
bool HandleCastDialog(content::WebContents* initiator,
                      media_router::MediaRouterUI* ui);
bool HandleExtensionSidePanel(BrowserWindowInterface* browser,
                              content::WebContents* contents,
                              const std::string& extension_id,
                              bool open);
bool HandlePasswordBubble(content::WebContents* contents);
bool HandleExtensionInstallPrompt(
    Profile* profile,
    content::WebContents* parent,
    const extensions::InstallPromptData& prompt,
    extensions::ExtensionInstallPromptClient::DoneCallback* done_callback);

}  // namespace bay_engine

#endif  // BAY_CORE_BAY_ENGINE_HOOKS_H_
