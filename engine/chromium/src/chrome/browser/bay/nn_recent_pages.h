// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_NN_RECENT_PAGES_H_
#define CHROME_BROWSER_BAY_NN_RECENT_PAGES_H_

#include <array>
#include <optional>
#include <unordered_map>
#include <utility>
#include <vector>

#include "base/time/time.h"
#include "components/history/core/browser/history_database.h"

namespace bay {

struct RecentPage {
  history::URLRow row;
  std::vector<base::Time> visits;  // Newest first, reversed for the wire.
};

inline std::vector<RecentPage> ReadRecentPages(history::HistoryDatabase& db,
                                               base::Time since,
                                               size_t max_urls,
                                               size_t max_visits) {
  std::vector<RecentPage> entries;
  if (!max_urls) {
    return {};
  }

  // The first visible visit orders each page. A single time-index cursor
  // keeps ties in Chromium's visit ID order, even across long redirect chains.
  std::unordered_map<history::URLID, size_t> index;
  // Repeated hidden or missing pages should not force a URL lookup per
  // visit. Bound the cache independently of history size. Collisions evict.
  std::array<std::optional<history::URLID>, 64> excluded{};
  size_t full = 0;
  size_t skipped = 0;
  bool need_older = false;
  db.ForEachVisibleVisit(since, std::nullopt, [&](history::URLID id, base::Time time) {
    auto it = index.find(id);
    if (entries.size() == max_urls &&
        (it == index.end() || entries[it->second].visits.size() == max_visits)) {
      // Short sinceMs windows often end here. Allow one unneeded row per
      // pending lookup before switching to the URL index. Repeated visits
      // to pages that already have enough visits count against this too.
      if (++skipped < max_urls - full) {
        return true;
      }
      need_older = true;
      return false;
    }
    if (it == index.end()) {
      auto& rejected = excluded[static_cast<size_t>(id) % excluded.size()];
      if (rejected == id) {
        return true;
      }
      history::URLRow row;
      if (!db.GetURLRow(id, &row) || row.hidden() || !row.url().is_valid()) {
        rejected = id;
        return true;
      }
      it = index.emplace(id, entries.size()).first;
      entries.push_back({std::move(row), {}});
      if (!max_visits) {
        return entries.size() < max_urls;
      }
    }
    auto& times = entries[it->second].visits;
    if (times.size() < max_visits) {
      times.push_back(time);
      if (times.size() == max_visits) {
        ++full;
      }
    }
    return full < max_urls;
  });

  if (need_older) {
    for (RecentPage& entry : entries) {
      if (entry.visits.size() == max_visits) {
        continue;
      }
      // Re-read this page's short prefix too, so identical timestamps
      // remain distinct and sinceMs stays inclusive.
      entry.visits.clear();
      db.ForEachVisibleVisit(since, entry.row.id(), [&](history::URLID, base::Time time) {
        entry.visits.push_back(time);
        return entry.visits.size() < max_visits;
      });
    }
  }
  return entries;
}

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_NN_RECENT_PAGES_H_
