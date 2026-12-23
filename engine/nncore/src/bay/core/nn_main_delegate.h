// NNCore's ContentMainDelegate: Chrome's, for every process (ChromeMain makes this one
// instead of ChromeMainDelegate; engine/nncore/apply.sh adds that hook). In the browser
// process it gives Chrome a content client whose main parts run Chromium's own message
// loop for the app, the way Chrome does, and tell the host when the engine is up.
//
// While CEF shares the tree, its patches move a few things out of Chrome (CEF does them
// itself): the sampling profiler, honouring --user-data-dir, the main run loop and the
// AppController that keeps the app alive with no windows. We put back what we need here.

#ifndef BAY_CORE_NN_MAIN_DELEGATE_H_
#define BAY_CORE_NN_MAIN_DELEGATE_H_

#include <optional>
#include <string>
#include <string_view>

#include "base/functional/callback.h"
#include "build/build_config.h"
#include "chrome/app/chrome_main_delegate.h"

namespace nncore {

class NNMainDelegate : public ChromeMainDelegate {
 public:
  explicit NNMainDelegate(const StartupTimestamps& timestamps);
  ~NNMainDelegate() override;

 protected:
  // ChromeMainDelegate:
  std::optional<int> BasicStartupComplete() override;
#if BUILDFLAG(IS_MAC)
  // Recheck the host profile gate after Chrome applies chrome://flags.
  std::optional<int> PostEarlyInitialization(InvokedIn invoked_in) override;
#endif
  void PreSandboxStartup() override;
#if BUILDFLAG(IS_WIN)
  void SandboxInitialized(const std::string& process_type) override;
#endif
  void CreateThreadPool(std::string_view name) override;
  content::ContentBrowserClient* CreateContentBrowserClient() override;
  content::ContentRendererClient* CreateContentRendererClient() override;
  // Chrome's strings say Bay (nn_strings.h). A CEF-added virtual: after CEF, a
  // two-line hook where ChromeMainDelegate initialises the ResourceBundle.
  ui::ResourceBundle::Delegate* GetResourceBundleDelegate() override;
};

// The browser process's lifetime, for the ObjC API.
struct EngineCallbacks {
  base::OnceClosure started;        // in the run loop, profiles and services ready
  base::OnceClosure shutting_down;  // the run loop ended
};
void SetEngineCallbacks(EngineCallbacks callbacks);
// The keep-alive that stands in for AppController's: the loop ends once it goes (nn_lifetime).
void ReleaseAppKeepAlive();

}  // namespace nncore

#endif  // BAY_CORE_NN_MAIN_DELEGATE_H_
