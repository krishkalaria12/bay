// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/menu_navigation.h"
#include "testing/gtest/include/gtest/gtest.h"

namespace bay::gpui {
TEST(MenuNavigation, LoneAltOnly) {
  MenuNavigation nav;
  nav.AltDown(true, false);
  nav.AltDown(true, true);
  EXPECT_TRUE(nav.AltUp());
  EXPECT_FALSE(nav.AltUp());
  nav.AltDown(true, false);
  nav.OtherKey();
  EXPECT_FALSE(nav.AltUp());
  nav.AltDown(false, false);  // AltGr and modified Alt are ineligible.
  EXPECT_FALSE(nav.AltUp());
}
TEST(MenuNavigation, WrapAndLifetimeReset) {
  MenuNavigation nav;
  EXPECT_EQ(nav.Step(3, true), 0u);
  EXPECT_EQ(nav.Step(3, false), 2u);
  EXPECT_EQ(nav.Step(3, true), 0u);
  nav.AltDown(true, false);
  nav.Reset();
  EXPECT_FALSE(nav.AltUp());
  EXPECT_FALSE(nav.selected());
  nav.Select(9);
  EXPECT_EQ(nav.Step(0, true), 0u);
  EXPECT_FALSE(nav.selected());
}
}  // namespace bay::gpui
