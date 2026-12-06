// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_COMPOSITION_FRAME_H_
#define CHROME_BROWSER_BAY_GPUI_COMPOSITION_FRAME_H_

#include <atomic>
#include <memory>
#include <optional>
#include <vector>

#include "bay/core/public/nncore_gpui_composition.h"

namespace bay::gpui {

inline constexpr size_t kMaxFrameBytes = 64 * 1024 * 1024;
inline constexpr size_t kMaxPlacements = 256;
inline constexpr size_t kMaxFramesInFlight = 3;

enum class SubmitResult {
  kAccepted,
  kInvalidFrame,
  kStaleGeneration,
  kBackpressure,
  kContextUnavailable,
  kHostUnavailable,
  kPageUnavailable,
};

struct PageGeometry {
  nncore_gpui_rect display_dip;
  nncore_gpui_rect rounded_bounds_dip;
  nncore_gpui_rect visible_dip;
  float layout_width_dip;
  float layout_height_dip;
  float opacity;
  float corner_radii_dip[4];
};

// No Chromium dependencies, so validation and Mac placement parity can be
// exercised on a machine without a Windows/Linux Chromium build.
std::optional<PageGeometry> ComputePageGeometry(
    const nncore_gpui_placement& placement,
    float scale_factor);
bool IsValidFrame(const nncore_gpui_frame& frame);

struct OwnedFrame {
  uint64_t generation;
  uint32_t pixel_width;
  uint32_t pixel_height;
  float scale_factor;
  std::vector<uint8_t> rgba;
  std::vector<nncore_gpui_placement> placements;
};

// Requires IsValidFrame. Removes row padding and copies caller memory.
OwnedFrame CopyFrame(const nncore_gpui_frame& frame);

// Each lease survives its host if Viz still holds the texture. Release the
// lease only after the returned Viz sync token signals, not on replacement.
class FrameBudget {
 public:
  class Lease {
   public:
    explicit Lease(std::shared_ptr<std::atomic_size_t> count);
    ~Lease();
    Lease(const Lease&) = delete;
    Lease& operator=(const Lease&) = delete;

   private:
    std::shared_ptr<std::atomic_size_t> count_;
  };

  FrameBudget();
  std::shared_ptr<Lease> TryAcquire();
  size_t in_flight() const;

 private:
  std::shared_ptr<std::atomic_size_t> count_;
};

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_COMPOSITION_FRAME_H_
