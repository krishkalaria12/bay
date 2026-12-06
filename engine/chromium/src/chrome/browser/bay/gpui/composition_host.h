// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_COMPOSITION_HOST_H_
#define CHROME_BROWSER_BAY_GPUI_COMPOSITION_HOST_H_

#include <map>
#include <memory>
#include <optional>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/sequence_checker.h"
#include "chrome/browser/bay/gpui/composition_frame.h"
#include "ui/gfx/geometry/point_f.h"
#include "ui/views/view_observer.h"

namespace content {
class WebContents;
}
namespace aura {
class Window;
}
namespace ui {
class LayerWithExternalTexture;
class LocatedEvent;
}  // namespace ui
namespace views {
class View;
}

namespace bay::gpui {

// UI-thread-only. Mount in an attached, dedicated Views widget; the parent must
// use local DIP coordinates aligned with the GPUI frame. The parent
// may outlive this host; parent destruction also safely detaches the host.
// The existing compositor root, widget and all WebContents remain host-owned.
class CompositionHost final : public views::ViewObserver {
 public:
  // The browser remains authoritative and must detach a returned page from
  // any previous host before this host first mounts it.
  using PageLookup = base::RepeatingCallback<content::WebContents*(uint64_t)>;
  // Must describe the last accepted generation. Rejected submissions must
  // not replace the consumer's logical hit-test scene.
  using HitTest = base::RepeatingCallback<std::optional<uint64_t>(gfx::PointF)>;
  using Focused = base::RepeatingCallback<void(uint64_t)>;

  CompositionHost(views::View* parent,
                  PageLookup page_lookup,
                  HitTest hit_test,
                  Focused focused);
  ~CompositionHost() override;
  CompositionHost(const CompositionHost&) = delete;
  CompositionHost& operator=(const CompositionHost&) = delete;

  // Synchronous copy and upload. Complete placements and GPUI texture commit
  // together in one UI task. Callbacks must not destroy/reenter this host.
  // Backpressure leaves the last accepted scene intact. Retry with a fresh
  // complete frame once Chromium has released an older resource.
  SubmitResult SubmitFrame(const nncore_gpui_frame& frame);
  bool FocusPage(uint64_t id);
  uint64_t generation() const { return generation_; }

  // Used by the installed Aura targeters. Chromium capture/touch locks are
  // resolved by the root targeter before this ordinary hit-test path.
  bool ShouldTargetPage(uint64_t id, gfx::PointF point_in_parent_dip) const;

 private:
  struct Page;
  void Detach();
  void SyncTextureVisibility();
  bool TargetPage(uint64_t id,
                  aura::Window* window,
                  const ui::LocatedEvent& event) const;
  void OnViewHierarchyWillBeDeleted(views::View* observed_view) override;
  void OnViewRemovedFromWidget(views::View* observed_view) override;
  void OnViewVisibilityChanged(views::View* observed_view,
                               views::View* starting_view,
                               bool visible) override;

  raw_ptr<views::View> parent_;
  PageLookup page_lookup_;
  HitTest hit_test_;
  Focused focused_;
  std::map<uint64_t, std::unique_ptr<Page>> pages_;
  std::unique_ptr<ui::LayerWithExternalTexture> texture_;
  FrameBudget budget_;
  uint64_t generation_ = 0;
  SEQUENCE_CHECKER(sequence_checker_);
  base::WeakPtrFactory<CompositionHost> weak_factory_{this};
};

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_COMPOSITION_HOST_H_
