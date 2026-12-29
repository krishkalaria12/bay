// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_NN_PENDING_SITE_CHANGE_H_
#define BAY_CORE_NN_PENDING_SITE_CHANGE_H_

#include <cstdint>

namespace content {
class NavigationHandle;
}

namespace nncore {

// Chromium can keep the old page's URL visible until commit. Tell the tab
// strip when its site icon no longer fits, without exposing the pending URL.
class PendingSiteChange {
 public:
  // Start and Redirect return true when the host needs to report a change.
  bool Start(content::NavigationHandle* handle);
  bool Redirect(content::NavigationHandle* handle);
  void Finish(content::NavigationHandle* handle);
  bool pending() const { return pending_; }

 private:
  int64_t navigation_id_ = 0;
  bool pending_ = false;
};

}  // namespace nncore

#endif  // BAY_CORE_NN_PENDING_SITE_CHANGE_H_
