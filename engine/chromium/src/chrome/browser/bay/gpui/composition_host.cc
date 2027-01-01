// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/composition_host.h"

#include <algorithm>
#include <cmath>
#include <optional>
#include <set>
#include <utility>
#include <vector>

#include "base/auto_reset.h"
#include "base/check.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/bay/gpui/composition_mask.h"
#include "chrome/browser/bay/gpui/composition_resource.h"
#include "components/viz/common/gpu/raster_context_provider.h"
#include "content/public/browser/context_factory.h"
#include "content/public/browser/web_contents.h"
#include "ui/aura/window.h"
#include "ui/aura/window_targeter.h"
#include "ui/compositor/compositor.h"
#include "ui/compositor/layer.h"
#include "ui/compositor/layer_animation_element.h"
#include "ui/compositor/layer_animation_sequence.h"
#include "ui/compositor/layer_animator.h"
#include "ui/compositor/layer_delegate.h"
#include "ui/compositor/layer_not_drawn.h"
#include "ui/compositor/layer_solid_color.h"
#include "ui/compositor/layer_with_external_texture.h"
#include "ui/compositor/paint_recorder.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "third_party/skia/include/core/SkPixmap.h"
#include "ui/events/event.h"
#include "ui/gfx/canvas.h"
#include "ui/gfx/image/image_skia.h"
#include "ui/gfx/geometry/rect_conversions.h"
#include "ui/gfx/geometry/rect_f.h"
#include "ui/gfx/geometry/size_conversions.h"
#include "ui/views/controls/native/native_view_host.h"
#include "ui/views/controls/webview/webview.h"
#include "ui/views/view.h"
#include "ui/views/view_targeter.h"
#include "ui/views/view_targeter_delegate.h"
#include "ui/views/widget/widget.h"

namespace bay::gpui {
namespace {

gfx::RectF ToRectF(const nncore_gpui_rect& rect) {
  return {rect.x, rect.y, rect.width, rect.height};
}

class PageTargeter final : public aura::WindowTargeter {
 public:
  using Test =
      base::RepeatingCallback<bool(aura::Window*, const ui::LocatedEvent&)>;
  explicit PageTargeter(Test test) : test_(std::move(test)) {}

  bool SubtreeShouldBeExploredForEvent(aura::Window* window,
                                       const ui::LocatedEvent& event) override {
    // The native page subtree keeps Chromium's ordinary event delivery,
    // capture, touch lock, focus, IME and drag behavior. Only the initial
    // uncaptured hit is gated by GPUI's logical native-view hit test.
    return aura::WindowTargeter::SubtreeShouldBeExploredForEvent(window,
                                                                 event) &&
           test_.Run(window, event);
  }

 private:
  Test test_;
};

class PageViewTargeterDelegate final : public views::ViewTargeterDelegate {
 public:
  explicit PageViewTargeterDelegate(
      base::RepeatingCallback<bool(gfx::PointF)> test)
      : test_(std::move(test)) {}

  bool DoesIntersectRect(const views::View* target,
                         const gfx::Rect& rect) const override {
    gfx::Point point = rect.CenterPoint();
    views::View::ConvertPointToTarget(target, target->parent(), &point);
    return views::ViewTargeterDelegate::DoesIntersectRect(target, rect) &&
           test_.Run(gfx::PointF(point));
  }

 private:
  base::RepeatingCallback<bool(gfx::PointF)> test_;
};

}  // namespace

// The frame as a painted bitmap, for software compositing: Chrome's texture
// layer takes only GPU resources, and without a GPU there is no context to
// upload one with. Chrome rasterizes this layer in either mode.
class CompositionHost::SoftwareFrame final : public ui::LayerDelegate {
 public:
  SoftwareFrame() : layer_(ui::Layer::Create(ui::LAYER_TEXTURED)) {
    layer_->set_delegate(this);
    layer_->SetFillsBoundsOpaquely(false);
    layer_->SetVisible(false);
  }
  ~SoftwareFrame() override { layer_->set_delegate(nullptr); }

