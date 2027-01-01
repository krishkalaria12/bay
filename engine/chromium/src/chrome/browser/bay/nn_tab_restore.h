// Copyright 2027 Bay. Apache-2.0.
//
// Closed tabs for the hosts that reopen them in C++ (desktop/tab_broker). The
// Mac's host goes through the nn_tab_restore_* calls, which use the same.

#ifndef CHROME_BROWSER_BAY_NN_TAB_RESTORE_H_
#define CHROME_BROWSER_BAY_NN_TAB_RESTORE_H_

#include <optional>
#include <string>
#include <vector>

#include "base/functional/callback_forward.h"
#include "components/sessions/core/serialized_navigation_entry.h"

class Profile;

namespace content {
class WebContents;
}

namespace bay {

// A closed tab's back and forward list, and where in it the tab was.
struct ClosedTab {
  ClosedTab();
  ClosedTab(ClosedTab&&);
  ClosedTab& operator=(ClosedTab&&);
  ~ClosedTab();

  std::vector<sessions::SerializedNavigationEntry> navigations;
  int selected = 0;
};

// Names an open tab by the app's id for it, in what Chrome saves of it from now
// on. Call it when the app takes the tab: Chrome can record a closing tab
// before the app hears of the close.
void NameTab(content::WebContents* contents, const std::string& key);

// Runs |then| once Chrome has the profile's closed tabs, the last session's
// too: at once when it does, or when it keeps none (a private profile).
void WhenClosedTabsLoaded(Profile* profile, base::OnceClosure then);

// The newest closed tab named |key|, if Chrome still has one. A tab closed on
// its own leaves Chrome's list; one closed with its window or group stays
// (removing it would remove the whole window).
std::optional<ClosedTab> TakeClosedTab(Profile* profile,
                                       const std::string& key);

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_NN_TAB_RESTORE_H_
