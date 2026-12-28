// Copyright 2026 Bay authors.
// Use of this source code is governed by a BSD-style license that can be found in the LICENSE file.

#include "bay/mobile/browser/bay_https_upgrade_throttle.h"

#include <functional>
#include <map>
#include <memory>
#include <string>
#include <utility>

#include "base/functional/bind.h"
#include "base/strings/string_util.h"
#include "base/supports_user_data.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "bay/mobile/browser/bay_tab.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/navigation_throttle_registry.h"
#include "content/public/browser/web_contents.h"
#include "content/public/common/referrer.h"
#include "net/base/net_errors.h"
#include "net/base/url_util.h"
#include "ui/base/page_transition_types.h"
#include "url/url_constants.h"

namespace bay {

namespace {

// How long after an upgrade a page sending its own tab back to HTTP counts as the site refusing HTTPS.
constexpr base::TimeDelta kRedirectBackWindow = base::Seconds(5);

// How long a host that failed over HTTPS loads over HTTP before HTTPS is tried again.
constexpr base::TimeDelta kHttpOnlyFor = base::Hours(1);

const void* const kHttpOnlyKey = &kHttpOnlyKey;
const void* const kUpgradeKey = &kUpgradeKey;

// A profile's hosts that failed over HTTPS, with when: in memory only, so a private profile's end with it.
// Keyed by GURL::host(), a string_view: the comparator is transparent, so lookups take it as it is.
class HttpOnlyHosts : public base::SupportsUserData::Data {
 public:
  static HttpOnlyHosts& Of(content::NavigationHandle& navigation) {
    content::BrowserContext* context = navigation.GetWebContents()->GetBrowserContext();
    if (!context->GetUserData(kHttpOnlyKey)) {
      context->SetUserData(kHttpOnlyKey, std::make_unique<HttpOnlyHosts>());
    }
    return *static_cast<HttpOnlyHosts*>(context->GetUserData(kHttpOnlyKey));
  }

  void Add(const GURL& url) { hosts_.insert_or_assign(std::string(url.host()), base::TimeTicks::Now()); }

  bool Contains(const GURL& url) {
    std::erase_if(hosts_, [](const auto& host) { return base::TimeTicks::Now() - host.second > kHttpOnlyFor; });
    return hosts_.contains(url.host());
  }

 private:
  std::map<std::string, base::TimeTicks, std::less<>> hosts_;
};

// The last navigation in this tab that was moved from HTTP to HTTPS.
struct Upgrade : public base::SupportsUserData::Data {
  static Upgrade* Of(content::WebContents* tab) { return static_cast<Upgrade*>(tab->GetUserData(kUpgradeKey)); }

