// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_COMPOSITION_FRAME_H_
#define CHROME_BROWSER_BAY_GPUI_COMPOSITION_FRAME_H_

#include <atomic>
#include <functional>
#include <memory>
#include <optional>
#include <vector>

#include "base/memory/raw_ref.h"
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

struct FrameParams {
  uint64_t generation;
  uint32_t pixel_width;
  uint32_t pixel_height;
  float scale_factor;

  bool operator==(const FrameParams&) const = default;
};

bool IsValidFrameParams(const FrameParams& params);

enum class ReserveStatus { kReady, kDeferred, kUnavailable };
struct ReserveResult {
  ReserveStatus status = ReserveStatus::kUnavailable;
  uint64_t token = 0;
};

// A failure after paint cannot restore GPUI's moved input/cache callbacks.
enum class ReservedSubmitResult { kAccepted, kTerminalFailure };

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
  struct State;

 public:
  class Lease {
   public:
    ~Lease();
    Lease(const Lease&) = delete;
    Lease& operator=(const Lease&) = delete;

   private:
    friend class FrameBudget;
    explicit Lease(std::shared_ptr<State> state);
    std::shared_ptr<State> state_;
  };

  // Called on the releasing thread, at most once until AcknowledgeRelease.
  // This function must only POST a weakly guarded task, never call the host.
  explicit FrameBudget(std::function<void()> post_resource_ready = {});
  // Initialization only, before any lease can escape to another sequence.
  void SetResourceReadyPoster(std::function<void()> post_resource_ready);
  FrameBudget(const FrameBudget&) = delete;
  FrameBudget& operator=(const FrameBudget&) = delete;
  std::shared_ptr<Lease> TryAcquire();
  size_t in_flight() const;
  void AcknowledgeRelease();

 private:
  std::shared_ptr<State> state_;
};

// Single-sequence reservation bookkeeping, independent of Views/Aura. Tokens
// are process-unique, nonzero and never reused, including across hosts.
class FrameReservations {
 public:
  explicit FrameReservations(FrameBudget& budget);
  FrameReservations(const FrameReservations&) = delete;
  FrameReservations& operator=(const FrameReservations&) = delete;
  ReserveResult Reserve(const FrameParams& params, uint64_t last_generation);
  std::shared_ptr<FrameBudget::Lease> Consume(uint64_t token,
                                              const FrameParams& params);
  bool Cancel(uint64_t token);
  void CancelAll();
  bool has_pending() const { return pending_.has_value(); }

 private:
  struct Pending {
    uint64_t token;
    FrameParams params;
    std::shared_ptr<FrameBudget::Lease> lease;
  };
  const raw_ref<FrameBudget> budget_;
  std::optional<Pending> pending_;
};

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_COMPOSITION_FRAME_H_
