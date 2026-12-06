// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/composition_frame.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <set>
#include <utility>

namespace bay::gpui {
namespace {

bool Positive(float value) {
  return std::isfinite(value) && value > 0 && value <= 1000000;
}

bool ValidRect(const nncore_gpui_rect& rect) {
  return std::isfinite(rect.x) && std::abs(rect.x) <= 1000000 &&
         std::isfinite(rect.y) && std::abs(rect.y) <= 1000000 &&
         std::isfinite(rect.width) && rect.width >= 0 &&
         rect.width <= 1000000 && std::isfinite(rect.height) &&
         rect.height >= 0 && rect.height <= 1000000;
}

bool ValidPlacement(const nncore_gpui_placement& placement) {
  if (!ValidRect(placement.bounds) || !ValidRect(placement.content_mask) ||
      !Positive(placement.layout_width) || !Positive(placement.layout_height) ||
      !Positive(placement.scale) || !Positive(placement.axis_scale_x) ||
      !Positive(placement.axis_scale_y) || !std::isfinite(placement.opacity)) {
    return false;
  }
  for (float radius : placement.corner_radii) {
    if (!std::isfinite(radius) || radius < 0 || radius > 1000000) {
      return false;
    }
  }
  return true;
}

}  // namespace

std::optional<PageGeometry> ComputePageGeometry(const nncore_gpui_placement& p,
                                                float scale_factor) {
  if (!Positive(scale_factor) || !ValidPlacement(p)) {
    return std::nullopt;
  }
  const float left = std::max(p.bounds.x, p.content_mask.x);
  const float top = std::max(p.bounds.y, p.content_mask.y);
  const float right = std::min(p.bounds.x + p.bounds.width,
                               p.content_mask.x + p.content_mask.width);
  const float bottom = std::min(p.bounds.y + p.bounds.height,
                                p.content_mask.y + p.content_mask.height);
  if (right <= left || bottom <= top) {
    return std::nullopt;
  }

  const float sx = p.scale * p.axis_scale_x;
  const float sy = p.scale * p.axis_scale_y;
  if (!Positive(sx) || !Positive(sy)) {
    return std::nullopt;
  }
  // Match macOS: preserve layout size, center it inside painted bounds, and
  // transform the subtree rather than reflowing it at every animation step.
  const bool transformed =
      p.scale != 1 || p.axis_scale_x != 1 || p.axis_scale_y != 1;
  const float layout_width = transformed ? p.layout_width : p.bounds.width;
  const float layout_height = transformed ? p.layout_height : p.bounds.height;
  const float width = layout_width * sx;
  const float height = layout_height * sy;
  const float x = p.bounds.x + (p.bounds.width - width) / 2;
  const float y = p.bounds.y + (p.bounds.height - height) / 2;
  PageGeometry geometry{
      {x / scale_factor, y / scale_factor, width / scale_factor,
       height / scale_factor},
      {p.bounds.x / scale_factor, p.bounds.y / scale_factor,
       p.bounds.width / scale_factor, p.bounds.height / scale_factor},
      {left / scale_factor, top / scale_factor, (right - left) / scale_factor,
       (bottom - top) / scale_factor},
      layout_width / scale_factor,
      layout_height / scale_factor,
      std::clamp(p.opacity, 0.0f, 1.0f),
      {}};
  if (!ValidRect(geometry.display_dip) || !ValidRect(geometry.visible_dip) ||
      !ValidRect(geometry.rounded_bounds_dip) ||
      !Positive(geometry.display_dip.width) ||
      !Positive(geometry.display_dip.height) ||
      !Positive(geometry.layout_width_dip) ||
      !Positive(geometry.layout_height_dip)) {
    return std::nullopt;
  }
  for (size_t i = 0; i < 4; ++i) {
    geometry.corner_radii_dip[i] =
        std::min(p.corner_radii[i] / scale_factor,
                 std::min(geometry.rounded_bounds_dip.width,
                          geometry.rounded_bounds_dip.height) /
                     2);
  }
  return geometry;
}

bool IsValidFrame(const nncore_gpui_frame& frame) {
  if (frame.abi_version != NNCORE_GPUI_COMPOSITION_ABI_VERSION ||
      !frame.generation || !frame.pixel_width || !frame.pixel_height ||
      frame.pixel_width > 16384 || frame.pixel_height > 16384 ||
      !Positive(frame.scale_factor) || frame.scale_factor < 0.25f ||
      frame.scale_factor > 16 || !frame.rgba ||
      frame.placement_count > kMaxPlacements ||
      (frame.placement_count && !frame.placements)) {
    return false;
  }
  const size_t row_bytes = static_cast<size_t>(frame.pixel_width) * 4;
  if (frame.stride_bytes < row_bytes ||
      frame.stride_bytes > kMaxFrameBytes / frame.pixel_height ||
      frame.rgba_bytes < frame.stride_bytes * frame.pixel_height) {
    return false;
  }
  std::set<uint64_t> ids;
  for (size_t i = 0; i < frame.placement_count; ++i) {
    const auto& p = frame.placements[i];
    if (!ValidPlacement(p) || !ids.insert(p.id).second) {
      return false;
    }
    // Empty clips are legal and hide the page. Reject unusable transforms
    // before committing any part of the generation.
    const bool visible =
        std::max(p.bounds.x, p.content_mask.x) <
            std::min(p.bounds.x + p.bounds.width,
                     p.content_mask.x + p.content_mask.width) &&
        std::max(p.bounds.y, p.content_mask.y) <
            std::min(p.bounds.y + p.bounds.height,
                     p.content_mask.y + p.content_mask.height);
    if (visible && !ComputePageGeometry(p, frame.scale_factor)) {
      return false;
    }
  }
  return true;
}

OwnedFrame CopyFrame(const nncore_gpui_frame& frame) {
  OwnedFrame owned{frame.generation,
                   frame.pixel_width,
                   frame.pixel_height,
                   frame.scale_factor,
                   {},
                   {}};
  const size_t row_bytes = static_cast<size_t>(frame.pixel_width) * 4;
  owned.rgba.resize(row_bytes * frame.pixel_height);
  for (size_t row = 0; row < frame.pixel_height; ++row) {
    std::memcpy(owned.rgba.data() + row * row_bytes,
                frame.rgba + row * frame.stride_bytes, row_bytes);
  }
  if (frame.placement_count) {
    owned.placements.assign(frame.placements,
                            frame.placements + frame.placement_count);
  }
  std::stable_sort(
      owned.placements.begin(), owned.placements.end(),
      [](const auto& a, const auto& b) { return a.order < b.order; });
  return owned;
}

FrameBudget::Lease::Lease(std::shared_ptr<std::atomic_size_t> count)
    : count_(std::move(count)) {}

FrameBudget::Lease::~Lease() {
  count_->fetch_sub(1);
}

FrameBudget::FrameBudget() : count_(std::make_shared<std::atomic_size_t>(0)) {}

std::shared_ptr<FrameBudget::Lease> FrameBudget::TryAcquire() {
  size_t count = count_->load();
  while (count < kMaxFramesInFlight) {
    if (count_->compare_exchange_weak(count, count + 1)) {
      return std::make_shared<Lease>(count_);
    }
  }
  return nullptr;
}

size_t FrameBudget::in_flight() const {
  return count_->load();
}

}  // namespace bay::gpui