  GURL url;
  int64_t navigation_id = 0;
  base::TimeTicks at;
};

// The upgrade `navigation` is, if it's one: not a later visit to the same address.
Upgrade* UpgradeFor(content::NavigationHandle& navigation) {
  Upgrade* upgrade = Upgrade::Of(navigation.GetWebContents());
  return upgrade && upgrade->navigation_id == navigation.GetNavigationId() ? upgrade : nullptr;
}

bool IsLocal(const GURL& url) {
  if (net::IsLocalhost(url) || url.HostIsIPAddress()) {
    return true;
  }
  const std::string_view host = url.host();
  for (std::string_view suffix : {".local", ".localhost", ".test", ".internal", ".lan", ".home.arpa"}) {
    if (base::EndsWith(host, suffix)) {
      return true;
    }
  }
  return false;
}

// Whether the page this tab was just upgraded to is sending it back to HTTP by itself, which would go round forever.
bool SentBackToHttp(content::NavigationHandle& navigation) {
  const Upgrade* upgrade = Upgrade::Of(navigation.GetWebContents());
  return upgrade && navigation.IsRendererInitiated() && !navigation.HasUserGesture() &&
         navigation.GetURL().host() == upgrade->url.host() &&
         base::TimeTicks::Now() - upgrade->at < kRedirectBackWindow;
}

// The errors after which an upgraded address falls back to HTTP: the site doesn't serve HTTPS, or not properly.
bool IsHttpsFailure(int error) {
  switch (error) {
    case net::ERR_CONNECTION_REFUSED:
    case net::ERR_CONNECTION_RESET:
    case net::ERR_CONNECTION_CLOSED:
    case net::ERR_CONNECTION_TIMED_OUT:
    case net::ERR_TIMED_OUT:
    case net::ERR_ADDRESS_UNREACHABLE:
    case net::ERR_EMPTY_RESPONSE:
    case net::ERR_SSL_PROTOCOL_ERROR:
    case net::ERR_SSL_VERSION_OR_CIPHER_MISMATCH:
      return true;
    default:
      return net::IsCertificateError(error);
  }
}

GURL WithScheme(const GURL& url, std::string_view scheme) {
  GURL::Replacements replacements;
  replacements.SetSchemeStr(scheme);
  // The default port of one scheme isn't the other's.
  if (url.IntPort() == (scheme == url::kHttpsScheme ? 80 : 443)) {
    replacements.ClearPort();
  }
  return url.ReplaceComponents(replacements);
}

}  // namespace

// static
void BayHttpsUpgradeThrottle::MaybeAdd(content::NavigationThrottleRegistry& registry) {
  if (registry.GetNavigationHandle().IsInPrimaryMainFrame()) {
    registry.AddThrottle(std::make_unique<BayHttpsUpgradeThrottle>(registry));
  }
}

BayHttpsUpgradeThrottle::BayHttpsUpgradeThrottle(content::NavigationThrottleRegistry& registry)
    : content::NavigationThrottle(registry) {}

BayHttpsUpgradeThrottle::~BayHttpsUpgradeThrottle() = default;

content::NavigationThrottle::ThrottleCheckResult BayHttpsUpgradeThrottle::WillStartRequest() {
  content::NavigationHandle* navigation = navigation_handle();
  const GURL& url = navigation->GetURL();
  const bool history = navigation->GetPageTransition() & ui::PAGE_TRANSITION_FORWARD_BACK;
  HttpOnlyHosts& http_only = HttpOnlyHosts::Of(*navigation);
  if (!url.SchemeIs(url::kHttpScheme) || navigation->IsPost() || history || IsLocal(url) || http_only.Contains(url)) {
    return PROCEED;
  }
  if (SentBackToHttp(*navigation)) {
    // The site doesn't serve HTTPS properly, so keep HTTP.
    http_only.Add(url);
    return PROCEED;
  }
  return Restart(WithScheme(url, url::kHttpsScheme), /*upgrade=*/true);
}

content::NavigationThrottle::ThrottleCheckResult BayHttpsUpgradeThrottle::WillRedirectRequest() {
  const GURL& url = navigation_handle()->GetURL();
  // An upgraded page redirecting to its own HTTP address would loop; it keeps HTTP instead.
  const Upgrade* upgrade = UpgradeFor(*navigation_handle());
  if (upgrade && url.SchemeIs(url::kHttpScheme) && url.host() == upgrade->url.host()) {
    HttpOnlyHosts::Of(*navigation_handle()).Add(url);
  }
  return PROCEED;
}

content::NavigationThrottle::ThrottleCheckResult BayHttpsUpgradeThrottle::WillFailRequest() {
  // Only the address Bay itself upgraded falls back: one asked for over HTTPS, by a link or a redirect, never does.
  const GURL& url = navigation_handle()->GetURL();
  const Upgrade* upgrade = UpgradeFor(*navigation_handle());
  if (!upgrade || url != upgrade->url || !IsHttpsFailure(navigation_handle()->GetNetErrorCode())) {
    return PROCEED;
  }
  HttpOnlyHosts::Of(*navigation_handle()).Add(url);
  return Restart(WithScheme(url, url::kHttpScheme), /*upgrade=*/false);
}

const char* BayHttpsUpgradeThrottle::GetNameForLogging() {
  return "BayHttpsUpgradeThrottle";
}

content::NavigationThrottle::ThrottleCheckResult BayHttpsUpgradeThrottle::Restart(const GURL& url, bool upgrade) {
  content::NavigationHandle* navigation = navigation_handle();
  content::NavigationController::LoadURLParams params(url);
  params.transition_type = navigation->GetPageTransition();
  params.referrer = content::Referrer(navigation->GetReferrer());
  params.initiator_origin = navigation->GetInitiatorOrigin();
  params.is_renderer_initiated = navigation->IsRendererInitiated() && params.initiator_origin.has_value();
  params.has_user_gesture = navigation->HasUserGesture();
  // The tab's desktop site setting carries over (BayTab.setDesktopMode).
  BayTab* tab = BayTab::FromWebContents(navigation->GetWebContents());
  params.override_user_agent = tab && tab->desktop_mode() ? content::NavigationController::UA_OVERRIDE_TRUE
                                                          : content::NavigationController::UA_OVERRIDE_FALSE;
  // A navigation can't start another from inside its own throttle; it does once this one is cancelled.
  base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
                     [](base::WeakPtr<content::WebContents> web_contents,
                        content::NavigationController::LoadURLParams params, bool upgrade) {
                       if (!web_contents) {
                         return;
                       }
                       const GURL url = params.url;
                       base::WeakPtr<content::NavigationHandle> started =
                           web_contents->GetController().LoadURLWithParams(params);
                       if (started && upgrade) {
                         auto record = std::make_unique<Upgrade>();
                         record->url = url;
                         record->navigation_id = started->GetNavigationId();
                         record->at = base::TimeTicks::Now();
                         web_contents->SetUserData(kUpgradeKey, std::move(record));
                       }
                     },
                     navigation->GetWebContents()->GetWeakPtr(), std::move(params), upgrade));
  return CANCEL_AND_IGNORE;
}

}  // namespace bay
