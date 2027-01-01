// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/action_icon.h"

#include "testing/gtest/include/gtest/gtest.h"
#include "third_party/skia/include/core/SkBitmap.h"

namespace bay {

TEST(ActionIcon, ReusesOnlyTheSameGenerationAndView) {
  SkBitmap image;
  EXPECT_TRUE(ActionIconDataURL(image).empty());
  image.allocN32Pixels(4, 2);
  image.eraseColor(SK_ColorRED);
  const auto red = ActionIconDataURL(image);
  ASSERT_TRUE(red.starts_with("data:image/png;base64,"));
  EXPECT_EQ(red, ActionIconDataURL(image));
  image.erase(SK_ColorBLUE, SkIRect::MakeXYWH(2, 0, 2, 2));
  image.notifyPixelsChanged();
  EXPECT_NE(red, ActionIconDataURL(image));
  SkBitmap left;
  SkBitmap right;
  ASSERT_TRUE(image.extractSubset(&left, SkIRect::MakeWH(2, 2)));
  ASSERT_TRUE(image.extractSubset(&right, SkIRect::MakeXYWH(2, 0, 2, 2)));
  ASSERT_EQ(left.getGenerationID(), right.getGenerationID());
  EXPECT_NE(ActionIconDataURL(left), ActionIconDataURL(right));
}

}  // namespace bay
