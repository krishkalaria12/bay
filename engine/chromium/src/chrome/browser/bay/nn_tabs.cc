// Copyright 2026 Bay. Apache-2.0.

//
// Chrome's tab strips, groups included, for a host that shows its own (the
// Mac's NNCoreTabStrip.mm; Windows and Linux have desktop/tab_strip_mirror).
//
//   nn_tabs_watch: every strip as it is now, then, event "tabs.strip"
//     {window, tabs: [{tab, index, active, pinned, group}],
//      groups: [{id, title, color, collapsed}], activePickedOnClose} after
//     every change to a strip (tabs added, removed, moved, activated, pinned,
//     grouped; a group's title, color or collapsed state), synchronously, so
//     the host can tell what caused it; and {window, closed: true} when its
//     Browser goes.
//     window: the Browser's session id; tab: Chrome's tab id (chrome.tabs);
//     group: the TabGroupId token, or null; color: Chrome's color name
//     (grey, blue, red, yellow, green, pink, purple, cyan, orange).
//     activePickedOnClose: the active tab is the one Chrome picked because
//     the active tab left the strip (closed, moved out), not one somebody
//     activated.

#include <algorithm>
#include <iterator>
#include <map>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/bay/nn_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_window/public/browser_collection_observer.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_group_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model_observer.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/tab_groups/tab_group_color.h"
#include "components/tab_groups/tab_group_id.h"
#include "components/tab_groups/tab_group_visual_data.h"
#include "components/tabs/public/tab_group.h"

namespace bay {
namespace {

constexpr const char* kColors[] = {"grey",   "blue",   "red",  "yellow", "green",
                                   "pink",   "purple", "cyan", "orange"};

std::string ColorName(tab_groups::TabGroupColorId color) {
  const int i = static_cast<int>(color);
  return i >= 0 && i < static_cast<int>(std::size(kColors)) ? kColors[i]
                                                            : "grey";
}

std::optional<tab_groups::TabGroupColorId> ColorNamed(const std::string& name) {
  for (size_t i = 0; i < std::size(kColors); ++i) {
    if (name == kColors[i]) {
      return static_cast<tab_groups::TabGroupColorId>(i);
    }
  }
  return std::nullopt;
}

std::optional<tab_groups::TabGroupId> GroupNamed(TabStripModel* model,
                                                 const std::string& token) {
  if (!model->SupportsTabGroups()) {
    return std::nullopt;
  }
  for (const auto& id : model->group_model()->ListTabGroups()) {
    if (id.ToString() == token) {
      return id;
    }
  }
  return std::nullopt;
}

base::DictValue StripOf(BrowserWindowInterface* browser, bool picked_by_close) {
  TabStripModel* model = browser->GetTabStripModel();
  base::ListValue tabs;
  for (int i = 0; i < model->count(); ++i) {
    const std::optional<tab_groups::TabGroupId> group =
        model->GetTabGroupForTab(i);
    tabs.Append(
        base::DictValue()
            .Set("tab", sessions::SessionTabHelper::IdForTab(
                            model->GetWebContentsAt(i))
                            .id())
            .Set("index", i)
            .Set("active", i == model->active_index())
            .Set("pinned", model->IsTabPinned(i))
            .Set("group",
                 group ? base::Value(group->ToString()) : base::Value()));
  }
  base::ListValue groups;
  if (model->SupportsTabGroups()) {
    for (const auto& id : model->group_model()->ListTabGroups()) {
      const tab_groups::TabGroupVisualData* visuals =
          model->group_model()->GetTabGroup(id)->visual_data();
      groups.Append(base::DictValue()
                        .Set("id", id.ToString())
                        .Set("title", base::UTF16ToUTF8(visuals->title()))
                        .Set("color", ColorName(visuals->color()))
                        .Set("collapsed", visuals->is_collapsed()));
    }
  }
  return base::DictValue()
      .Set("window", browser->GetSessionID().id())
      .Set("tabs", std::move(tabs))
      .Set("groups", std::move(groups))
      .Set("activePickedOnClose", picked_by_close);
}

// Reports every Browser's strip after each change to it. Global: a Browser's
// strip is the same whichever profile asked.
class StripWatcher : public BrowserCollectionObserver,
                     public TabStripModelObserver {
 public:
  static StripWatcher& Get() {
    static base::NoDestructor<StripWatcher> watcher;
    return *watcher;
  }

  void Start() {
    if (started_) {
      return;
    }
    started_ = true;
    GlobalBrowserCollection* browsers = GlobalBrowserCollection::GetInstance();
    observation_.Observe(browsers);
    // Every strip as it is now, then every change.
    browsers->ForEach([this](BrowserWindowInterface* browser) {
      Watch(browser);
      Emit("tabs.strip", browser->GetProfile(), StripOf(browser, false));
      return true;
    });
  }

  // BrowserCollectionObserver:
  void OnBrowserCreated(BrowserWindowInterface* browser) override {
    Watch(browser);
  }
  void OnBrowserClosed(BrowserWindowInterface* browser) override {
    TabStripModel* model = browser->GetTabStripModel();
    if (model) {
      model->RemoveObserver(this);
      picked_.erase(model);
    }
    Emit("tabs.strip", browser->GetProfile(),
         base::DictValue()
             .Set("window", browser->GetSessionID().id())
             .Set("closed", true));
  }

  // TabStripModelObserver:
  void OnTabStripModelChanged(
      TabStripModel* model,
      const TabStripModelChange& change,
      const TabStripSelectionChange& selection) override {
    // The active tab Chrome picked because the active one left the strip
    // (closed, or moved to another window), as opposed to one somebody
    // activated; it stays so until the active tab changes again.
    if (selection.active_tab_changed()) {
      picked_[model] = change.type() == TabStripModelChange::kRemoved;
    }
    Report(model);
  }
  void OnTabPinnedStateChanged(tabs::TabInterface* tab, int index) override {
    // The model isn't given: report every strip the tab could be in.
    GlobalBrowserCollection::GetInstance()->ForEach(
        [this, tab](BrowserWindowInterface* browser) {
          TabStripModel* model = browser->GetTabStripModel();
          if (model && model->GetIndexOfTab(tab) != TabStripModel::kNoTab) {
            Report(model);
          }
          return true;
        });
  }
  void TabGroupedStateChanged(TabStripModel* model,
                              std::optional<tab_groups::TabGroupId> old_group,
                              std::optional<tab_groups::TabGroupId> new_group,
                              tabs::TabInterface* tab,
                              int index) override {
    Report(model);
  }
  void OnTabGroupChanged(const TabGroupChange& change) override {
    Report(change.model);
  }

 private:
  friend class base::NoDestructor<StripWatcher>;
  StripWatcher() = default;

  void Watch(BrowserWindowInterface* browser) {
    if (TabStripModel* model = browser->GetTabStripModel()) {
      model->AddObserver(this);
    }
  }

  void Report(TabStripModel* model) {
    if (!model) {
      return;
    }
    BrowserWindowInterface* found = nullptr;
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          if (browser->GetTabStripModel() != model) {
            return true;
          }
          found = browser;
          return false;
        });
    if (found) {
      Emit("tabs.strip", found->GetProfile(), StripOf(found, picked_[model]));
    }
  }

