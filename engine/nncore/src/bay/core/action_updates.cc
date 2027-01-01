// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/action_updates.h"

#include <algorithm>
#include <utility>

#include "base/scoped_observation.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/extensions/extension_action_dispatcher.h"
#include "content/public/browser/web_contents.h"

namespace bay {
using Dispatcher = extensions::ExtensionActionDispatcher;

class ActionUpdates::Listener final : public Dispatcher::Observer {
 public:
  Listener(Dispatcher* dispatcher, base::RepeatingClosure notify)
      : notify_(std::move(notify)) {
    observation_.Observe(dispatcher);
  }
  const Dispatcher* source() const { return observation_.GetSource(); }

  void OnExtensionActionUpdated(extensions::ExtensionAction*,
                                content::WebContents* contents,
                                content::BrowserContext*) override {
    // Navigation resets each action separately. Coalesce those reports, and
    // let the next tab switch pick up changes to hidden tabs.
    if (timer_.IsRunning() ||
        (contents && contents->GetVisibility() == content::Visibility::HIDDEN)) {
      return;
    }
    timer_.Start(FROM_HERE, base::Milliseconds(100), notify_);
  }

  void OnShuttingDown() override {
    timer_.Stop();
    observation_.Reset();
  }

 private:
  base::RepeatingClosure notify_;
  base::OneShotTimer timer_;
  base::ScopedObservation<Dispatcher, Dispatcher::Observer> observation_{this};
};

ActionUpdates::ActionUpdates(base::RepeatingClosure notify)
    : notify_(std::move(notify)) {}
ActionUpdates::~ActionUpdates() = default;

void ActionUpdates::Watch(content::BrowserContext* context) {
  auto* dispatcher = Dispatcher::Get(context);
  if (!dispatcher) {
    return;
  }
  std::erase_if(listeners_, [](const auto& item) { return !item->source(); });
  for (const auto& item : listeners_) {
    if (item->source() == dispatcher) {
      return;
    }
  }
  listeners_.push_back(std::make_unique<Listener>(dispatcher, notify_));
}
}  // namespace bay
