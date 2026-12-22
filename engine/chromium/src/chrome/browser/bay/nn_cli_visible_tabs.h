// Copyright 2026 Bay. Apache-2.0.

#ifndef CHROME_BROWSER_BAY_NN_CLI_VISIBLE_TABS_H_
#define CHROME_BROWSER_BAY_NN_CLI_VISIBLE_TABS_H_

#include <map>
#include <string>

#include "base/functional/callback_helpers.h"

namespace bay {
namespace cli_token_policy_internal {

// Keeps background tabs attached to a CLI DevTools session live and visible
// (unthrottled timers, real window geometry, document.visibilityState ==
// "visible") by holding a WebContents capturer count for the lifetime of each
// attached flat session. Releasing a session or closing the CLI connection
// immediately drops the capturer count so normal background throttling resumes.
class VisibleTabKeeper {
 public:
  VisibleTabKeeper();
  VisibleTabKeeper(const VisibleTabKeeper&) = delete;
  VisibleTabKeeper& operator=(const VisibleTabKeeper&) = delete;
  ~VisibleTabKeeper();

  // Increments the capturer count on the target's WebContents (if it is a web
  // page) for the duration of `session_id`.
  void Hold(const std::string& session_id, const std::string& target_id);

  // Releases the capturer hold for `session_id`, if any.
  void Release(const std::string& session_id);

  // Releases every held capturer (called on connection close).
  void ReleaseAll();

 private:
  std::map<std::string, base::ScopedClosureRunner> holds_;
};

}  // namespace cli_token_policy_internal
}  // namespace bay

#endif  // CHROME_BROWSER_BAY_NN_CLI_VISIBLE_TABS_H_
