// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_COMPOSITION_MASK_H_
#define CHROME_BROWSER_BAY_GPUI_COMPOSITION_MASK_H_

#include "base/memory/raw_ptr.h"
#include "chrome/browser/bay/gpui/composition_frame.h"
#include "ui/compositor/layer_delegate.h"
#include "ui/compositor/layer_observer.h"
#include "ui/compositor/layer_textured.h"
#include "ui/gfx/geometry/rect_f.h"
#include "ui/gfx/geometry/size.h"

namespace bay::gpui {

// Masks the display-space Aura container, rather than the scaled page layer,
// so independent axis scales do not stretch the scene's circular corners.
class CompositionMask final : public ui::LayerDelegate,
                              public ui::LayerObserver {
 public:
  CompositionMask();
  ~CompositionMask() override;
  void Update(ui::Layer* container,
              const PageGeometry& geometry,
              gfx::Vector2dF parent_to_container);

 private:
  void OnPaintLayer(const ui::PaintContext& context) override;
  void OnDeviceScaleFactorChanged(float old_scale, float new_scale) override;
  void LayerDestroyed(ui::Layer* layer) override;

  raw_ptr<ui::Layer> container_ = nullptr;
  ui::LayerTextured mask_;
  gfx::RectF rounded_bounds_;
  gfx::RectF visible_;
  gfx::Size mask_size_;
  float radii_[4] = {};
  bool initialized_ = false;
};

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_COMPOSITION_MASK_H_
