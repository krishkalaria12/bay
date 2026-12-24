// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/composition_frame.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <limits>
#include <set>
#include <utility>

namespace bay::gpui {
namespace {

// GPUI's frame lies over the page and is cut away along the card's rounded
// corners, each pixel by how much of it is inside the curve. The page fills the
// corner this many physical pixels tighter, so the frame's edge is the only one
// that blends: two along one curve would show what is behind the page.
constexpr float kCornerUnderlap = 3.5f;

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
        std::min(std::max(p.corner_radii[i] - kCornerUnderlap, 0.0f) /
                     scale_factor,
                 std::min(geometry.rounded_bounds_dip.width,
                          geometry.rounded_bounds_dip.height) /
                     2);
  }
  return geometry;
}

bool IsValidFrameParams(const FrameParams& params) {
  return params.generation && params.pixel_width && params.pixel_height &&
         params.pixel_width <= 16384 && params.pixel_height <= 16384 &&
         Positive(params.scale_factor) && params.scale_factor >= 0.25f &&
         params.scale_factor <= 16 &&
         static_cast<size_t>(params.pixel_width) * 4 <=
             kMaxFrameBytes / params.pixel_height;
}

bool IsValidFrame(const nncore_gpui_frame& frame) {
  if (frame.abi_version != NNCORE_GPUI_COMPOSITION_ABI_VERSION ||
      !IsValidFrameParams({frame.generation, frame.pixel_width,
                           frame.pixel_height, frame.scale_factor}) ||
      !frame.rgba || frame.placement_count > kMaxPlacements ||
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

struct FrameBudget::State {
  explicit State(std::function<void()> post)
      : post_resource_ready(std::move(post)) {}
  std::atomic_size_t count{0};
  std::atomic_bool notification_pending{false};
  std::function<void()> post_resource_ready;
};

FrameBudget::Lease::Lease(std::shared_ptr<State> state)
    : state_(std::move(state)) {}

FrameBudget::Lease::~Lease() {
  state_->count.fetch_sub(1);
  if (state_->post_resource_ready &&
      !state_->notification_pending.exchange(true)) {
    state_->post_resource_ready();
  }
}

FrameBudget::FrameBudget(std::function<void()> post_resource_ready)
    : state_(std::make_shared<State>(std::move(post_resource_ready))) {}

void FrameBudget::SetResourceReadyPoster(
    std::function<void()> post_resource_ready) {
  state_->post_resource_ready = std::move(post_resource_ready);
}

std::shared_ptr<FrameBudget::Lease> FrameBudget::TryAcquire() {
  size_t count = state_->count.load();
  while (count < kMaxFramesInFlight) {
    if (state_->count.compare_exchange_weak(count, count + 1)) {
      return std::shared_ptr<Lease>(new Lease(state_));
    }
  }
  return nullptr;
}

size_t FrameBudget::in_flight() const {
  return state_->count.load();
}

void FrameBudget::AcknowledgeRelease() {
  state_->notification_pending.store(false);
}

FrameReservations::FrameReservations(FrameBudget& budget) : budget_(budget) {}

ReserveResult FrameReservations::Reserve(const FrameParams& params,
                                         uint64_t last_generation) {
  if (pending_ || !IsValidFrameParams(params) ||
      params.generation <= last_generation) {
    return {};
  }
  auto lease = budget_->TryAcquire();
  if (!lease) {
    return {ReserveStatus::kDeferred, 0};
  }
  static std::atomic_uint64_t next_token{1};
  uint64_t token = next_token.load();
  do {
    // Refuse further reservations rather than wrapping to a reusable token.
    if (token == std::numeric_limits<uint64_t>::max()) {
      return {};
    }
  } while (!next_token.compare_exchange_weak(token, token + 1));
  pending_ = Pending{token, params, std::move(lease)};
  return {ReserveStatus::kReady, token};
}

std::shared_ptr<FrameBudget::Lease> FrameReservations::Consume(
    uint64_t token,
    const FrameParams& params) {
  if (!pending_ || token != pending_->token) {
    return nullptr;
  }
  auto pending = std::move(*pending_);
  pending_.reset();
  return params == pending.params ? std::move(pending.lease) : nullptr;
}

bool FrameReservations::Cancel(uint64_t token) {
  if (!pending_ || token != pending_->token) {
    return false;
  }
  CancelAll();
  return true;
}

void FrameReservations::CancelAll() {
  pending_.reset();
}

}  // namespace bay::gpui
