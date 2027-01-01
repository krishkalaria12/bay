// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/tab_strip_mirror.h"

#include <cstdint>
#include <memory>
#include <string>
#include <vector>

#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/test/bind.h"
#include "chrome/browser/bay/desktop/host_context.h"
#include "chrome/browser/bay/desktop/host_session.h"
#include "chrome/browser/bay/desktop/tab_broker.h"
#include "chrome/browser/bay/desktop/window_registry.h"
#include "chrome/browser/sessions/tab_restore_service_factory.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/tabs/tab_group_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/test/base/browser_with_test_window_test.h"
#include "chrome/test/base/test_browser_window.h"
#include "chrome/test/base/testing_profile.h"
#include "components/tab_groups/tab_group_color.h"
#include "components/tab_groups/tab_group_visual_data.h"
#include "components/tabs/public/tab_group.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/web_contents.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "url/gurl.h"

namespace bay {
class TabStripMirrorTest : public BrowserWithTestWindowTest {
 protected:
  std::optional<std::string> GetDefaultProfileName() override {
    return "Default";
  }
  void SetUp() override {
    BrowserWithTestWindowTest::SetUp();
    browser_ = CreateTestBrowser();
    // The broker mounts only the pages the runtime gives this window.
    TabBroker::Get().SetPageRuntime(
        {.can_mount = base::BindRepeating(
             [](const std::string& window_id, const std::string&,
                const std::string&) { return window_id == "strip-test"; })});
    ASSERT_TRUE(
        WindowRegistry::Get()
            .Open(HostContext::ForWindow(*browser()), "strip-test",
                  base::DictValue()
                      .Set("profile",
                           profile()->GetPath().BaseName().AsUTF8Unsafe())
                      .Set("focus", false))
            .ok);
    TabStripMirror::Get().Start(
        base::BindLambdaForTesting([this](base::DictValue tx) {
          transactions_.push_back(std::move(tx));
        }));
  }
  void TearDown() override {
    TabStripMirror::Get().Start(TabStripMirror::Sink());
    TabBroker::Get().SetPageRuntime({});
    browser_->GetTabStripModel()->CloseAllTabs();
    browser_.reset();
    BrowserWithTestWindowTest::TearDown();
  }
  BrowserWindowInterface* browser() { return browser_.get(); }
  std::unique_ptr<BrowserWindowInterface> CreateTestBrowser() {
    return CreateBrowserWithTestWindowForParams(BrowserWindowCreateParams(
        BrowserWindowInterface::Type::TYPE_NORMAL, profile(), true));
  }
  void Mount(const std::string& key) {
    const auto result = TabBroker::Get().Mount(
        browser(), base::DictValue()
                       .Set("transferKey", key)
                       .Set("url", "https://example.test/" + key)
                       .Set("visible", false));
    ASSERT_TRUE(result.error.empty()) << result.error;
  }
  bool Apply(base::DictValue command) {
    const auto before = transactions_.size();
    command.Set("strip", browser()->GetSessionID().id());
    const auto result = Invoke(
        "tabStripCommand",
        base::ListValue().Append(next_command_++).Append(std::move(command)));
    EXPECT_TRUE(result.contains("value"));
    EXPECT_EQ(before + 1, transactions_.size());
    return transactions_.size() == before + 1 &&
           !transactions_.back().FindBool("rejected").value_or(false);
  }
  std::vector<std::string> Order() {
    std::vector<std::string> order;
    auto* model = browser()->tab_strip_model();
    for (int i = 0; i < model->count(); ++i)
      order.push_back(TabBroker::Get().KeyFor(model->GetWebContentsAt(i)));
    return order;
  }
  base::DictValue Invoke(const std::string& method,
                         base::ListValue args,
                         bool window = false) {
    std::string result;
    TabStripMirror::Response reply = base::BindLambdaForTesting(
        [&](const std::string& json) { result = json; });
    const auto context = window ? HostContext::ForWindow(*browser())
                                : HostContext::ForCoordinator(*profile());
    EXPECT_TRUE(TabStripMirror::Get().Dispatch(context, method, args, reply));
    return base::JSONReader::ReadDict(result, base::JSON_PARSE_RFC)
        .value_or(base::DictValue());
  }
  std::vector<base::DictValue> transactions_;

