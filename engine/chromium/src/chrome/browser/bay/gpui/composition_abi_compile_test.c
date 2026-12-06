// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/public/nncore_gpui_composition.h"

_Static_assert(NNCORE_GPUI_COMPOSITION_ABI_VERSION == 1u, "ABI version");
_Static_assert(sizeof(nncore_gpui_rect) == 16, "physical pixel rect");
_Static_assert(sizeof(nncore_gpui_placement) == 88, "placement ABI");
_Static_assert(offsetof(nncore_gpui_placement, bounds) == 16,
               "placement bounds");
_Static_assert(offsetof(nncore_gpui_placement, corner_radii) == 72,
               "placement corners");
_Static_assert(sizeof(((nncore_gpui_frame*)0)->generation) == 8,
               "generation width");
#if UINTPTR_MAX == UINT64_MAX
_Static_assert(sizeof(nncore_gpui_frame) == 72, "64-bit frame ABI");
_Static_assert(offsetof(nncore_gpui_frame, rgba) == 40, "64-bit pixel pointer");
_Static_assert(offsetof(nncore_gpui_frame, placements) == 56,
               "64-bit placement pointer");
#endif
