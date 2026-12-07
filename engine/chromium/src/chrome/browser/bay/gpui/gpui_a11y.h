// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_GPUI_A11Y_H_
#define CHROME_BROWSER_BAY_GPUI_GPUI_A11Y_H_

#include <cstdint>
#include <map>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "ui/accessibility/platform/ax_mode_observer.h"
#include "ui/accessibility/platform/ax_platform.h"

namespace views {
class View;
}

namespace bay::gpui {
class GpuiVirtualView;

// Synchronizes compact JSON snapshots of GPUI's AccessKit tree onto a Views
// AXVirtualView subtree owned by InputView, exposing GPUI controls natively to
// Windows UIA and Linux AT-SPI, and forwards assistive-tech actions back to
// GPUI asynchronously. UI-thread only.
class GpuiA11y final : public ui::AXModeObserver {
 public:
  using ActionCallback =
      base::RepeatingCallback<void(uint64_t, const std::string&)>;

  GpuiA11y(views::View* owner,
           ActionCallback on_action,
           base::RepeatingClosure on_active);
  ~GpuiA11y() override;
  GpuiA11y(const GpuiA11y&) = delete;
  GpuiA11y& operator=(const GpuiA11y&) = delete;

  static bool IsPlatformActive();

  void ApplyTreeJson(const std::string& tree_json);
  void Clear();
  void Detach();

 private:
  void OnAXModeAdded(ui::AXMode mode) override;

  raw_ptr<views::View> owner_ = nullptr;
  ActionCallback on_action_;
  base::RepeatingClosure on_active_;
  std::string last_tree_json_;
  // Non-owning references into `owner_->GetViewAccessibility()` virtual tree.
  // Always cleared BEFORE calling `RemoveAllVirtualChildViews()`.
  std::map<uint64_t, raw_ptr<GpuiVirtualView>> nodes_;
  std::map<uint64_t, std::vector<uint64_t>> children_by_node_;
  base::ScopedObservation<ui::AXPlatform, ui::AXModeObserver>
      ax_mode_observation_{this};
  base::WeakPtrFactory<GpuiA11y> weak_factory_{this};
};
}  // namespace bay::gpui

#endif  // CHROME_BROWSER_BAY_GPUI_GPUI_A11Y_H_
