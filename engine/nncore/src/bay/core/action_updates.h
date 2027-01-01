// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_ACTION_UPDATES_H_
#define BAY_CORE_ACTION_UPDATES_H_

#include <memory>
#include <vector>

#include "base/functional/callback.h"

namespace content {
class BrowserContext;
}

namespace bay {
// One listener per action dispatcher, shared by regular and private contexts.
class ActionUpdates {
 public:
  explicit ActionUpdates(base::RepeatingClosure notify);
  ~ActionUpdates();
  void Watch(content::BrowserContext* context);

 private:
  class Listener;
  base::RepeatingClosure notify_;
  std::vector<std::unique_ptr<Listener>> listeners_;
};
}  // namespace bay

#endif  // BAY_CORE_ACTION_UPDATES_H_
