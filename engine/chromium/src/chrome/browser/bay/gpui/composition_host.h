// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_COMPOSITION_HOST_H_
#define CHROME_BROWSER_BAY_GPUI_COMPOSITION_HOST_H_

#include <map>
#include <memory>
#include <optional>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/scoped_refptr.h"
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
namespace viz {
class RasterContextProvider;
}

namespace bay::gpui {

// UI-thread-only. Mount in an attached, dedicated Views widget; the parent must
// use local DIP coordinates aligned with the GPUI frame. The parent
// may outlive this host; parent destruction also safely detaches the host.
// The existing compositor root, widget and all WebContents remain host-owned.
class CompositionHost final : public views::ViewObserver {
 public:
  // The browser remains authoritative and must detach a returned page from
  // any previous host before this host first mounts it. Lookup stays in native
  // browser code; it must not call GPUI or destroy/reenter this host.
  using PageLookup = base::RepeatingCallback<content::WebContents*(uint64_t)>;
  // Must describe the last accepted generation. Rejected submissions must
  // not replace the consumer's logical hit-test scene.
  using HitTest = base::RepeatingCallback<std::optional<uint64_t>(gfx::PointF)>;
  // Queued and revalidated against the current mount, contents and native
  // focus.
  using Focused = base::RepeatingCallback<void(uint64_t)>;

  CompositionHost(views::View* parent,
                  PageLookup page_lookup,
                  HitTest hit_test,
                  Focused focused);
  ~CompositionHost() override;
  CompositionHost(const CompositionHost&) = delete;
  CompositionHost& operator=(const CompositionHost&) = delete;

  // Reserve BEFORE any GPUI paint/cache replay. Ready grants exactly one
  // matching submit; Deferred means capacity will produce a queued wakeup.
  // Unavailable requires adapter teardown, not a resource-ready retry loop.
  // No input or nested run loop may reenter GPUI between reserve and submit.
  // Cancel an abandoned paint. Bounds changes also cancel the token.
  // Install a frame-ready callback first; an unwired host is Unavailable.
  ReserveResult ReserveFrame(const FrameParams& params);
  // Synchronous copy and upload. Complete placements and GPUI texture commit
  // together in one UI task. When Chrome composites in software (no usable
  // GPU), the frame is drawn as a bitmap instead of a GPU texture.
  // Accepted means the compositor layer accepted the resource, not that the
  // frame was presented or acknowledged by vsync.
  ReservedSubmitResult SubmitReservedFrame(uint64_t token,
                                           const nncore_gpui_frame& frame);
  bool CancelReservation(uint64_t token);
  // UI-sequence, coalesced, never synchronous from release/submit/cancel.
  // Adapter schedules pending dirty/next-frame work without consuming it here.
  void SetFrameReadyCallback(base::RepeatingClosure callback);

  bool FocusPage(uint64_t id);
  // Rebinds any mounted WebView when Chrome swaps a tab's WebContents in place.
  bool ReplacePage(content::WebContents* old_contents,
                   content::WebContents* new_contents);
  uint64_t SetLoadingPill(uint64_t view,
                          uint64_t lease,
                          const nncore_gpui_loading_pill* style);
  // Explicit ownership handoff, before another host mounts the WebContents.
  bool DetachPage(uint64_t id);
  uint64_t generation() const { return generation_; }

  // Used by the installed Aura targeters. Chromium capture/touch locks are
  // resolved by the root targeter before this ordinary hit-test path.
  bool ShouldTargetPage(uint64_t id, gfx::PointF point_in_parent_dip) const;

 private:
  struct Page;
  class LoadingPill;
  class SoftwareFrame;
  bool HostAvailable() const;
  void SetPageContents(uint64_t id, Page& page, content::WebContents* contents);
  // Applies the page's mask, loading pill and opacity. Its layer starts
  // without them whenever its contents change.
  void UpdatePageLayer(uint64_t id, Page& page);
  void OnFrameReady();
  void OnPageFocused(uint64_t id,
                     base::WeakPtr<Page> mount,
                     base::WeakPtr<content::WebContents> contents);
  SubmitResult SubmitWithLease(
      const nncore_gpui_frame& frame,
      scoped_refptr<viz::RasterContextProvider> provider,
      std::shared_ptr<FrameBudget::Lease> lease);
  void Detach();
  void SyncTextureVisibility();
  bool TargetPage(uint64_t id,
                  aura::Window* window,
                  const ui::LocatedEvent& event) const;
  void OnViewHierarchyWillBeDeleted(views::View* observed_view) override;
  void OnViewRemovedFromWidget(views::View* observed_view) override;
  void OnViewBoundsChanged(views::View* observed_view) override;
  void OnViewVisibilityChanged(views::View* observed_view,
                               views::View* starting_view,
                               bool visible) override;

  raw_ptr<views::View> parent_;
  PageLookup page_lookup_;
  HitTest hit_test_;
  Focused focused_;
  std::map<uint64_t, std::unique_ptr<Page>> pages_;
  uint64_t next_pill_ = 0;
  std::map<uint64_t, std::unique_ptr<LoadingPill>> pills_;
  std::unique_ptr<ui::LayerWithExternalTexture> texture_;
  std::unique_ptr<SoftwareFrame> software_;
  bool software_active_ = false;
  FrameBudget budget_;
  FrameReservations reservations_{budget_};
  scoped_refptr<viz::RasterContextProvider> reserved_provider_;
  base::RepeatingClosure frame_ready_;
  uint64_t submitting_generation_ = 0;
  uint64_t generation_ = 0;
  SEQUENCE_CHECKER(sequence_checker_);
  base::WeakPtrFactory<CompositionHost> weak_factory_{this};
};

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_COMPOSITION_HOST_H_
