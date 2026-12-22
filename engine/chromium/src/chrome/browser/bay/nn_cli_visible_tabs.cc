// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_cli_visible_tabs.h"

#include "base/memory/scoped_refptr.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/web_contents.h"
#include "ui/gfx/geometry/size.h"

namespace bay {
namespace cli_token_policy_internal {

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
  // Holding a capturer count with stay_hidden=false and stay_awake=true keeps
  // background tabs painted and unthrottled without switching the user's
  // active tab. The returned ScopedClosureRunner holds a WeakPtr to the
  // WebContentsImpl, so releasing after tab close is a safe no-op.
  holds_[session_id] = contents->IncrementCapturerCount(
      gfx::Size(), /*stay_hidden=*/false, /*stay_awake=*/true,
      /*is_activity=*/true);
}

void VisibleTabKeeper::Release(const std::string& session_id) {
  holds_.erase(session_id);
}

void VisibleTabKeeper::ReleaseAll() {
  holds_.clear();
}

}  // namespace cli_token_policy_internal
}  // namespace bay
