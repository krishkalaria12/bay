// The browser side of NNCore's page channel (mojom/nncore.mojom): the page script sent to
// every renderer, page messages from a tab's frames, and calls into its main frame. Also the
// bay: scheme rule CEF enforced in packages/cef/ios/NNClient.mm.

#ifndef BAY_CORE_NN_PAGE_CHANNEL_H_
#define BAY_CORE_NN_PAGE_CHANNEL_H_

#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "content/public/browser/render_frame_host_receiver_set.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "content/public/browser/global_routing_id.h"
#include "mojo/public/cpp/bindings/associated_remote.h"
#include "mojo/public/cpp/bindings/pending_associated_receiver.h"
#include "url/gurl.h"
#include "bay/core/mojom/nncore.mojom.h"

namespace blink {
class AssociatedInterfaceRegistry;
}

namespace content {
class NavigationThrottleRegistry;
class RenderFrameHost;
class RenderProcessHost;
class WebContents;
}  // namespace content

namespace nncore {

// The page script: every renderer gets it at launch (before any frame); changing it
// reaches the renderers already running (their next documents).
void SetPageScript(const std::string& script);
const std::string& GetPageScript();
void SendPageScript(content::RenderProcessHost* host);

// Boosts (mojom::NNBoost), as the app sets them: every renderer gets the list at launch and
// again when it changes. `script` goes only to renderers of regular profiles, or to private
// ones too with `script_in_private`; `invert` darkens the site's pages (Chrome's forced dark
// mode, NNContentBrowserClient's web preferences).
struct Boost {
  std::string host;
  std::string user_css;
  std::string css;
  std::string script;
  bool script_in_private = false;
  bool invert = false;
};
void SetBoosts(std::vector<Boost> boosts);
void SendBoosts(content::RenderProcessHost* host);
// Whether the page `contents` shows has a Boost on that inverts it.
bool BoostInverts(content::WebContents* contents);

// From NNContentBrowserClient.
void RegisterPageChannelBinders(content::RenderFrameHost& render_frame_host,
                                blink::AssociatedInterfaceRegistry& registry);
void AddAppSchemeThrottle(content::NavigationThrottleRegistry& registry);
// bay: URLs: nothing navigates to or opens them. A page of Chrome's (chrome:,
// devtools:) asking for one, in its main frame or a new tab, is reported to the host instead
// (tab:didRequestAppURL:userGesture:), which routes it; web pages' are dropped silently.
// A fresh, bodyless GET is safe only for a committed web entry without
// pending navigation or form data. Empty means the user must choose Reload.
std::string RendererRetryURL(content::WebContents* contents);
bool IsAppURL(const GURL& url);
bool IsWebUIURL(const GURL& url);
void ReportAppURLRequest(content::WebContents* contents,
                         const GURL& url,
                         bool user_gesture);

class PageChannel : public content::WebContentsObserver,
                    public content::WebContentsUserData<PageChannel>,
                    public mojom::NNPageHost {
 public:
  ~PageChannel() override;

  static PageChannel* GetOrCreate(content::WebContents* contents);

  void Bind(content::RenderFrameHost* frame,
            mojo::PendingAssociatedReceiver<mojom::NNPageHost> receiver);

  // The main frame's page script / main world.
  void CallPage(const std::string& kind, const std::string& json);
  // A frame by its id (FrameId below).
  void CallFrame(const std::string& frame_id,
                 const std::string& kind,
                 const std::string& json);
  void Execute(const std::string& code, bool user_gesture = false);
  void ExecuteInFrame(const std::string& frame_id, const std::string& code);
  // A user-origin sheet into a frame's document while it is from `origin`
  // (mojom::NNPage::InsertUserStyle).
  void InsertUserStyle(const std::string& frame_id,
                       const std::string& css,
                       const std::string& origin);
  void Evaluate(const std::string& code,
                bool user_gesture,
                base::OnceCallback<void(const std::optional<std::string>&)> callback);

  static std::string FrameId(content::RenderFrameHost* frame);

  // Serialized EngineBoostStyle {palette, sites}: sent to the main frame now, before
  // each document commits, and on BFCache restore. The renderer selects the host tint.
  // A {pauseForRepair: bool} descriptor temporarily suppresses this tab's Boosts
  // until it leaves the site. The original palette keeps receiving live edits.
  void SetBoostStyle(const std::string& descriptor);
  bool BoostsPaused() const { return !paused_boost_host_.empty(); }

  // A missing answer means that this page cannot be repaired.
  std::optional<bool> BlockingRepair(const std::string& origin,
                                     std::optional<bool> pause);

  // mojom::NNPageHost:
  void Post(const std::string& kind, const std::string& json) override;

  // content::WebContentsObserver:
  void PrimaryPageChanged(content::Page& page) override;
  void ReadyToCommitNavigation(content::NavigationHandle* navigation) override;

 private:
  friend class content::WebContentsUserData<PageChannel>;
  explicit PageChannel(content::WebContents* contents);

  mojom::NNPage* MainPage();
  content::RenderFrameHost* FindFrame(const std::string& frame_id);

  content::RenderFrameHostReceiverSet<mojom::NNPageHost> receivers_;
  mojo::AssociatedRemote<mojom::NNPage> main_page_;
  content::GlobalRenderFrameHostId main_page_frame_;
  std::string boost_style_;
  std::string paused_boost_host_;
  bool used_blocking_repair_ = false;
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

}  // namespace nncore

#endif  // BAY_CORE_NN_PAGE_CHANNEL_H_