  // Copies the frame's premultiplied RGBA rows into the platform's N32 order,
  // the only one ImageSkia takes (BGRA on Linux and Windows). Null when they
  // can't be held.
  static std::optional<gfx::ImageSkia> Image(const OwnedFrame& frame) {
    const SkImageInfo rgba =
        SkImageInfo::Make(frame.pixel_width, frame.pixel_height,
                          kRGBA_8888_SkColorType, kPremul_SkAlphaType);
    CHECK_EQ(rgba.computeMinByteSize(), frame.rgba.size());
    SkBitmap bitmap;
    if (!bitmap.tryAllocPixels(rgba.makeColorType(kN32_SkColorType)) ||
        !bitmap.writePixels(
            SkPixmap(rgba, frame.rgba.data(), rgba.minRowBytes()))) {
      return std::nullopt;
    }
    bitmap.setImmutable();
    return gfx::ImageSkia::CreateFromBitmap(bitmap, frame.scale_factor);
  }

  ui::Layer* layer() { return layer_.get(); }

  void Show(gfx::ImageSkia image, const gfx::Rect& bounds) {
    image_ = std::move(image);
    if (layer_->bounds() != bounds) {
      layer_->SetBounds(bounds);
    }
    layer_->SchedulePaint(gfx::Rect(bounds.size()));
  }

  void Clear() { image_ = gfx::ImageSkia(); }

  // ui::LayerDelegate:
  void OnPaintLayer(const ui::PaintContext& context) override {
    ui::PaintRecorder recorder(context, layer_->size());
    if (!image_.isNull()) {
      recorder.canvas()->DrawImageInt(image_, 0, 0);
    }
  }
  void OnDeviceScaleFactorChanged(float old_device_scale_factor,
                                  float new_device_scale_factor) override {}

 private:
  std::unique_ptr<ui::Layer> layer_;
  gfx::ImageSkia image_;
};

// Only the solid layer changes bounds. Its parent supplies the page-relative
// origin and sub-DIP units so the end caps stay circular at fractional scales.
class CompositionHost::LoadingPill {
 public:
  LoadingPill(uint64_t lease, const nncore_gpui_loading_pill& style)
      : lease_(lease) {
    anchor_.Add(&bar_);
    bar_.SetColor({style.rgba[0], style.rgba[1], style.rgba[2], style.rgba[3]});
    const int height = std::lround(style.height * kUnits);
    bar_.SetRoundedCornerRadius(gfx::RoundedCornersF(height / 2.f));
    auto bounds = [height](double width) {
      const int half = std::lround(width * kUnits / 2);
      return gfx::Rect(-half, height, half * 2, height);
    };
    bar_.SetBounds(bounds(style.widths[0]));
    auto pulse = std::make_unique<ui::LayerAnimationSequence>();
    const auto turn = base::Milliseconds(style.duration_ms);
    constexpr size_t steps = std::size(style.widths) - 1;
    for (size_t i = 1; i <= steps; ++i) {
      auto step = ui::LayerAnimationElement::CreateBoundsElement(
          bounds(style.widths[i]), turn * i / steps - turn * (i - 1) / steps);
      // Chromium can disable animations independently of GPUI.
      if (step->duration().is_zero())
        return;
      pulse->AddElement(std::move(step));
    }
    pulse->set_is_repeating(true);
    bar_.GetAnimator()->StartAnimation(pulse.release());
  }

  uint64_t lease() const { return lease_; }

  void Detach() {
    if (auto* container = anchor_.parent())
      container->Remove(&anchor_);
  }

  void Place(ui::Layer* container,
             const PageGeometry& geometry,
             gfx::Vector2dF offset) {
    if (anchor_.parent() != container)
      container->Add(&anchor_);
    container->StackAtTop(&anchor_);
    const auto& page = geometry.display_dip;
    gfx::Transform transform;
    transform.Translate(page.x + offset.x() + page.width / 2,
                        page.y + offset.y());
    transform.Scale(page.width / geometry.layout_width_dip / kUnits,
                    page.height / geometry.layout_height_dip / kUnits);
    if (anchor_.transform() != transform)
      anchor_.SetTransform(transform);
  }

