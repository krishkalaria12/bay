// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/page_observer.h"

#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/test/bind.h"
#include "chrome/test/base/chrome_render_view_host_test_harness.h"
#include "components/sessions/content/session_tab_helper.h"
#include "content/public/browser/web_contents.h"
#include "content/public/test/navigation_simulator.h"
#include "content/public/test/web_contents_tester.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "url/gurl.h"

namespace bay {
namespace {
class PageObserverTest : public ChromeRenderViewHostTestHarness {
 protected:
  void SetUp() override {
    ChromeRenderViewHostTestHarness::SetUp();
    sessions::SessionTabHelper::CreateForWebContents(
        web_contents(), base::BindRepeating([](content::WebContents*)
            -> sessions::SessionTabHelperDelegate* { return nullptr; }));
    NavigateAndCommit(GURL("https://before.test/"));
    observer_ = std::make_unique<TabObserver>(
        web_contents(), base::BindLambdaForTesting(
            [this](const char* event, base::DictValue payload) {
              events_.emplace_back(event, std::move(payload));
            }));
    observer_->State();
    events_.clear();
  }
  void TearDown() override {
    observer_.reset();
    ChromeRenderViewHostTestHarness::TearDown();
  }
  size_t Count(const char* event) const {
    size_t count = 0;
    for (const auto& entry : events_)
      if (entry.first == event)
        ++count;
    return count;
  }
  const base::DictValue& Last(const char* event) const {
    for (auto entry = events_.rbegin(); entry != events_.rend(); ++entry)
      if (entry->first == event)
        return entry->second;
    ADD_FAILURE() << "Missing " << event;
    return empty_;
  }
  std::unique_ptr<TabObserver> observer_;
  std::vector<std::pair<std::string, base::DictValue>> events_;
  const base::DictValue empty_;
};

TEST_F(PageObserverTest, PendingSiteChangeFollowsRedirectsAndCancellation) {
  auto navigation = content::NavigationSimulator::CreateRendererInitiated(
      GURL("https://before.test/link"), main_rfh());
  auto pending = [this] {
    return Last("onNavigationChange").FindBool("pendingSiteChange");
  };
  navigation->Start();
  EXPECT_EQ(pending(), false);
  navigation->Redirect(GURL("https://other.test/"));
  EXPECT_EQ(pending(), true);
  EXPECT_EQ(*Last("onNavigationChange").FindString("url"), "https://before.test/");
  navigation->Redirect(GURL("https://before.test/return"));
  EXPECT_EQ(pending(), false);
  navigation->Redirect(GURL("https://other.test/again"));
  EXPECT_EQ(pending(), true);
  navigation->AbortFromRenderer();
  EXPECT_EQ(pending(), false);
}

TEST_F(PageObserverTest, InPlaceDiscardEmitsOneDiscardAndOneReadyOnWakeup) {
  web_contents()->NotifyWasDiscarded();
  EXPECT_EQ(Count("onDiscarded"), 1u);
  EXPECT_EQ(*Last("onDiscarded").FindString("url"), "https://before.test/");
  observer_->State();
  EXPECT_EQ(Count("onDiscarded"), 1u);
  EXPECT_EQ(Count("onReady"), 0u);
  content::WebContentsTester::For(web_contents())->TestSetIsLoading(true);
  ASSERT_EQ(Count("onReady"), 1u);
  const int id = sessions::SessionTabHelper::IdForTab(web_contents()).id();
  EXPECT_EQ(Last("onReady").FindInt("browserId"), id);
  EXPECT_EQ(Last("onReady").FindInt("tabId"), id);
  observer_->State();
  content::WebContentsTester::For(web_contents())->TestSetIsLoading(false);
  content::WebContentsTester::For(web_contents())->TestSetIsLoading(true);
  EXPECT_EQ(Count("onReady"), 1u);
  EXPECT_EQ(Count("onDiscarded"), 1u);
}
}  // namespace
}  // namespace bay
