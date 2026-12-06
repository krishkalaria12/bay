// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/composition_mask.h"

#include <algorithm>

#include "cc/paint/paint_canvas.h"
#include "cc/paint/paint_flags.h"
#include "third_party/skia/include/core/SkColor.h"
#include "third_party/skia/include/core/SkPath.h"
#include "third_party/skia/include/core/SkRRect.h"
#include "ui/compositor/paint_recorder.h"
#include "ui/gfx/geometry/skia_conversions.h"

namespace bay::gpui {

CompositionMask::CompositionMask() {
  mask_.set_delegate(this);
  mask_.SetFillsBoundsOpaquely(false);
}

CompositionMask::~CompositionMask() {
  if (container_) {
    container_->SetMaskLayer(nullptr);
    container_->RemoveObserver(this);
  }
}

void CompositionMask::Update(ui::Layer* container,
                             const PageGeometry& geometry,
                             gfx::Vector2dF parent_to_container) {
  if (container_ != container) {
    if (container_) {
      container_->SetMaskLayer(nullptr);
      container_->RemoveObserver(this);
    }
    container_ = container;
    container_->AddObserver(this);
    container_->SetMaskLayer(&mask_);
  }
  const auto& bounds = geometry.rounded_bounds_dip;
  rounded_bounds_ = gfx::RectF(bounds.x, bounds.y, bounds.width, bounds.height);
  rounded_bounds_.Offset(parent_to_container);
  const auto& visible = geometry.visible_dip;
  visible_ = gfx::RectF(visible.x, visible.y, visible.width, visible.height);
  visible_.Offset(parent_to_container);
  std::copy_n(geometry.corner_radii_dip, 4, radii_);
  mask_.SetBounds(gfx::Rect(container_->size()));
  mask_.SchedulePaint(gfx::Rect(mask_.size()));
}

void CompositionMask::OnPaintLayer(const ui::PaintContext& context) {
  ui::PaintRecorder recorder(context, mask_.size());
  recorder.canvas()->sk_canvas()->clipRect(gfx::RectFToSkRect(visible_));
  const SkVector radii[] = {{radii_[0], radii_[0]},
                            {radii_[1], radii_[1]},
                            {radii_[2], radii_[2]},
                            {radii_[3], radii_[3]}};
  cc::PaintFlags flags;
  flags.setAntiAlias(true);
  flags.setColor(SK_ColorWHITE);
  recorder.canvas()->DrawPath(SkPath::RRect(SkRRect::MakeRectRadii(
                                  gfx::RectFToSkRect(rounded_bounds_), radii)),
                              flags);
}

void CompositionMask::OnDeviceScaleFactorChanged(float old_scale,
                                                 float new_scale) {
  mask_.SchedulePaint(gfx::Rect(mask_.size()));
}

void CompositionMask::LayerDestroyed(ui::Layer* layer) {
  container_ = nullptr;
}

}  // namespace bay::gpui