 private:
  static constexpr int kUnits = 64;
  const uint64_t lease_;
  ui::LayerNotDrawn anchor_;
  ui::LayerSolidColor bar_;
};

struct CompositionHost::Page {
  raw_ptr<views::WebView> view = nullptr;
  // Only compared for identity, never dereferenced. The native container may
  // destroy its targeter during hierarchy changes before the next frame.
  raw_ptr<PageTargeter, DisableDanglingPtrDetection> targeter = nullptr;
  base::CallbackListSubscription focused;
  CompositionMask mask;
  gfx::Rect last_bounds;
  gfx::Size last_layout_size;
  // Where the last frame put the page, and its parent's offset from there.
  std::optional<PageGeometry> geometry;
  gfx::Vector2dF parent_offset;
  bool visible = false;
  base::WeakPtrFactory<Page> weak_factory{this};
};

CompositionHost::CompositionHost(views::View* parent,
                                 PageLookup page_lookup,
                                 HitTest hit_test,
                                 Focused focused)
    : parent_(parent),
      page_lookup_(std::move(page_lookup)),
      hit_test_(std::move(hit_test)),
      focused_(std::move(focused)),
      texture_(std::make_unique<ui::LayerWithExternalTexture>()),
      software_(std::make_unique<SoftwareFrame>()) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  CHECK(parent_);
  CHECK(page_lookup_);
  CHECK(hit_test_);
  CHECK(parent_->GetWidget());
  CHECK(parent_->GetWidget()->GetNativeView());
  parent_->AddObserver(this);
  auto ready = base::BindRepeating(&CompositionHost::OnFrameReady,
                                   weak_factory_.GetWeakPtr());
  budget_.SetResourceReadyPoster(
      [runner = base::SequencedTaskRunner::GetCurrentDefault(), ready] {
        runner->PostTask(FROM_HERE, ready);
      });
  texture_->SetFillsBoundsOpaquely(false);
  parent_->GetWidget()->GetNativeView()->layer()->Add(texture_.get());
  texture_->SetVisible(false);
  parent_->GetWidget()->GetNativeView()->layer()->Add(software_->layer());
}

CompositionHost::~CompositionHost() {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  Detach();
}

void CompositionHost::Detach() {
  weak_factory_.InvalidateWeakPtrs();
  pills_.clear();
  frame_ready_.Reset();
  reservations_.CancelAll();
  reserved_provider_.reset();
  texture_->ClearTexture();
  texture_->SetVisible(false);
  if (texture_->parent()) {
    texture_->parent()->Remove(texture_.get());
  }
  software_->Clear();
  software_->layer()->SetVisible(false);
  if (software_->layer()->parent()) {
    software_->layer()->parent()->Remove(software_->layer());
  }
  if (!parent_) {
    return;
  }
  for (auto& [id, page] : pages_) {
    page->focused = {};
    page->view->SetWebContents(nullptr);
    auto removed = parent_->RemoveChildViewT(page->view.get());
    page->view = nullptr;
  }
  pages_.clear();
  parent_->RemoveObserver(this);
  parent_ = nullptr;
}

void CompositionHost::OnViewHierarchyWillBeDeleted(views::View* observed_view) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (observed_view == parent_) {
    // This notification precedes child destruction; OnViewIsDeleting does not.
    Detach();
  }
}

void CompositionHost::OnViewRemovedFromWidget(views::View* observed_view) {
  if (observed_view == parent_) {
    Detach();
  }
}

void CompositionHost::OnViewBoundsChanged(views::View* observed_view) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (observed_view == parent_) {
    reservations_.CancelAll();
    reserved_provider_.reset();
  }
}

void CompositionHost::SyncTextureVisibility() {
  bool visible = parent_ && generation_;
  // Widget visibility is inherited from the native layer parent. Only mirror
  // the Views ancestors here, including when the widget is currently hidden.
  for (auto* view = parent_.get(); view; view = view->parent()) {
    visible = visible && view->GetVisible();
  }
  texture_->SetVisible(visible && !software_active_);
  software_->layer()->SetVisible(visible && software_active_);
}

