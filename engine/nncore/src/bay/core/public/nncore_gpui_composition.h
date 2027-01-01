// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_PUBLIC_NNCORE_GPUI_COMPOSITION_H_
#define BAY_CORE_PUBLIC_NNCORE_GPUI_COMPOSITION_H_

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define NNCORE_GPUI_COMPOSITION_ABI_VERSION 1u

typedef struct nncore_gpui_rect {
  float x;
  float y;
  float width;
  float height;
} nncore_gpui_rect;

// One complete scene.attached_native_views() placement, never an erase
// fragment. All geometry is top-left GPUI physical pixels (ScaledPixels). The
// host divides by frame.scale_factor exactly once to obtain Chromium DIP.
typedef struct nncore_gpui_placement {
  uint64_t id;
  uint64_t order;
  nncore_gpui_rect bounds;
  nncore_gpui_rect content_mask;
  float layout_width;
  float layout_height;
  float scale;
  float axis_scale_x;
  float axis_scale_y;
  float opacity;
  // Upper left, upper right, lower right, lower left, already scaled like
  // PaintNativeView.corner_radii. These stay in display space under axis scale.
  float corner_radii[4];
} nncore_gpui_placement;

// One pulse, including both endpoints. Sizes in DIP already include the
// interface scale. The compositor supplies the monitor scale.
typedef struct nncore_gpui_loading_pill {
  float rgba[4];
  float height;
  uint32_t duration_ms;
  double widths[73];
} nncore_gpui_loading_pill;

typedef struct nncore_gpui_frame {
  uint32_t abi_version;
  // Strictly increasing, nonzero, per CompositionHost. A rejected submission
  // does not consume its generation or change the last accepted scene.
  uint64_t generation;
  uint32_t pixel_width;
  uint32_t pixel_height;
  size_t stride_bytes;
  float scale_factor;
  // Caller-borrowed RGBA8, premultiplied alpha, top-left origin, sRGB.
  // Submission copies pixels and placements before returning. The renderer
  // must already have erased native-view openings to transparent RGBA zero.
  const uint8_t* rgba;
  size_t rgba_bytes;
  const nncore_gpui_placement* placements;
  size_t placement_count;
} nncore_gpui_frame;

// Returns 1 and writes out_id for a native page, or 0 for GPUI. ID zero is
// valid. Coordinates are logical DIP (GPUI Point<Pixels>), independent of
// visual alpha.
typedef int (*nncore_gpui_hit_test_fn)(void* context,
                                       float x_dip,
                                       float y_dip,
                                       uint64_t* out_id);
typedef void (*nncore_gpui_focused_fn)(void* context, uint64_t id);

#ifdef __cplusplus
}  // extern "C"
#endif

#endif  // BAY_CORE_PUBLIC_NNCORE_GPUI_COMPOSITION_H_