  bool started_ = false;
  std::map<TabStripModel*, bool> picked_;
  base::ScopedObservation<BrowserCollection, BrowserCollectionObserver>
      observation_{this};
};

// The strip's own unpinned tabs among |ids|, as their indices in order (a
// pinned tab can't be in a group).
std::vector<int> IndicesOf(TabStripModel* model, const std::vector<int>& ids) {
  std::vector<int> indices;
  for (int i = 0; i < model->count(); ++i) {
    const int id =
        sessions::SessionTabHelper::IdForTab(model->GetWebContentsAt(i)).id();
    if (std::ranges::contains(ids, id) && !model->IsTabPinned(i)) {
      indices.push_back(i);
    }
  }
  return indices;
}

// Changes what |call| gives of the group's title, color and collapsed state.
void SetVisuals(TabStripModel* model,
                const tab_groups::TabGroupId& group,
                const calls::TabsGroup& call) {
  if (!call.title && !call.color && !call.collapsed) {
    return;
  }
  const tab_groups::TabGroupVisualData* now =
      model->group_model()->GetTabGroup(group)->visual_data();
  const auto color = call.color ? ColorNamed(*call.color) : std::nullopt;
  model->ChangeTabGroupVisuals(
      group, tab_groups::TabGroupVisualData(
                 call.title ? base::UTF8ToUTF16(*call.title) : now->title(),
                 color.value_or(now->color()),
                 call.collapsed.value_or(now->is_collapsed())));
}

}  // namespace
}  // namespace bay

NN_ENGINE_SERVICE(nn_tabs_watch, TabsWatch) {
  bay::StripWatcher::Get().Start();
  call.TakeReply().Ok();
}

NN_ENGINE_SERVICE(nn_tabs_group, TabsGroup) {
  auto reply = call.TakeReply();
  BrowserWindowInterface* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithID(
          SessionID::FromSerializedValue(call->window));
  TabStripModel* model = browser ? browser->GetTabStripModel() : nullptr;
  if (!model || !model->SupportsTabGroups()) {
    return reply.Error("no such window");
  }
  const std::vector<int> indices = bay::IndicesOf(model, call->tabs);
  if (call->group.empty()) {
    if (!indices.empty()) {
      model->RemoveFromGroup(indices);
    }
    return reply.Send({});
  }
  std::optional<tab_groups::TabGroupId> group;
  if (call->group == "new") {
    if (indices.empty()) {
      return reply.Error("no tabs");
    }
    group = model->AddToNewGroup(indices);
  } else {
    group = bay::GroupNamed(model, call->group);
    if (!group) {
      return reply.Error("no such group");
    }
    if (!indices.empty()) {
      model->AddToExistingGroup(indices, *group);
    }
  }
  bay::SetVisuals(model, *group, *call);
  bay::calls::TabsGrouped answer;
  answer.group = group->ToString();
  reply.Send(std::move(answer));
}