void CompositionHost::OnViewVisibilityChanged(views::View* observed_view,
                                              views::View* starting_view,
                                              bool visible) {
  SyncTextureVisibility();
}

bool CompositionHost::HostAvailable() const {
  return parent_ && parent_->GetWidget() && !parent_->GetWidget()->IsClosed() &&
         parent_->GetWidget()->GetNativeView() &&
         parent_->GetWidget()->GetCompositor();
}

ReserveResult CompositionHost::ReserveFrame(const FrameParams& params) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (submitting_generation_ || !frame_ready_ || !HostAvailable() ||
      !IsValidFrameParams(params)) {
    return {};
  }
  auto* factory = content::GetContextFactory();
  if (!factory) {
    return {};
  }
  // Null once Chrome composites in software; the frame is then a bitmap.
  auto provider = factory->SharedMainThreadRasterContextProvider();
  if (provider && !CanUploadFrame(params, provider.get())) {
    return {};
  }
  auto result = reservations_.Reserve(params, generation_);
  if (result.status == ReserveStatus::kReady) {
    reserved_provider_ = std::move(provider);
  }
  return result;
}

bool CompositionHost::CancelReservation(uint64_t token) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (!reservations_.Cancel(token)) {
    return false;
  }
  reserved_provider_.reset();
  return true;
}

void CompositionHost::SetFrameReadyCallback(base::RepeatingClosure callback) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (parent_) {
    frame_ready_ = std::move(callback);
  }
}

void CompositionHost::OnFrameReady() {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  budget_.AcknowledgeRelease();
  if (parent_ && frame_ready_) {
    // Copy first: the callback may destroy this host.
    auto callback = frame_ready_;
    callback.Run();
  }
}

ReservedSubmitResult CompositionHost::SubmitReservedFrame(
    uint64_t token,
    const nncore_gpui_frame& frame) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  auto lease =
      reservations_.Consume(token, {frame.generation, frame.pixel_width,
                                    frame.pixel_height, frame.scale_factor});
  auto provider = std::move(reserved_provider_);
  if (!submitting_generation_ && lease && HostAvailable() &&
      IsValidFrame(frame) && frame.generation > generation_ &&
      SubmitWithLease(frame, std::move(provider), std::move(lease)) ==
          SubmitResult::kAccepted) {
    return ReservedSubmitResult::kAccepted;
  }
  // GPUI already moved cache/input state during paint. Continuing with its
  // previous frame is unsafe. The adapter must stop input and close/detach.
  Detach();
  return ReservedSubmitResult::kTerminalFailure;
}

