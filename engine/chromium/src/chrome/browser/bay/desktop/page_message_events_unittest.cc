// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/page_message_events.h"

#include <cmath>
#include <algorithm>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/test/test_future.h"
#include "chrome/test/base/chrome_render_view_host_test_harness.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/test/navigation_simulator.h"
#include "content/public/test/permissions_test_utils.h"
#include "content/public/test/test_renderer_host.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "third_party/blink/public/common/permissions/permission_utils.h"
#include "third_party/blink/public/mojom/permissions/permission_status.mojom.h"
#include "url/origin.h"

namespace bay {
namespace {
class PageMessageEventsTest : public ChromeRenderViewHostTestHarness {
 protected:
  void SetUp() override {
    ChromeRenderViewHostTestHarness::SetUp();
    NavigateAndCommit(GURL("https://example.test/page"));
    PageMessageEvents::Start(base::BindRepeating(
        [](std::vector<std::pair<std::string, base::DictValue>>* events,
           content::WebContents*, const char* name, base::DictValue value) {
          events->emplace_back(name, std::move(value));
          return true;
        }, &events_));
  }
  void TearDown() override {
    PageMessageEvents::Start({});
    ChromeRenderViewHostTestHarness::TearDown();
  }
  void Post(const std::string& kind, const std::string& json,
            content::RenderFrameHost* frame = nullptr) {
    auto value = base::JSONReader::Read(json, base::JSON_PARSE_RFC);
    ASSERT_TRUE(value);
    PageMessageEvents::Handle(web_contents(), frame ? frame : main_rfh(), kind,
                               *value);
  }
  std::string Dispatch(const std::string& command, base::ListValue args) {
    base::test::TestFuture<const std::string&> result;
    auto response = result.GetCallback();
    EXPECT_TRUE(PageMessageEvents::Dispatch(web_contents(), command, args,
                                             response));
    return result.Get();
  }
  content::RenderFrameHost* Child() {
    auto* child = content::RenderFrameHostTester::For(main_rfh())->AppendChild("child");
    return content::NavigationSimulator::NavigateAndCommitFromDocument(
        GURL("https://child.test/"), child);
  }
  // Granted at the permission controller, which the handler asks, rather than
  // through each platform's content settings and system permission layers.
  void AllowNotifications() {
    const auto origin = url::Origin::Create(GURL("https://example.test/"));
    content::SetPermissionControllerOverride(
        profile()->GetPermissionController(), origin, origin,
        blink::PermissionType::NOTIFICATIONS,
        blink::mojom::PermissionStatus::GRANTED);
  }
  std::vector<std::pair<std::string, base::DictValue>> events_;
};

TEST_F(PageMessageEventsTest, ExplicitPeekOnlyOpensWebLinks) {
  Post("peekLink", R"json({"url":"javascript:alert(1)"})json");
  Post("peekLink", R"({"url":"chrome://settings/"})");
  Post("peekLink", R"({"url":"https://example.test/next"})");
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(events_[0].first, "onPeekLink");
  EXPECT_EQ(*events_[0].second.FindString("url"), "https://example.test/next");
  EXPECT_EQ(events_[0].second.FindBool("explicit"), true);
}

TEST_F(PageMessageEventsTest, SplitLinkOnlyOpensWebLinks) {
  Post("splitLink", R"json({"url":"javascript:alert(1)"})json");
  Post("splitLink", R"({"url":"file:///etc/hosts"})");
  Post("splitLink", R"({"url":"https://example.test/side"})");
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(events_[0].first, "onSplitLink");
  EXPECT_EQ(*events_[0].second.FindString("url"), "https://example.test/side");
}

TEST_F(PageMessageEventsTest, FiltersSelectionAndOtherMainFrameMessages) {
  Post("selection", R"({"text":"a selected passage","rect":{"x":1,"y":2,"width":3,"height":4},"secret":"ignored"})");
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(events_[0].first, "onPageMessage");
  EXPECT_EQ(*events_[0].second.FindString("kind"), "selection");
  EXPECT_FALSE(events_[0].second.FindDict("data")->contains("secret"));
  Post("selection", R"({"text":"bad rectangle"})");
  EXPECT_TRUE(events_.back().second.Find("data")->is_none());
  Post("scroll", R"({"state":"sideways"})");
  EXPECT_EQ(events_.size(), 2u);
  Post("scroll", R"({"state":"down","extra":"ignored"})");
  EXPECT_EQ(*events_.back().second.FindDict("data")->FindString("state"), "down");
  Post("unknown", R"({"arbitrary":"data"})");
  EXPECT_EQ(events_.size(), 3u);
}

TEST_F(PageMessageEventsTest, EmbeddedPlayersOnlyExposeManualHelp) {
  auto* child = Child();
  Post("drm", R"({"status":"unsupported"})", child);
  Post("drm", R"({"status":"clear"})", child);
  EXPECT_TRUE(events_.empty());
  Post("drm", R"({"status":"stalled"})", child);
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(*events_[0].second.FindDict("data")->FindString("status"),
            "unsupported");
}

TEST_F(PageMessageEventsTest, ProtectedMediaOnlyForwardsKnownStatus) {
  Post("drm", R"({"status":"anything"})");
  EXPECT_TRUE(events_.empty());
  Post("drm", R"({"status":"unsupported","extra":"ignored"})");
  Post("drm", R"({"status":"stalled"})");
  Post("drm", R"({"status":"clear"})");
  ASSERT_EQ(events_.size(), 3u);
  EXPECT_EQ(events_[0].first, "onPageMessage");
  EXPECT_EQ(*events_[0].second.FindString("kind"), "drm");
  const auto* data = events_[0].second.FindDict("data");
  ASSERT_TRUE(data);
  EXPECT_EQ(data->size(), 1u);
  EXPECT_EQ(*data->FindString("status"), "unsupported");
}

TEST_F(PageMessageEventsTest, SubframesCannotSetTopPageSelectionOrCaptureState) {
  auto* child = Child();
  Post("capture", R"({"state":"save"})", child);
  Post("selection", R"({"text":"no","rect":{"x":0,"y":0,"width":1,"height":1}})", child);
  EXPECT_TRUE(events_.empty());
  Post("capture", R"({"state":"save"})");
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(*events_[0].second.FindString("kind"), "capture");
}

TEST_F(PageMessageEventsTest, PageInteractionsOnlyComeFromTheMainFrame) {
  constexpr char stroke[] = R"({"epoch":7,"phase":"end","dx":-95,"left":95,"right":0,"vertical":0})";
  Post("pageInteractions", stroke, Child());
  EXPECT_TRUE(events_.empty());
  Post("pageInteractions", stroke);
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(*events_[0].second.FindString("kind"), "pageInteractions");
  const auto* data = events_[0].second.FindDict("data");
  ASSERT_TRUE(data);
  EXPECT_EQ(data->FindInt("epoch"), 7);
  EXPECT_EQ(*data->FindString("phase"), "end");
  EXPECT_EQ(data->FindInt("dx"), -95);
  EXPECT_EQ(data->FindInt("left"), 95);
  EXPECT_EQ(data->FindInt("right"), 0);
  EXPECT_EQ(data->FindInt("vertical"), 0);
}

TEST_F(PageMessageEventsTest, ReadingProgressOnlyComesFromTheMainFrame) {
  Post("reading", R"({"fraction":0.5})", Child());
  EXPECT_TRUE(events_.empty());
  Post("reading", R"({"fraction":0.5})");
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(*events_[0].second.FindString("kind"), "reading");
  EXPECT_EQ(events_[0].second.FindDict("data")->FindDouble("fraction"), 0.5);
}

TEST_F(PageMessageEventsTest, LiveNowPlayingStateAndMutedMediaArePreserved) {
  Post("nowPlaying", R"({"title":"Live video","playbackState":"playing","duration":null,"position":18,"live":true,"liveBehind":12,"hasVideo":true,"actions":["play","pause"]})");
  ASSERT_EQ(events_.size(), 1u);
  const auto* state = events_[0].second.FindDict("state");
  ASSERT_TRUE(state);
  EXPECT_TRUE(state->FindBool("live").value());
  EXPECT_EQ(state->FindDouble("liveBehind"), 12);
  EXPECT_TRUE(state->Find("duration")->is_none());
  Post("media", R"({"playing":true})");
  EXPECT_TRUE(PageMessageEvents::MediaState(web_contents()).FindBool("playing").value());
  std::vector<std::pair<std::string, base::DictValue>> replay;
  PageMessageEvents::Replay(web_contents(), base::BindRepeating(
      [](std::vector<std::pair<std::string, base::DictValue>>* events,
         const char* event, base::DictValue payload) {
        events->emplace_back(event, std::move(payload));
      }, &replay));
  ASSERT_EQ(replay.size(), 2u);
  EXPECT_EQ(replay[1].first, "onNowPlaying");
  EXPECT_EQ(*replay[1].second.FindDict("state")->FindString("title"), "Live video");
  EXPECT_EQ(Dispatch("mediaCommand", base::ListValue().Append("seekToLive").Append(base::Value())),
            R"({"value":null})");
  events_.clear();
  NavigateAndCommit(GURL("https://next.test/"));
  EXPECT_TRUE(std::ranges::any_of(events_, [](const auto& event) {
    return event.first == "onNowPlaying" && event.second.Find("state")->is_none();
  }));
}

TEST_F(PageMessageEventsTest, NotificationMessagesRequireNativePermission) {
  Post("notification", R"({"id":"one","title":"Blocked"})");
  EXPECT_TRUE(events_.empty());
  AllowNotifications();
  Post("notification", R"({"id":"one","title":"Allowed","icon":"file:///private/secret","body":"Message"})");
  ASSERT_EQ(events_.size(), 1u);
  EXPECT_EQ(events_[0].first, "onNotification");
  const auto id = *events_[0].second.FindString("id");
  EXPECT_NE(id, "one");
  EXPECT_TRUE(events_[0].second.Find("icon")->is_none());
  EXPECT_EQ(*events_[0].second.FindString("origin"), "https://example.test");
  std::vector<std::pair<std::string, base::DictValue>> replay;
  PageMessageEvents::Replay(web_contents(), base::BindRepeating(
      [](std::vector<std::pair<std::string, base::DictValue>>* events,
         const char* event, base::DictValue payload) {
        events->emplace_back(event, std::move(payload));
      }, &replay));
  ASSERT_EQ(replay.size(), 3u);
  EXPECT_EQ(*replay[2].second.FindString("id"), id);
  Post("notificationClose", R"({"id":"one"})");
  ASSERT_EQ(events_.size(), 2u);
  EXPECT_EQ(events_[1].first, "onNotificationClose");
  EXPECT_EQ(*events_[1].second.FindString("id"), id);
}

TEST_F(PageMessageEventsTest, NotificationActionsAreIdempotentAndCloseOnNavigation) {
  AllowNotifications();
  Post("notification", R"({"id":"one","title":"Allowed"})");
  ASSERT_EQ(events_.size(), 1u);
  const auto id = *events_[0].second.FindString("id");
  EXPECT_EQ(Dispatch("notificationAction", base::ListValue().Append(id).Append("click")),
            R"({"value":null})");
  NavigateAndCommit(GURL("https://next.test/"));
  EXPECT_EQ(events_.back().first, "onNotificationClose");
  EXPECT_EQ(Dispatch("notificationAction", base::ListValue().Append(id).Append("close")),
            R"({"value":null})");
}

TEST_F(PageMessageEventsTest, ReplacedNotificationTagsCannotReplayAnOlderNotice) {
  AllowNotifications();
  Post("notification", R"({"id":"one","title":"Old","tag":"updates"})");
  Post("notification", R"({"id":"two","title":"New","tag":"updates"})");
  ASSERT_EQ(events_.size(), 3u);
  EXPECT_EQ(events_[1].first, "onNotificationClose");
  EXPECT_EQ(*events_[2].second.FindString("title"), "New");
  std::vector<base::DictValue> notifications;
  PageMessageEvents::Replay(web_contents(), base::BindRepeating(
      [](std::vector<base::DictValue>* notifications,
         const char* event, base::DictValue payload) {
        if (std::string_view(event) == "onNotification")
          notifications->push_back(std::move(payload));
      }, &notifications));
  ASSERT_EQ(notifications.size(), 1u);
  EXPECT_EQ(*notifications[0].FindString("title"), "New");
}

TEST_F(PageMessageEventsTest, EngineEventsNeverLeakRawMessagesToGenericBroadcasts) {
  EXPECT_FALSE(PageMessageEvents::HandleEngineEvent("downloads.changed", {}));
  EXPECT_TRUE(PageMessageEvents::HandleEngineEvent("tabs.pageMessage", {}));
  EXPECT_TRUE(PageMessageEvents::HandleEngineEvent(
      "tabs.pageMessage", base::DictValue().Set("browserId", 999999)
          .Set("profile", "/another/profile").Set("frame", "bad")
          .Set("kind", "selection").Set("json", "{}")));
  EXPECT_TRUE(events_.empty());
}
}  // namespace
}  // namespace bay
