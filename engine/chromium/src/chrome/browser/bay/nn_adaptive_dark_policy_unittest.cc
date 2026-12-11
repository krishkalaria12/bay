// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/nn_adaptive_dark_policy.h"

#include <string>

#include "testing/gtest/include/gtest/gtest.h"

namespace bay::adaptive_dark {

TEST(AdaptiveDarkPolicy, NothingAdaptsWhileBayIsLight) {
  Policy light;
  light.everywhere = true;
  light.sites.emplace("on.example", true);
  EXPECT_FALSE(Adapts(light, "https", "example.com"));
  EXPECT_FALSE(Adapts(light, "https", "on.example"));
}

TEST(AdaptiveDarkPolicy, OnlyWebPagesAndLocalFilesAdapt) {
  Policy dark;
  dark.dark = true;
  EXPECT_FALSE(Adapts(dark, "https", "example.com")) << "the default is off";
  dark.everywhere = true;
  EXPECT_TRUE(Adapts(dark, "https", "example.com"));
  EXPECT_TRUE(Adapts(dark, "http", "example.com"));
  EXPECT_TRUE(Adapts(dark, "file", ""));
  for (const char* scheme :
       {"chrome", "chrome-extension", "about", "devtools", "bay", "data"}) {
    EXPECT_FALSE(Adapts(dark, scheme, "x")) << scheme;
  }
}

TEST(AdaptiveDarkPolicy, ASiteChoiceBeatsTheDefaultForItsExactHost) {
  Policy dark;
  dark.dark = true;
  dark.everywhere = true;
  dark.sites.emplace("off.example", false);
  dark.sites.emplace("on.example", true);
  EXPECT_FALSE(Adapts(dark, "https", "off.example"));
  EXPECT_TRUE(Adapts(dark, "https", "on.example"));
  EXPECT_TRUE(Adapts(dark, "https", "sub.off.example"));
  dark.everywhere = false;
  EXPECT_TRUE(Adapts(dark, "https", "on.example"));
  EXPECT_FALSE(Adapts(dark, "https", "other.example"));
}

TEST(AdaptiveDarkPolicy, TheSiteListIsCapped) {
  Policy capped;
  EXPECT_FALSE(TakesSite(capped, ""));
  EXPECT_FALSE(TakesSite(capped, std::string(kMaxHostBytes + 1, 'a')));
  EXPECT_TRUE(TakesSite(capped, "example.com"));
  for (size_t i = 0; i < kMaxSites; ++i) {
    capped.sites.emplace("site" + std::to_string(i) + ".example", true);
  }
  EXPECT_FALSE(TakesSite(capped, "one-more.example"));
}

}  // namespace bay::adaptive_dark