SubmitResult CompositionHost::SubmitWithLease(
    const nncore_gpui_frame& frame,
    scoped_refptr<viz::RasterContextProvider> provider,
    std::shared_ptr<FrameBudget::Lease> lease) {
  base::AutoReset<uint64_t> submitting(&submitting_generation_,
                                       frame.generation);
  OwnedFrame owned = CopyFrame(frame);
  struct PlannedPage {
    uint64_t id;
    raw_ptr<content::WebContents> contents;
    PageGeometry geometry;
  };
  std::vector<PlannedPage> planned;
  std::set<content::WebContents*> used_contents;
  for (const auto& placement : owned.placements) {
    auto geometry = ComputePageGeometry(placement, owned.scale_factor);
    if (!geometry || gfx::ToRoundedSize(gfx::SizeF(geometry->layout_width_dip,
                                                   geometry->layout_height_dip))
                         .IsEmpty()) {
      continue;
    }
    auto* contents = page_lookup_.Run(placement.id);
    if (!contents || contents->IsBeingDestroyed() ||
        !contents->GetNativeView() ||
        !used_contents.insert(contents).second) {
      // Chrome can close a page before GPUI hears of it. Draw the frame
      // without it: rejecting the frame would take the whole window.
      continue;
    }
    planned.push_back({placement.id, contents, *geometry});
  }
  // No provider: Chrome composites in software, so draw a bitmap.
  const bool software = !provider;
  std::optional<UploadedFrame> uploaded;
  std::optional<gfx::ImageSkia> software_image;
  if (software) {
    software_image = SoftwareFrame::Image(owned);
    if (!software_image) {
      return SubmitResult::kContextUnavailable;
    }
  } else {
    uploaded = UploadFrame(owned, std::move(provider), std::move(lease));
    if (!uploaded) {
      return SubmitResult::kContextUnavailable;
    }
  }

  // Validation and texture allocation precede mutation. The UI thread cannot
  // commit a layer tree midway through this synchronous generation update.
  std::set<uint64_t> visible;
  for (const auto& plan : planned) {
    visible.insert(plan.id);
  }
  for (auto it = pages_.begin(); it != pages_.end();) {
    if (!visible.contains(it->first)) {
      auto& page = it->second;
      page->focused = {};
      SetPageContents(it->first, *page, nullptr);
      auto removed = parent_->RemoveChildViewT(page->view.get());
      page->view = nullptr;
      it = pages_.erase(it);
    } else {
      ++it;
    }
  }
  // Detach all changed mappings before attaching any of them. This also
  // handles swapping two IDs without one WebView detaching the other's page.
  for (const auto& plan : planned) {
    auto existing = pages_.find(plan.id);
    if (existing != pages_.end() &&
        existing->second->view->web_contents() != plan.contents) {
      SetPageContents(plan.id, *existing->second, nullptr);
    }
  }
  gfx::Point parent_origin;
  views::View::ConvertPointToWidget(parent_, &parent_origin);
  size_t index = 0;
  for (const auto& plan : planned) {
    auto& page = pages_[plan.id];
    const bool is_new = !page;
    if (is_new) {
      page = std::make_unique<Page>();
      auto test = base::BindRepeating(
          [](base::WeakPtr<CompositionHost> host, uint64_t id,
             gfx::PointF point) {
            return host && host->ShouldTargetPage(id, point);
          },
          weak_factory_.GetWeakPtr(), plan.id);
      auto view = std::make_unique<views::WebView>();
      view->SetEventTargeter(std::make_unique<views::ViewTargeter>(
          std::make_unique<PageViewTargeterDelegate>(std::move(test))));
      view->SetVisible(false);
      page->view = parent_->AddChildView(std::move(view));
      page->focused =
          page->view->AddWebContentsFocusedCallback(base::BindRepeating(
              [](base::WeakPtr<CompositionHost> host, base::WeakPtr<Page> mount,
                 uint64_t id, views::WebView* source) {
                if (host && mount && host->focused_ && source->web_contents()) {
                  base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
                      FROM_HERE,
                      base::BindOnce(&CompositionHost::OnPageFocused, host, id,
                                     mount,
                                     source->web_contents()->GetWeakPtr()));
                }
              },
              weak_factory_.GetWeakPtr(), page->weak_factory.GetWeakPtr(),
              plan.id));
    }
    bool layout_dirty = is_new;
    if (page->view->web_contents() != plan.contents) {
      // SetWebContents observes destruction and never takes ownership.
      SetPageContents(plan.id, *page, plan.contents);
      layout_dirty = true;
    }
    const auto& geometry = plan.geometry;
    const gfx::Rect target_bounds =
        gfx::ToEnclosingRect(ToRectF(geometry.display_dip));
    if (layout_dirty || page->last_bounds != target_bounds) {
      page->view->SetBoundsRect(target_bounds);
      page->last_bounds = target_bounds;
      layout_dirty = true;
    }
    const gfx::Size target_layout_size = gfx::ToRoundedSize(
        gfx::SizeF(geometry.layout_width_dip, geometry.layout_height_dip));
    if (layout_dirty || page->last_layout_size != target_layout_size) {
      page->view->holder()->SetNativeViewSize(target_layout_size);
      page->last_layout_size = target_layout_size;
      layout_dirty = true;
    }
    if (!page->visible) {
      page->view->SetVisible(true);
      page->visible = true;
      layout_dirty = true;
    }
    if (layout_dirty) {
      // Flush native bounds, transforms and clips in this generation, rather
      // than letting an asynchronous Views layout show the old page geometry.
      page->view->DeprecatedLayoutImmediately();
    }
    auto* container = page->view->holder()->GetNativeViewContainer();
    // A new page and its Aura window can both start without a targeter.
    // Install ours on the first frame and whenever Aura replaces it.
    if (container &&
        (!page->targeter || container->targeter() != page->targeter)) {
      auto targeter = std::make_unique<PageTargeter>(base::BindRepeating(
          [](base::WeakPtr<CompositionHost> host, uint64_t id,
             aura::Window* window, const ui::LocatedEvent& event) {
            return host && host->TargetPage(id, window, event);
          },
          weak_factory_.GetWeakPtr(), plan.id));
      page->targeter = targeter.get();
      container->SetEventTargeter(std::move(targeter));
    }
    if (parent_->GetIndexOf(page->view) != index) {
      parent_->ReorderChildView(page->view, index);
    }
    index++;
    if (container && container->parent()) {
      page->geometry = geometry;
      page->parent_offset =
          gfx::Vector2dF(parent_origin.x() - container->bounds().x(),
                         parent_origin.y() - container->bounds().y());
      UpdatePageLayer(plan.id, *page);
    }
  }
  const gfx::Size dip_size =
      gfx::ToCeiledSize(gfx::SizeF(owned.pixel_width / owned.scale_factor,
                                   owned.pixel_height / owned.scale_factor));
  const gfx::Rect texture_bounds(parent_origin, dip_size);
  ui::Layer* frame_layer = nullptr;
  if (software) {
    texture_->ClearTexture();
    software_->Show(*std::move(software_image), texture_bounds);
    // The layer holds its own copy, so the budget slot is free at once.
    lease.reset();
    frame_layer = software_->layer();
  } else {
    software_->Clear();
    if (texture_->bounds() != texture_bounds) {
      texture_->SetBounds(texture_bounds);
    }
    texture_->SetTransferableResource(uploaded->resource,
                                      std::move(uploaded->release), dip_size);
    // Replacing a texture at the same size does not invalidate Chromium's
    // layer.
    texture_->SchedulePaint(gfx::Rect(dip_size));
    frame_layer = texture_.get();
  }
  software_active_ = software;
  auto* root_layer = parent_->GetWidget()->GetNativeView()->layer();
  if (root_layer->children().empty() ||
      root_layer->children().back() != frame_layer) {
    root_layer->StackAtTop(frame_layer);
  }
  generation_ = owned.generation;
  SyncTextureVisibility();
  return SubmitResult::kAccepted;
}