 private:
  std::unique_ptr<BrowserWindowInterface> browser_;
  int next_command_ = 100;
};

TEST_F(TabStripMirrorTest, ActivateArrangeAndStaleKeysKeepIdentity) {
  Mount("a");
  Mount("b");
  Mount("c");
  ASSERT_TRUE(Apply(base::DictValue().Set("op", "activate").Set("key", "b")));
  EXPECT_EQ("b", TabBroker::Get().KeyFor(
                     browser()->tab_strip_model()->GetActiveWebContents()));
  ASSERT_TRUE(Apply(base::DictValue()
                        .Set("op", "arrange")
                        .Set("keys", base::ListValue().Append("c").Append("a"))
                        .Set("pinned", 1)));
  EXPECT_EQ((std::vector<std::string>{"c", "a", "b"}), Order());
  EXPECT_TRUE(browser()->tab_strip_model()->IsTabPinned(0));
  EXPECT_FALSE(browser()->tab_strip_model()->IsTabPinned(1));
  EXPECT_EQ("b", TabBroker::Get().KeyFor(
                     browser()->tab_strip_model()->GetActiveWebContents()));
  EXPECT_FALSE(
      Apply(base::DictValue().Set("op", "activate").Set("key", "gone")));
  EXPECT_FALSE(Apply(base::DictValue()
                         .Set("op", "arrange")
                         .Set("keys", base::ListValue().Append("gone"))
                         .Set("pinned", 0)));
  EXPECT_EQ((std::vector<std::string>{"c", "a", "b"}), Order());
  ASSERT_TRUE(
      Apply(base::DictValue()
                .Set("op", "arrange")
                .Set("keys", base::ListValue().Append("gone").Append("b"))
                .Set("pinned", 0)));
  EXPECT_EQ("b", Order()[1]);  // Chrome keeps the unlisted pinned tab first.
}

TEST_F(TabStripMirrorTest, GroupsAndVisualsRoundTripThroughChrome) {
  Mount("a");
  Mount("b");
  ASSERT_TRUE(Apply(base::DictValue()
                        .Set("op", "group")
                        .Set("keys", base::ListValue().Append("a").Append("b"))
                        .Set("group", "new")
                        .Set("title", "Shared")
                        .Set("color", "blue")
                        .Set("collapsed", true)));
  auto* model = browser()->tab_strip_model();
  const auto group = model->GetTabGroupForTab(0);
  ASSERT_TRUE(group);
  EXPECT_EQ(group, model->GetTabGroupForTab(1));
  const auto* visuals =
      model->group_model()->GetTabGroup(*group)->visual_data();
  EXPECT_EQ(u"Shared", visuals->title());
  EXPECT_EQ(tab_groups::TabGroupColorId::kBlue, visuals->color());
  EXPECT_TRUE(visuals->is_collapsed());
  EXPECT_TRUE(Apply(base::DictValue()
                        .Set("op", "group")
                        .Set("keys", base::ListValue().Append("a"))
                        .Set("group", base::Value())));
  for (int i = 0; i < model->count(); ++i)
    if (TabBroker::Get().KeyFor(model->GetWebContentsAt(i)) == "a")
      EXPECT_FALSE(model->GetTabGroupForTab(i));
}

TEST_F(TabStripMirrorTest, InvalidCommandsDoNotPartiallyMutateTheStrip) {
  Mount("a");
  Mount("b");
  EXPECT_FALSE(Apply(base::DictValue()
                         .Set("op", "arrange")
                         .Set("keys", base::ListValue().Append("a").Append("a"))
                         .Set("pinned", 1)));
  EXPECT_FALSE(Apply(base::DictValue()
                         .Set("op", "group")
                         .Set("keys", base::ListValue().Append("a"))
                         .Set("group", "new")
                         .Set("color", "invalid")));
  EXPECT_EQ((std::vector<std::string>{"a", "b"}), Order());
  EXPECT_FALSE(browser()->tab_strip_model()->IsTabPinned(0));
  EXPECT_FALSE(browser()->tab_strip_model()->GetTabGroupForTab(0));
}

TEST_F(TabStripMirrorTest, AppChangesBatchAndSnapshotsDoNotConsumeTheirEvents) {
  Mount("a");
  Mount("b");
  auto* model = browser()->tab_strip_model();
  const auto before = transactions_.size();
  {
    TabStripMirror::AppChange change;
    model->SetTabPinned(0, true);
    model->ActivateTabAt(1);
    EXPECT_EQ(before, transactions_.size());
    EXPECT_TRUE(Invoke("tabStrips", base::ListValue()).FindDict("value"));
  }
  ASSERT_EQ(before + 1, transactions_.size());
  EXPECT_EQ(-1, transactions_.back().FindInt("cmd"));
  model->ActivateTabAt(0);
  ASSERT_EQ(before + 2, transactions_.size());
  ASSERT_TRUE(transactions_.back().Find("cmd"));
  EXPECT_TRUE(transactions_.back().Find("cmd")->is_none());
}

TEST_F(TabStripMirrorTest, WindowCannotReadOrChangeOtherWindowsStrips) {
  Mount("a");
  EXPECT_TRUE(Invoke("tabStrips", base::ListValue(), true).FindDict("error"));
  const auto before = transactions_.size();
  EXPECT_TRUE(Invoke("tabStripCommand",
                     base::ListValue().Append(42).Append(
                         base::DictValue()
                             .Set("strip", browser()->GetSessionID().id())
                             .Set("op", "activate")
                             .Set("key", "a")),
                     true)
                  .FindDict("error"));
  EXPECT_EQ(before, transactions_.size());
  EXPECT_TRUE(Invoke("tabStrips", base::ListValue()).FindDict("value"));
}

TEST_F(TabStripMirrorTest, MissingStripCommandsStillAcknowledgeOnce) {
  const auto spec = base::DictValue()
                        .Set("op", "activate")
                        .Set("strip", 123456)
                        .Set("key", "gone");
  const auto before = transactions_.size();
  const auto result = Invoke("tabStripCommand",
                             base::ListValue().Append(42).Append(spec.Clone()));
  EXPECT_TRUE(result.contains("value"));
  ASSERT_EQ(before + 1, transactions_.size());
  EXPECT_EQ(42, transactions_.back().FindDouble("cmd"));
  EXPECT_EQ(true, transactions_.back().FindBool("rejected"));
  const auto rev = transactions_.back().FindDouble("rev");
  ASSERT_TRUE(rev);
  const auto snapshot = Invoke("tabStrips", base::ListValue());
  ASSERT_TRUE(snapshot.FindDict("value"));
  EXPECT_EQ(rev, snapshot.FindDict("value")->FindDouble("rev"));
  EXPECT_TRUE(Invoke("tabStripCommand",
                     base::ListValue()
                         .Append(1.5)
                         .Append(spec.Clone()))
                  .FindDict("error"));
  EXPECT_EQ(before + 1, transactions_.size());
}

class ReopenedTabTest : public TabStripMirrorTest {
 protected:
  TestingProfile::TestingFactories GetTestingFactories() override {
    return {TestingProfile::TestingFactory{
        TabRestoreServiceFactory::GetInstance(),
        TabRestoreServiceFactory::GetDefaultFactory()}};
  }
  TabBroker::Result MountTab(const std::string& key, bool reopens) {
    auto props = base::DictValue()
                     .Set("transferKey", key)
                     .Set("url", "https://example.test/address")
                     .Set("visible", false);
    if (reopens)
      props.Set("adoptId", "restore:" + key);
    return TabBroker::Get().Mount(browser(), props);
  }
};

TEST_F(ReopenedTabTest, GetsItsBackAndForwardListBack) {
  Mount("other");
  auto open = MountTab("a", /*reopens=*/false);
  ASSERT_TRUE(open.error.empty()) << open.error;
  auto* page = open.contents.get();
  NavigateAndCommit(page, GURL("https://example.test/first"));
  NavigateAndCommit(page, GURL("https://example.test/second"));
  const int pages = page->GetController().GetEntryCount();
  ASSERT_GE(pages, 2);
  open.contents = nullptr;
  TabBroker::Get().Unmount(page, open.lease);
  ASSERT_EQ((std::vector<std::string>{"other"}), Order());

  const auto reopened = MountTab("a", /*reopens=*/true);
  ASSERT_TRUE(reopened.error.empty()) << reopened.error;
  EXPECT_FALSE(reopened.reused);
  auto& controller = reopened.contents->GetController();
  ASSERT_EQ(pages, controller.GetEntryCount());
  EXPECT_EQ(pages - 1, controller.GetCurrentEntryIndex());
  EXPECT_EQ(GURL("https://example.test/second"),
            controller.GetEntryAtIndex(pages - 1)->GetURL());
  EXPECT_EQ(GURL("https://example.test/first"),
            controller.GetEntryAtIndex(pages - 2)->GetURL());
  EXPECT_EQ((std::vector<std::string>{"other", "a"}), Order());
}

TEST_F(ReopenedTabTest, LoadsItsAddressWhenChromeHasNoneOfIt) {
  const auto reopened = MountTab("gone", /*reopens=*/true);
  ASSERT_TRUE(reopened.error.empty()) << reopened.error;
  EXPECT_EQ(GURL("https://example.test/address"),
            reopened.contents->GetVisibleURL());
}

TEST_F(ReopenedTabTest, TakesTheTabThatIsStillOpen) {
  const auto open = MountTab("a", /*reopens=*/false);
  ASSERT_TRUE(open.error.empty()) << open.error;
  const auto again = MountTab("a", /*reopens=*/true);
  ASSERT_TRUE(again.error.empty()) << again.error;
  EXPECT_TRUE(again.reused);
  EXPECT_EQ(open.contents, again.contents);
}

class DuplicatedTabTest : public TabStripMirrorTest {
 protected:
  TabBroker::Result Duplicate(const std::string& source,
                              const std::string& key) {
    return TabBroker::Get().Mount(
        browser(), base::DictValue()
                       .Set("transferKey", key)
                       .Set("adoptId", "clone:" + source)
                       .Set("url", "https://example.test/address")
                       .Set("visible", false));
  }
};

TEST_F(DuplicatedTabTest, CopiesTheBackAndForwardList) {
  Mount("a");
  auto* source = browser()->tab_strip_model()->GetWebContentsAt(0);
  NavigateAndCommit(source, GURL("https://example.test/first"));
  NavigateAndCommit(source, GURL("https://example.test/second"));
  const int pages = source->GetController().GetEntryCount();
  ASSERT_GE(pages, 2);

  const auto copy = Duplicate("a", "b");
  ASSERT_TRUE(copy.error.empty()) << copy.error;
  EXPECT_FALSE(copy.reused);
  EXPECT_NE(source, copy.contents);
  auto& controller = copy.contents->GetController();
  ASSERT_EQ(pages, controller.GetEntryCount());
  EXPECT_EQ(pages - 1, controller.GetCurrentEntryIndex());
  EXPECT_EQ(GURL("https://example.test/second"),
            controller.GetEntryAtIndex(pages - 1)->GetURL());
  EXPECT_EQ(GURL("https://example.test/first"),
            controller.GetEntryAtIndex(pages - 2)->GetURL());
  EXPECT_EQ((std::vector<std::string>{"a", "b"}), Order());
}

TEST_F(DuplicatedTabTest, KeepsItsPageWhenMountedAgain) {
  Mount("a");
  const auto copy = Duplicate("a", "b");
  ASSERT_TRUE(copy.error.empty()) << copy.error;
  const auto again = Duplicate("a", "b");
  ASSERT_TRUE(again.error.empty()) << again.error;
  EXPECT_TRUE(again.reused);
  EXPECT_EQ(copy.contents, again.contents);
}

TEST_F(DuplicatedTabTest, LoadsItsAddressWhenTheOtherTabHasNoPage) {
  const auto copy = Duplicate("asleep", "b");
  ASSERT_TRUE(copy.error.empty()) << copy.error;
  EXPECT_EQ(GURL("https://example.test/address"),
            copy.contents->GetVisibleURL());
}

class HostSessionPageTest : public TabStripMirrorTest {
 protected:
  void SetUp() override {
    TabStripMirrorTest::SetUp();
    session_ =
        std::make_unique<HostSession>(HostContext::ForWindow(*browser()));
  }
  void TearDown() override {
    session_.reset();
    TabStripMirrorTest::TearDown();
  }
  base::DictValue Props(const char* key) {
    return base::DictValue()
        .Set("transferKey", key)
        .Set("url", "about:blank")
        .Set("visible", false);
  }
  std::unique_ptr<HostSession> session_;
};

TEST_F(HostSessionPageTest, ResolvesOnlyItsMountedLeaseAndFocusesItsTab) {
  const auto a = session_->MountPage(Props("a"));
  const auto b = session_->MountPage(Props("b"));
  ASSERT_TRUE(a.error.empty()) << a.error;
  ASSERT_TRUE(b.error.empty()) << b.error;
  ASSERT_NE(a.lease, b.lease);
  EXPECT_EQ(session_->PageForLease(a.lease), a.contents.get());
  EXPECT_EQ(session_->GetPageLookup().Run(b.lease), b.contents.get());
  EXPECT_FALSE(session_->PageForLease(0));
  EXPECT_FALSE(session_->PageForLease(UINT64_MAX));
  EXPECT_FALSE(session_->FocusPage(UINT64_MAX));
  EXPECT_TRUE(session_->ActivatePage(a.lease));
  EXPECT_EQ(browser()->tab_strip_model()->GetActiveWebContents(),
            a.contents.get());
  EXPECT_TRUE(session_->FocusPage(b.lease));
  EXPECT_EQ(browser()->tab_strip_model()->GetActiveWebContents(),
            b.contents.get());
  session_->GetPageFocusCallback().Run(a.lease);
  EXPECT_EQ(browser()->tab_strip_model()->GetActiveWebContents(),
            a.contents.get());

  HostSession same_window(HostContext::ForWindow(*browser()));
  EXPECT_FALSE(same_window.PageForLease(a.lease));
  EXPECT_FALSE(same_window.FocusPage(a.lease));
  EXPECT_FALSE(same_window.UnmountPage(a.lease));
  EXPECT_EQ(session_->PageForLease(a.lease), a.contents.get());
}

TEST_F(HostSessionPageTest,
       RemountRevokesOldLeaseWithoutClosingTheDestination) {
  auto a = session_->MountPage(Props("a"));
  ASSERT_TRUE(a.error.empty()) << a.error;
  HostSession replacement(HostContext::ForWindow(*browser()));
  auto next = replacement.MountPage(Props("a"));
  ASSERT_TRUE(next.error.empty()) << next.error;
  EXPECT_EQ(next.contents, a.contents);
  EXPECT_NE(next.lease, a.lease);
  EXPECT_FALSE(session_->PageForLease(a.lease));
  EXPECT_FALSE(session_->FocusPage(a.lease));
  EXPECT_FALSE(session_->UnmountPage(a.lease));
  EXPECT_EQ(replacement.PageForLease(next.lease), next.contents.get());
  const auto lease = next.lease;
  a.contents = nullptr;
  next.contents = nullptr;
  EXPECT_TRUE(replacement.UnmountPage(lease));
  EXPECT_FALSE(replacement.PageForLease(lease));
  EXPECT_FALSE(replacement.UnmountPage(lease));
}

TEST_F(HostSessionPageTest, ParkedLeaseCannotBePresentedButCanBeReleased) {
  auto a = session_->MountPage(Props("a"));
  ASSERT_TRUE(a.error.empty()) << a.error;
  EXPECT_FALSE(TabBroker::Get().PrepareTransfer("a"));
  EXPECT_FALSE(session_->PageForLease(a.lease));
  EXPECT_FALSE(session_->ActivatePage(a.lease));
  EXPECT_FALSE(session_->FocusPage(a.lease));
  EXPECT_TRUE(session_->UnmountPage(a.lease));
  a.contents = nullptr;
  TabBroker::Get().ReleaseTransfer("a");
}

TEST_F(HostSessionPageTest, DestroyedSessionCallbacksCannotPresentOldPages) {
  const auto a = session_->MountPage(Props("a"));
  ASSERT_TRUE(a.error.empty()) << a.error;
  auto lookup = session_->GetPageLookup();
  auto focus = session_->GetPageFocusCallback();
  session_.reset();
  EXPECT_FALSE(lookup.Run(a.lease));
  focus.Run(a.lease);
  session_ = std::make_unique<HostSession>(HostContext::ForWindow(*browser()));
  EXPECT_FALSE(session_->PageForLease(a.lease));
  const auto next = session_->MountPage(Props("a"));
  ASSERT_TRUE(next.error.empty()) << next.error;
  EXPECT_EQ(next.contents, a.contents);
  EXPECT_NE(next.lease, a.lease);
  EXPECT_EQ(session_->PageForLease(next.lease), next.contents.get());
}

TEST_F(HostSessionPageTest,
       OtherWindowsProfilesAndUnacceptedKeysStayForbidden) {
  const auto a = session_->MountPage(Props("a"));
  ASSERT_TRUE(a.error.empty()) << a.error;
  auto other_browser = CreateTestBrowser();
  HostSession other(HostContext::ForWindow(*other_browser));
  EXPECT_FALSE(other.PageForLease(a.lease));
  EXPECT_FALSE(other.FocusPage(a.lease));
  EXPECT_FALSE(other.UnmountPage(a.lease));
  EXPECT_FALSE(other.MountPage(Props("a")).error.empty());
  EXPECT_FALSE(
      TabBroker::Get()
          .Mount(other_browser.get(), Props("a"), session_->GetWeakPtr())
          .error.empty());
  EXPECT_FALSE(session_->MountPage(Props("unaccepted")).error.empty());
  EXPECT_FALSE(
      session_->MountPage(Props("a").Set("profile", "incognito:strip-test"))
          .error.empty());
  EXPECT_FALSE(session_->MountPage(Props("a").Set("profile", "other-profile"))
                   .error.empty());
  EXPECT_EQ(session_->PageForLease(a.lease), a.contents.get());
}
}  // namespace bay
