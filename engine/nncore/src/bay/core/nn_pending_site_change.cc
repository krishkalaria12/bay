// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/nn_pending_site_change.h"

#include <utility>

#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/web_contents.h"
#include "net/base/registry_controlled_domains/registry_controlled_domain.h"
#include "url/gurl.h"

namespace nncore {

bool PendingSiteChange::Start(content::NavigationHandle* handle) {
  if (!handle->IsInPrimaryMainFrame() || handle->IsSameDocument()) {
    return false;
  }
  navigation_id_ = handle->GetNavigationId();
  return Redirect(handle);
}

bool PendingSiteChange::Redirect(content::NavigationHandle* handle) {
  // An earlier navigation may still be finishing after its replacement starts.
  if (handle->GetNavigationId() != navigation_id_) {
    return false;
  }
  const GURL& visible = handle->GetWebContents()->GetVisibleURL();
  const GURL& target = handle->GetURL();
  const bool pending =
      visible.SchemeIsHTTPOrHTTPS() && target.SchemeIsHTTPOrHTTPS() &&
      !net::registry_controlled_domains::SameDomainOrHost(
          visible, target,
          net::registry_controlled_domains::INCLUDE_PRIVATE_REGISTRIES);
  return std::exchange(pending_, pending) != pending;
}

void PendingSiteChange::Finish(content::NavigationHandle* handle) {
  if (handle->GetNavigationId() == navigation_id_) {
    pending_ = false;
  }
}

}  // namespace nncore