bool CompositionHost::ShouldTargetPage(uint64_t id,
                                       gfx::PointF point_in_parent_dip) const {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  auto it = pages_.find(id);
  if (!parent_ || submitting_generation_ || reservations_.has_pending() ||
      it == pages_.end() || !it->second->view->GetVisible() ||
      !it->second->view->web_contents()) {
    return false;
  }
  // Alpha is deliberately absent. GPUI's logical hit test decides which
  // native view receives input even under a translucent visual overlay.
  return hit_test_.Run(point_in_parent_dip) == std::optional<uint64_t>(id);
}

bool CompositionHost::TargetPage(uint64_t id,
                                 aura::Window* window,
                                 const ui::LocatedEvent& event) const {
  if (!parent_ || !parent_->GetWidget() || !window->parent()) {
    return false;
  }
  gfx::PointF point = event.location_f();
  aura::Window::ConvertPointToTarget(
      window->parent(), parent_->GetWidget()->GetNativeView(), &point);
  gfx::Point origin;
  views::View::ConvertPointToWidget(parent_, &origin);
  point.Offset(-origin.x(), -origin.y());
  return ShouldTargetPage(id, point);
}

uint64_t CompositionHost::SetLoadingPill(
    uint64_t view,
    uint64_t lease,
    const nncore_gpui_loading_pill* style) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (!style) {
    auto it = pills_.find(view);
    if (it != pills_.end() && it->second->lease() == lease)
      pills_.erase(it);
    return 0;
  }
  if (!parent_ || lease || !style->duration_ms ||
      !(style->height >= 1 && style->height <= 64) ||
      !std::ranges::all_of(style->widths, [style](double width) {
        return width >= style->height && width <= 1024;
      }) ||
      !std::ranges::all_of(style->rgba,
                           [](float c) { return c >= 0 && c <= 1; })) {
    return 0;
  }
  // The page may first appear in the frame currently being laid out.
  pills_[view] = std::make_unique<LoadingPill>(++next_pill_, *style);
  return next_pill_;
}

