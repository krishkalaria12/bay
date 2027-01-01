// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_adaptive_dark.h"

#include <memory>
#include <string>
#include <vector>

#include "base/containers/flat_set.h"
#include "base/no_destructor.h"
#include "base/values.h"
#include "chrome/browser/bay/nn_adaptive_dark_policy.h"
#include "content/public/browser/render_view_host.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/render_widget_host_iterator.h"
#include "content/public/browser/web_contents.h"
#include "third_party/blink/public/common/web_preferences/web_preferences.h"
#include "url/gurl.h"

// Defined by chromium-adaptive-dark-web-content.patch in
// chrome_content_browser_client.cc: whether a page is darkened.
extern bool (*g_bay_adaptive_dark_web_content)(content::WebContents* contents);

namespace bay {
namespace {

adaptive_dark::Policy& CurrentPolicy() {
  static base::NoDestructor<adaptive_dark::Policy> policy;
  return *policy;
}

// The page's address: the committed one, else the one on its way.
const GURL& PageUrl(content::WebContents* contents) {
  const GURL& committed = contents->GetLastCommittedURL();
  return committed.is_valid() ? committed : contents->GetVisibleURL();
}

bool AdaptsWebContents(content::WebContents* contents) {
  if (!contents) {
    return false;
  }
  const GURL& url = PageUrl(contents);
  return adaptive_dark::Adapts(CurrentPolicy(), url.scheme(), url.host());
}

// The call's policy, with at most kMaxSites hosts.
adaptive_dark::Policy PolicyFrom(const calls::AdaptiveDarkSet& args) {
  adaptive_dark::Policy policy;
  policy.dark = args.dark;
  policy.everywhere = args.everywhere;
  for (const auto& [host, dark] : args.sites) {
    if (adaptive_dark::TakesSite(policy, host)) {
      policy.sites.emplace(host, dark);
    }
  }
  return policy;
}

// Every page with a renderer: tabs, Little Bay, peeks and private windows
// alike. A page without one reads the policy when it starts.
std::vector<content::WebContents*> LivePages() {
  base::flat_set<content::WebContents*> seen;
  std::vector<content::WebContents*> pages;
  std::unique_ptr<content::RenderWidgetHostIterator> widgets =
      content::RenderWidgetHost::GetRenderWidgetHosts();
  while (content::RenderWidgetHost* widget = widgets->GetNextHost()) {
    content::RenderViewHost* view = content::RenderViewHost::From(widget);
    content::WebContents* contents =
        view ? content::WebContents::FromRenderViewHost(view) : nullptr;
    if (contents && seen.insert(contents).second) {
      pages.push_back(contents);
    }
  }
  return pages;
}

}  // namespace
}  // namespace bay

NN_ENGINE_SERVICE(nn_adaptive_dark_set, AdaptiveDarkSet) {
  bay::CurrentPolicy() = bay::PolicyFrom(*call);
  g_bay_adaptive_dark_web_content = &bay::AdaptsWebContents;
  // Only the pages whose answer changed get their preferences again.
  bay::calls::AdaptiveDarkApplied answer;
  for (content::WebContents* contents : bay::LivePages()) {
    const bool adapts = bay::AdaptsWebContents(contents);
    answer.adapted += adapts ? 1 : 0;
    if (contents->GetOrCreateWebPreferences().force_dark_mode_enabled !=
        adapts) {
      contents->OnWebPreferencesChanged();
      ++answer.changed;
    }
  }
  answer.sites = static_cast<int>(bay::CurrentPolicy().sites.size());
  call.TakeReply().Send(std::move(answer));
}
