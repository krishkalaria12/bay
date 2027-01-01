// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/nn_recent_pages.h"

#include "base/files/scoped_temp_dir.h"
#include "components/history/core/test/test_history_database.h"
#include "sql/init_status.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "ui/base/page_transition_types.h"
#include "url/gurl.h"

namespace bay {
namespace {

TEST(RecentPages, TiesVisibilityAndIndexedCompletion) {
  base::ScopedTempDir dir;
  ASSERT_TRUE(dir.CreateUniqueTempDir());
  history::TestHistoryDatabase db;
  ASSERT_EQ(sql::INIT_OK, db.Init(dir.GetPath().AppendASCII("History")));

  auto page = [&](const char* url, bool hidden = false) {
    history::URLRow row{GURL(url)};
    row.set_hidden(hidden);
    return db.AddURL(row);
  };
  const auto a = page("https://a.example/");
  const auto b = page("https://b.example/");
  const auto c = page("https://c.example/");
  const auto hidden = page("https://hidden.example/", true);
  const auto since = base::Time::UnixEpoch();
  const auto now = since + base::Seconds(1);
  const auto visible = ui::PageTransitionFromInt(
      ui::PAGE_TRANSITION_LINK | ui::PAGE_TRANSITION_CHAIN_END);
  auto add = [&](history::URLID id, base::Time time, ui::PageTransition transition,
                 history::VisitSource source = history::SOURCE_BROWSED) {
    history::VisitRow visit(id, time, 0, transition, 0, false, 0);
    visit.source = source;
    ASSERT_NE(db.AddVisit(&visit), 0);
  };

  add(a, since - base::Microseconds(1), visible);
  add(a, since, visible);
  add(b, now, visible);
  add(c, now, visible);
  add(c, now, visible);
  add(a, now, visible);
  add(b, now, visible);
  add(c, now, ui::PAGE_TRANSITION_LINK);  // Not a chain end.
  add(c, now, visible, history::SOURCE_ACTOR);
  add(hidden, now, visible);
  add(999999, now, visible);  // Missing URL row.

  auto pages = ReadRecentPages(db, since, 2, 3);
  ASSERT_EQ(pages.size(), 2u);
  EXPECT_EQ(pages[0].row.id(), b);
  EXPECT_EQ(pages[0].visits, (std::vector<base::Time>{now, now}));
  EXPECT_EQ(pages[1].row.id(), a);
  EXPECT_EQ(pages[1].visits, (std::vector<base::Time>{now, since}));
  EXPECT_TRUE(ReadRecentPages(db, since, 0, 10).empty());
  pages = ReadRecentPages(db, since, 1, 0);
  ASSERT_EQ(pages.size(), 1u);
  EXPECT_TRUE(pages.front().visits.empty());
  pages = ReadRecentPages(db, since, 5, 1);
  ASSERT_EQ(pages.size(), 3u);
  for (const auto& entry : pages) {
    EXPECT_EQ(entry.visits, (std::vector<base::Time>{now}));
  }

  // One selected page has a long run of duplicates. The other page needs
  // an older tied visit from before that run, exactly on the lower bound.
  for (int i = 0; i < 256; ++i) {
    add(b, now, visible);
  }
  add(a, now, visible);
  pages = ReadRecentPages(db, since, 2, 3);
  ASSERT_EQ(pages.size(), 2u);
  EXPECT_EQ(pages[0].row.id(), a);
  EXPECT_EQ(pages[0].visits, (std::vector<base::Time>{now, now, since}));
  EXPECT_EQ(pages[1].row.id(), b);
  EXPECT_EQ(pages[1].visits, (std::vector<base::Time>{now, now, now}));
}

}  // namespace
}  // namespace bay
