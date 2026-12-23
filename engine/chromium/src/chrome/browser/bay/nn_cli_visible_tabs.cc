// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_cli_visible_tabs.h"

#include "base/functional/callback_helpers.h"
#include "base/memory/scoped_refptr.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/gfx/geometry/size.h"

namespace bay {
namespace cli_token_policy_internal {

namespace {

// The page area of a tab no window has shown yet.
constexpr gfx::Size kUnshownTabSize(1280, 800);

}  // namespace

// One tab a session keeps live.
class VisibleTabKeeper::HeldTab : public content::WebContentsObserver {
 public:
  // stay_hidden=false and stay_awake=true keep a background tab painted and
  // unthrottled without switching the user's active tab. The runner holds a
  // WeakPtr to the WebContents, so releasing after the tab closed is safe.
  explicit HeldTab(content::WebContents* contents)
      : content::WebContentsObserver(contents) {
    EnsureSize();
    capture_ = contents->IncrementCapturerCount(
        gfx::Size(), /*stay_hidden=*/false, /*stay_awake=*/true,
        /*is_activity=*/true);
  }
  HeldTab(const HeldTab&) = delete;
  HeldTab& operator=(const HeldTab&) = delete;
  ~HeldTab() override = default;

  // content::WebContentsObserver:
  void RenderFrameHostChanged(content::RenderFrameHost*,
                              content::RenderFrameHost*) override {
    EnsureSize();
  }
  void PrimaryPageChanged(content::Page&) override { EnsureSize(); }
  void PrimaryMainFrameWasResized(bool) override { EnsureSize(); }

 private:
  // A tab opened in the background has no size until a window shows it, and
  // can lose the one it has to the view of its next page. A page without a
  // size has nothing in view to click.
  void EnsureSize() {
    if (web_contents() && web_contents()->GetSize().IsEmpty()) {
      web_contents()->Resize(gfx::Rect(kUnshownTabSize));
    }
  }

  base::ScopedClosureRunner capture_;
};

VisibleTabKeeper::VisibleTabKeeper() = default;

VisibleTabKeeper::~VisibleTabKeeper() {
  ReleaseAll();
}

void VisibleTabKeeper::Hold(const std::string& session_id,
                            const std::string& target_id) {
  if (session_id.empty() || target_id.empty()) {
    return;
  }
  scoped_refptr<content::DevToolsAgentHost> host =
      content::DevToolsAgentHost::GetForId(target_id);
  if (!host) {
    return;
  }
  content::WebContents* contents = host->GetWebContents();
  if (!contents) {
    return;
  }
  holds_[session_id] = std::make_unique<HeldTab>(contents);
}

void VisibleTabKeeper::Release(const std::string& session_id) {
  holds_.erase(session_id);
}

void VisibleTabKeeper::ReleaseAll() {
  holds_.clear();
}

}  // namespace cli_token_policy_internal
}  // namespace bay