void CompositionHost::SetPageContents(uint64_t id,
                                      Page& page,
                                      content::WebContents* contents) {
  // The holder drops its layer along with its contents, and Views then moves
  // the layers left inside it to the window. Take the pill out first.
  if (auto it = pills_.find(id); it != pills_.end())
    it->second->Detach();
  page.view->SetWebContents(contents);
}

void CompositionHost::UpdatePageLayer(uint64_t id, Page& page) {
  // Chromium 159 scales the native window inside the holder's layer. Keep the
  // mask and pill in display coordinates so their corners stay circular.
  auto* layer = page.view->holder()->layer();
  if (!layer || !page.geometry)
    return;
  page.mask.Update(layer, *page.geometry, page.parent_offset);
  // Inside the masked page, above WebContents and below both GPUI layers.
  if (auto it = pills_.find(id); it != pills_.end())
    it->second->Place(layer, *page.geometry, page.parent_offset);
  if (layer->opacity() != page.geometry->opacity)
    layer->SetOpacity(page.geometry->opacity);
}

bool CompositionHost::DetachPage(uint64_t id) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  pills_.erase(id);
  auto it = pages_.find(id);
  if (it == pages_.end())
    return false;
  reservations_.CancelAll();
  reserved_provider_.reset();
  auto& page = it->second;
  page->focused = {};
  page->view->SetWebContents(nullptr);
  auto removed = parent_ ? parent_->RemoveChildViewT(page->view.get()) : nullptr;
  page->view = nullptr;
  pages_.erase(it);
  return true;
}

bool CompositionHost::FocusPage(uint64_t id) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  auto it = pages_.find(id);
  if (!parent_ || submitting_generation_ || reservations_.has_pending() ||
      it == pages_.end() || !it->second->view->web_contents()) {
    return false;
  }
  it->second->view->RequestFocus();
  return true;
}

bool CompositionHost::ReplacePage(content::WebContents* old_contents,
                                  content::WebContents* new_contents) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  if (!HostAvailable() || !old_contents || !new_contents) {
    return false;
  }
  bool replaced = false;
  for (auto& [id, page] : pages_) {
    if (page->view->web_contents() != old_contents) {
      continue;
    }
    SetPageContents(id, *page, new_contents);
    page->view->DeprecatedLayoutImmediately();
    // GPUI may have nothing to repaint, so don't wait for its next frame.
    UpdatePageLayer(id, *page);
    replaced = true;
  }
  return replaced;
}

void CompositionHost::OnPageFocused(
    uint64_t id,
    base::WeakPtr<Page> mount,
    base::WeakPtr<content::WebContents> contents) {
  DCHECK_CALLED_ON_VALID_SEQUENCE(sequence_checker_);
  auto page = pages_.find(id);
  if (HostAvailable() && !submitting_generation_ &&
      !reservations_.has_pending() && mount && contents &&
      !contents->IsBeingDestroyed() && page != pages_.end() &&
      page->second.get() == mount.get() && page->second->view->HasFocus() &&
      page->second->view->web_contents() == contents.get() &&
      page_lookup_.Run(id) == contents.get() && focused_) {
    auto callback = focused_;
    callback.Run(id);
  }
}

}  // namespace bay::gpui
