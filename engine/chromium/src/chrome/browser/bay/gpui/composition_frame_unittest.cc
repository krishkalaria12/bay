// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/composition_frame.h"

#include <limits>
#include <type_traits>
#include <vector>

#include "testing/gtest/include/gtest/gtest.h"

namespace bay::gpui {
namespace {

static_assert(std::is_standard_layout_v<nncore_gpui_frame>);
static_assert(std::is_standard_layout_v<nncore_gpui_placement>);

nncore_gpui_placement Placement() {
  return {0, 1, {20, 40, 200, 400}, {20, 40, 200, 400}, 200, 400, 1, 1,
          1, 1, {8, 12, 16, 20}};
}

class CompositionFrameTest : public testing::Test {
 protected:
  std::vector<uint8_t> pixels_ = std::vector<uint8_t>(48, 0);
  std::vector<nncore_gpui_placement> placements_{Placement()};

  nncore_gpui_frame Frame() {
    return {NNCORE_GPUI_COMPOSITION_ABI_VERSION,
            1,
            2,
            3,
            16,
            2,
            pixels_.data(),
            pixels_.size(),
            placements_.data(),
            placements_.size()};
  }
};

TEST_F(CompositionFrameTest, CopiesPixelsWithoutRowPaddingAndOwnsPlacement) {
  for (size_t i = 0; i < pixels_.size(); ++i) {
    pixels_[i] = static_cast<uint8_t>(i);
  }
  auto frame = Frame();
  ASSERT_TRUE(IsValidFrame(frame));
  auto owned = CopyFrame(frame);
  ASSERT_EQ(24u, owned.rgba.size());
  EXPECT_EQ(7, owned.rgba[7]);
  EXPECT_EQ(16, owned.rgba[8]);
  EXPECT_EQ(39, owned.rgba[23]);
  pixels_.assign(pixels_.size(), 255);
  placements_[0].bounds.x = 900;
  EXPECT_EQ(0, owned.rgba[0]);
  EXPECT_EQ(20, owned.placements[0].bounds.x);
}

TEST_F(CompositionFrameTest, StableOrderIncludesNativeIdZero) {
  placements_ = {Placement(), Placement(), Placement()};
  placements_[0].id = 3;
  placements_[0].order = 8;
  placements_[1].id = 0;
  placements_[1].order = 1;
  placements_[2].id = 4;
  placements_[2].order = 8;
  auto frame = Frame();
  ASSERT_TRUE(IsValidFrame(frame));
  auto owned = CopyFrame(frame);
  EXPECT_EQ(0u, owned.placements[0].id);
  EXPECT_EQ(3u, owned.placements[1].id);
  EXPECT_EQ(4u, owned.placements[2].id);
  placements_[2].id = 0;
  EXPECT_FALSE(IsValidFrame(Frame()));
}

TEST_F(CompositionFrameTest, ValidatesAbiDimensionsStrideAndBufferLength) {
  auto frame = Frame();
  frame.abi_version++;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.generation = 0;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.pixel_width = 0;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.stride_bytes = 7;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.rgba_bytes--;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.stride_bytes = std::numeric_limits<size_t>::max();
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.rgba = nullptr;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.pixel_width = frame.pixel_height = 16384;
  frame.stride_bytes = 16384 * 4;
  frame.rgba_bytes = std::numeric_limits<size_t>::max();
  EXPECT_FALSE(IsValidFrame(frame));
}

TEST_F(CompositionFrameTest, ValidatesScaleGeometryAndPlacementCount) {
  auto frame = Frame();
  frame.scale_factor = std::numeric_limits<float>::quiet_NaN();
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.placement_count = kMaxPlacements + 1;
  EXPECT_FALSE(IsValidFrame(frame));
  frame = Frame();
  frame.placements = nullptr;
  EXPECT_FALSE(IsValidFrame(frame));
  frame.placement_count = 0;
  EXPECT_TRUE(IsValidFrame(frame));
  placements_[0].axis_scale_y = 0;
  EXPECT_FALSE(IsValidFrame(Frame()));
  placements_[0] = Placement();
  placements_[0].bounds.width = -1;
  EXPECT_FALSE(IsValidFrame(Frame()));
  placements_[0] = Placement();
  placements_[0].corner_radii[0] = std::numeric_limits<float>::infinity();
  EXPECT_FALSE(IsValidFrame(Frame()));
}

TEST(CompositionGeometryTest, ClipsInDisplayCoordinatesAndConvertsDpiOnce) {
  auto p = Placement();
  p.content_mask = {40, 80, 100, 120};
  auto geometry = ComputePageGeometry(p, 2);
  ASSERT_TRUE(geometry);
  EXPECT_FLOAT_EQ(10, geometry->display_dip.x);
  EXPECT_FLOAT_EQ(20, geometry->display_dip.y);
  EXPECT_FLOAT_EQ(100, geometry->display_dip.width);
  EXPECT_FLOAT_EQ(200, geometry->layout_height_dip);
  EXPECT_FLOAT_EQ(20, geometry->visible_dip.x);
  EXPECT_FLOAT_EQ(40, geometry->visible_dip.y);
  EXPECT_FLOAT_EQ(50, geometry->visible_dip.width);
  EXPECT_FLOAT_EQ(60, geometry->visible_dip.height);
  EXPECT_FLOAT_EQ(4, geometry->corner_radii_dip[0]);
  EXPECT_FLOAT_EQ(10, geometry->corner_radii_dip[3]);
}

TEST(CompositionGeometryTest, PreservesLayoutWhileScalingEachAxis) {
  auto p = Placement();
  p.bounds = {50, 80, 100, 800};
  p.content_mask = {75, 100, 50, 400};
  p.scale = 2;
  p.axis_scale_x = 0.25;
  p.axis_scale_y = 1;
  auto geometry = ComputePageGeometry(p, 2);
  ASSERT_TRUE(geometry);
  EXPECT_FLOAT_EQ(25, geometry->display_dip.x);
  EXPECT_FLOAT_EQ(40, geometry->display_dip.y);
  EXPECT_FLOAT_EQ(50, geometry->display_dip.width);
  EXPECT_FLOAT_EQ(400, geometry->display_dip.height);
  EXPECT_FLOAT_EQ(100, geometry->layout_width_dip);
  EXPECT_FLOAT_EQ(200, geometry->layout_height_dip);
  EXPECT_FLOAT_EQ(37.5, geometry->visible_dip.x);
  EXPECT_FLOAT_EQ(50, geometry->visible_dip.y);
  EXPECT_FLOAT_EQ(25, geometry->visible_dip.width);
  EXPECT_FLOAT_EQ(200, geometry->visible_dip.height);
}

TEST(CompositionGeometryTest, CentersLayoutInTransformedBoundsLikeMac) {
  auto p = Placement();
  p.bounds = {0, 0, 300, 600};
  p.content_mask = p.bounds;
  p.scale = 2;
  p.axis_scale_x = p.axis_scale_y = 0.5;
  auto geometry = ComputePageGeometry(p, 1);
  ASSERT_TRUE(geometry);
  EXPECT_FLOAT_EQ(50, geometry->display_dip.x);
  EXPECT_FLOAT_EQ(100, geometry->display_dip.y);
  EXPECT_FLOAT_EQ(200, geometry->display_dip.width);
  EXPECT_FLOAT_EQ(400, geometry->display_dip.height);
}

TEST(CompositionGeometryTest, UntransformedPlacementUsesBoundsLikeMac) {
  auto p = Placement();
  p.layout_width = 123;
  p.layout_height = 456;
  auto geometry = ComputePageGeometry(p, 2);
  ASSERT_TRUE(geometry);
  EXPECT_FLOAT_EQ(10, geometry->display_dip.x);
  EXPECT_FLOAT_EQ(20, geometry->display_dip.y);
  EXPECT_FLOAT_EQ(100, geometry->layout_width_dip);
  EXPECT_FLOAT_EQ(200, geometry->layout_height_dip);
}

TEST(CompositionGeometryTest, ScaledSceneCornersStayInDisplaySpace) {
  auto p = Placement();
  p.scale = 0.5;
  p.axis_scale_x = 2;
  p.axis_scale_y = 4;
  auto geometry = ComputePageGeometry(p, 2);
  ASSERT_TRUE(geometry);
  EXPECT_FLOAT_EQ(4, geometry->corner_radii_dip[0]);
  EXPECT_FLOAT_EQ(10, geometry->corner_radii_dip[3]);
  EXPECT_FLOAT_EQ(100, geometry->rounded_bounds_dip.width);
  EXPECT_FLOAT_EQ(100, geometry->visible_dip.width);
  p.corner_radii[0] = 1000;
  EXPECT_FLOAT_EQ(50, ComputePageGeometry(p, 2)->corner_radii_dip[0]);
}

TEST(CompositionGeometryTest, EmptyClipHidesButZeroOpacityKeepsPlacement) {
  auto p = Placement();
  p.opacity = 0;
  auto geometry = ComputePageGeometry(p, 2);
  ASSERT_TRUE(geometry);
  EXPECT_FLOAT_EQ(0, geometry->opacity);
  p.opacity = -5;
  EXPECT_FLOAT_EQ(0, ComputePageGeometry(p, 2)->opacity);
  p.opacity = 5;
  EXPECT_FLOAT_EQ(1, ComputePageGeometry(p, 2)->opacity);
  p.content_mask = {1000, 1000, 5, 5};
  EXPECT_FALSE(ComputePageGeometry(p, 2));
}

TEST(CompositionBudgetTest, BoundsResourcesAndWaitsForLastReference) {
  FrameBudget budget;
  auto first = budget.TryAcquire();
  auto retained_by_viz = first;
  auto second = budget.TryAcquire();
  auto third = budget.TryAcquire();
  EXPECT_EQ(kMaxFramesInFlight, budget.in_flight());
  EXPECT_FALSE(budget.TryAcquire());
  first.reset();
  EXPECT_FALSE(budget.TryAcquire());
  retained_by_viz.reset();
  auto replacement = budget.TryAcquire();
  EXPECT_TRUE(replacement);
  EXPECT_EQ(kMaxFramesInFlight, budget.in_flight());
}

TEST(CompositionBudgetTest, LeaseCanOutliveDestroyedHostBudget) {
  std::shared_ptr<FrameBudget::Lease> retained;
  {
    FrameBudget budget;
    retained = budget.TryAcquire();
    EXPECT_EQ(1u, budget.in_flight());
  }
  retained.reset();
}

}  // namespace
}  // namespace bay::gpui
