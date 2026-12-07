// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/nn_shell_menu.h"

#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/test/task_environment.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/events/event_constants.h"
#include "ui/gfx/codec/png_codec.h"

namespace nncore {
namespace {
ShellMenuItem Item(std::string id, std::u16string title = u"Action") {
  ShellMenuItem item;
  item.id = std::move(id);
  item.title = std::move(title);
  return item;
}
TEST(ShellMenuModelTest, DescribesActualSeparatorNormalizationAndOptionalIds) {
  ShellMenuItem separator;
  separator.separator = true;
  ShellMenuItem submenu;
  submenu.title = u"Edit";
  submenu.children = std::vector{Item("copy")};
  submenu.role = "help";
  ShellMenuModel menu({separator, submenu, separator, separator, Item("other")},
                      {}, {});
  auto description = menu.Describe();
  ASSERT_EQ(description.size(),
            4u);  // Leading and repeated separators disappear.
  EXPECT_FALSE(description[0].GetDict().contains("id"));
  EXPECT_EQ(*description[0].GetDict().FindString("roleStatus"),
            "unsupported_platform_role");
  ASSERT_EQ(description[0].GetDict().FindList("children")->size(), 1u);
}
TEST(ShellMenuModelTest, UpdatesEveryOccurrenceAndDisabledAncestors) {
  auto first = Item("copy", u"Copy");
  first.key = u"c";
  first.modifiers = {"control"};
  auto hidden = first;
  hidden.hidden = true;
  ShellMenuItem submenu;
  submenu.id = "edit";
  submenu.title = u"Edit";
  submenu.children = std::vector{first, hidden};
  std::vector<std::string> selected;
  ShellMenuModel menu(
      {submenu}, {},
      base::BindRepeating(
          [](std::vector<std::string>* out, ShellMenuSelection choice) {
            out->push_back(choice.id);
          },
          &selected));
  const ui::Accelerator copy(ui::VKEY_C, ui::EF_CONTROL_DOWN);
  EXPECT_TRUE(menu.ActivateAccelerator(copy));
  EXPECT_EQ(selected, std::vector<std::string>{"copy"});
  EXPECT_EQ(menu.Accelerators().size(), 1u);
  menu.Update(base::DictValue().Set("copy", base::DictValue()
                                                .Set("enabled", false)
                                                .Set("checked", true)
                                                .Set("title", "Copied")));
  auto description = menu.Describe();
  const auto* children = description[0].GetDict().FindList("children");
  EXPECT_EQ((*children)[0].GetDict().FindBool("enabled"), false);
  EXPECT_EQ((*children)[1].GetDict().FindBool("enabled"), false);
  EXPECT_EQ((*children)[0].GetDict().FindBool("checked"), true);
  EXPECT_EQ((*children)[1].GetDict().FindBool("checked"), true);
  EXPECT_EQ(*(*children)[0].GetDict().FindString("title"), "Copied");
  EXPECT_EQ(*(*children)[1].GetDict().FindString("title"), "Copy");
  EXPECT_FALSE(menu.ActivateAccelerator(copy));
  menu.Update(base::DictValue()
                  .Set("copy", base::DictValue().Set("enabled", true))
                  .Set("edit", base::DictValue().Set("enabled", false)));
  EXPECT_FALSE(menu.ActivateAccelerator(copy));
  menu.Update(
      base::DictValue().Set("edit", base::DictValue().Set("enabled", true)));
  EXPECT_TRUE(menu.ActivateAccelerator(copy));
}
TEST(ShellMenuModelTest, HiddenEquivalentExecutesAndAlternateReplacesItsBase) {
  auto original = Item("refresh");
  original.key = u"r";
  original.modifiers = {"control"};
  auto alternate = Item("forceRefresh");
  alternate.alternate = true;
  alternate.key = u"r";
  alternate.modifiers = {"ctrl", "option"};
  auto hidden = Item("refresh");
  hidden.hidden = true;
  hidden.key = u"\uf708";  // F5.
  std::string selected;
  ShellMenuModel menu(
      {original, alternate, hidden}, {},
      base::BindRepeating(
          [](std::string* out, ShellMenuSelection choice) { *out = choice.id; },
          &selected));
  EXPECT_TRUE(menu.model().IsVisibleAt(0));
  EXPECT_FALSE(menu.model().IsVisibleAt(1));
  EXPECT_FALSE(menu.model().IsVisibleAt(2));
  const int original_id = menu.model().GetCommandIdAt(0);
  const int alternate_id = menu.model().GetCommandIdAt(1);
  EXPECT_EQ(menu.ApplyModifiers(ui::EF_ALT_DOWN),
            (std::map<int, bool>{{original_id, false}, {alternate_id, true}}));
  EXPECT_TRUE(menu.ApplyModifiers(ui::EF_ALT_DOWN).empty());
  EXPECT_FALSE(menu.model().IsVisibleAt(0));
  EXPECT_TRUE(menu.model().IsVisibleAt(1));
  EXPECT_FALSE(menu.model().IsVisibleAt(2));
  menu.SetModifiers(0);
  EXPECT_TRUE(menu.model().IsVisibleAt(0));
  EXPECT_FALSE(menu.model().IsVisibleAt(1));
  EXPECT_TRUE(menu.ActivateAccelerator(ui::Accelerator(ui::VKEY_F5, 0)));
  EXPECT_EQ(selected, "refresh");
}
TEST(ShellMenuModelTest, AlternatesRevealByExactlyTheModifiersTheyAdd) {
  auto refresh = Item("refresh");
  refresh.key = u"r";
  refresh.modifiers = {"control"};
  auto force = Item("forceRefresh");
  force.alternate = true;
  force.key = u"r";
  force.modifiers = {"control", "shift"};
  auto close = Item("close");
  close.key = u"w";
  close.modifiers = {"command"};  // Unsupported off the Mac, yet shared.
  auto close_all = Item("closeAll");
  close_all.alternate = true;
  close_all.key = u"w";
  close_all.modifiers = {"meta", "alt", "shift"};
  ShellMenuModel menu({refresh, force, close, close_all}, {}, {});
  EXPECT_EQ(menu.AlternateModifiers(), ui::EF_ALT_DOWN | ui::EF_SHIFT_DOWN);
  menu.SetModifiers(ui::EF_SHIFT_DOWN | ui::EF_CONTROL_DOWN);
  EXPECT_FALSE(menu.model().IsVisibleAt(0));
  EXPECT_TRUE(menu.model().IsVisibleAt(1));
  EXPECT_TRUE(menu.model().IsVisibleAt(2));
  EXPECT_FALSE(menu.model().IsVisibleAt(3));
  menu.SetModifiers(ui::EF_ALT_DOWN | ui::EF_SHIFT_DOWN);
  EXPECT_TRUE(menu.model().IsVisibleAt(0));
  EXPECT_FALSE(menu.model().IsVisibleAt(1));
  EXPECT_FALSE(menu.model().IsVisibleAt(2));
  EXPECT_TRUE(menu.model().IsVisibleAt(3));
  menu.SetModifiers(ui::EF_ALT_DOWN);
  EXPECT_TRUE(menu.model().IsVisibleAt(2));
  EXPECT_FALSE(menu.model().IsVisibleAt(3));
  for (const auto& entry : menu.Describe())
    EXPECT_FALSE(entry.GetDict().contains("alternateUnavailable"));
}
TEST(ShellMenuModelTest, DescribesAlternatesThatHeldKeysCannotReveal) {
  auto base = Item("base");
  base.modifiers = {"control", "shift"};
  auto shift = Item("shift");
  shift.modifiers = {"shift"};
  const auto alternate = [](std::string id,
                            std::vector<std::string> modifiers) {
    auto item = Item(std::move(id));
    item.alternate = true;
    item.modifiers = std::move(modifiers);
    return item;
  };
  ShellMenuModel menu(
      {alternate("orphan", {"alt"}), base,
       alternate("drops", {"control", "alt"}),
       alternate("unknown", {"control", "shift", "hyper"}),
       alternate("same", {"control", "shift", "ctrl"}),
       alternate("revealsWithAlt", {"control", "shift", "option"}), shift,
       alternate("addsControl", {"shift", "ctrl"})},
      {}, {});
  auto description = menu.Describe();
  const auto issue = [&](size_t index) {
    const auto* found =
        description[index].GetDict().FindString("alternateUnavailable");
    return found ? *found : std::string();
  };
  EXPECT_EQ(issue(0), "missing_base");
  EXPECT_EQ(issue(2), "drops_primary_modifier");
  EXPECT_EQ(issue(3), "unsupported_modifier");
  EXPECT_EQ(issue(4), "no_reveal_modifier");
  EXPECT_EQ(issue(5), "");
  EXPECT_EQ(issue(7), "unsupported_reveal_modifier");
  EXPECT_EQ(menu.AlternateModifiers(), ui::EF_ALT_DOWN);
  for (int flags : {0, ui::EF_ALT_DOWN, ui::EF_SHIFT_DOWN, ui::EF_CONTROL_DOWN,
                    ui::EF_ALT_DOWN | ui::EF_SHIFT_DOWN}) {
    menu.SetModifiers(flags);
    for (size_t index : {0u, 2u, 3u, 4u, 7u})
      EXPECT_FALSE(menu.model().IsVisibleAt(index)) << flags << index;
  }
}
TEST(ShellMenuModelTest, ShortcutCollisionsChooseFirstEnabledOccurrence) {
  auto first = Item("first");
  first.key = u"c";
  first.modifiers = {"control"};
  first.enabled = false;
  auto second = first;
  second.id = "second";
  second.enabled = true;
  second.hidden = true;
  std::string selected;
  ShellMenuModel menu(
      {first, second}, {},
      base::BindRepeating(
          [](std::string* out, ShellMenuSelection choice) { *out = choice.id; },
          &selected));
  EXPECT_EQ(menu.Accelerators().size(), 1u);
  EXPECT_TRUE(menu.ActivateAccelerator(
      ui::Accelerator(ui::VKEY_C, ui::EF_CONTROL_DOWN)));
  EXPECT_EQ(selected, "second");
  menu.Update(
      base::DictValue().Set("first", base::DictValue().Set("enabled", true)));
  EXPECT_TRUE(menu.ActivateAccelerator(
      ui::Accelerator(ui::VKEY_C, ui::EF_CONTROL_DOWN)));
  EXPECT_EQ(selected, "first");
}
TEST(ShellMenuModelTest, SelectorRequiresAnExplicitAvailableCapturedTarget) {
  auto copy = Item("ignored");
  copy.selector = "copy:";
  auto speech = Item("");
  speech.selector = "startSpeaking:";
  std::optional<ShellMenuSelection> selected;
  ShellMenuModel menu(
      {copy, speech}, {},
      base::BindRepeating(
          [](std::optional<ShellMenuSelection>* out,
             ShellMenuSelection choice) { *out = std::move(choice); },
          &selected));
  EXPECT_FALSE(menu.model().IsEnabledAt(0));
  EXPECT_EQ(*menu.Describe()[0].GetDict().FindString("actionUnavailable"),
            "unbound_target");
  std::vector<std::string> dispatched;
  ShellMenuActions actions;
  actions.available = {"copy:", "startSpeaking:"};
  actions.dispatch = base::BindRepeating(
      [](std::vector<std::string>* out, std::string selector) {
        out->push_back(std::move(selector));
      },
      &dispatched);
  menu.SetActions(std::move(actions));
  EXPECT_TRUE(menu.model().IsEnabledAt(0));
  EXPECT_FALSE(menu.model().IsEnabledAt(1));
  EXPECT_EQ(*menu.Describe()[1].GetDict().FindString("actionUnavailable"),
            "unsupported_selector");
  menu.ExecuteCommand(menu.model().GetCommandIdAt(0), 0);
  ASSERT_TRUE(selected);
  EXPECT_TRUE(selected->id.empty());
  EXPECT_EQ(selected->selector, "copy:");
  EXPECT_TRUE(dispatched.empty());
  menu.DispatchSelection(*selected);
  EXPECT_EQ(dispatched, std::vector<std::string>{"copy:"});
}
TEST(ShellMenuModelTest, BuiltDescriptionsReportEffectiveShortcutAndImage) {
  auto item = Item("zoomIn");
  item.key = u"+";
  item.modifiers = {"control"};
  item.shortcut = u"A stale hint";
  item.swatch = 0xff112233;
  auto unknown = Item("unknown");
  unknown.key = u"not a key";
  unknown.symbol = "does.not.exist";
  auto upper = Item("upper");
  upper.key = u"T";
  upper.modifiers = {"control"};
  ShellMenuModel menu({item, unknown, upper}, {}, {});
  auto description = menu.Describe();
  EXPECT_EQ(description[0].GetDict().FindInt("keyCode"), ui::VKEY_OEM_PLUS);
  EXPECT_EQ(description[0].GetDict().FindInt("modifiers"),
            ui::EF_CONTROL_DOWN | ui::EF_SHIFT_DOWN);
  EXPECT_EQ(description[0].GetDict().FindBool("image"), true);
  EXPECT_FALSE(description[0].GetDict().contains("shortcutHint"));
  EXPECT_EQ(*description[1].GetDict().FindString("shortcutUnavailable"),
            "unsupported_key");
  EXPECT_EQ(*description[1].GetDict().FindString("imageUnavailable"),
            "unsupported_symbol");
  EXPECT_EQ(description[1].GetDict().FindBool("image"), false);
  EXPECT_EQ(description[2].GetDict().FindInt("keyCode"), ui::VKEY_T);
  EXPECT_EQ(description[2].GetDict().FindInt("modifiers"),
            ui::EF_CONTROL_DOWN | ui::EF_SHIFT_DOWN);
  EXPECT_TRUE(menu.ActivateAccelerator(
      ui::Accelerator(ui::VKEY_T, ui::EF_CONTROL_DOWN | ui::EF_SHIFT_DOWN)));
  EXPECT_FALSE(
      menu.ActivateAccelerator(ui::Accelerator(ui::VKEY_T, ui::EF_CONTROL_DOWN)));
}
TEST(ShellMenuModelTest, DecodesOnlyBoundedPngAndNeverFetchesAnImageUrl) {
  SkBitmap bitmap;
  bitmap.allocN32Pixels(1, 1);
  bitmap.eraseColor(SK_ColorRED);
  const auto png = gfx::PNGCodec::EncodeBGRASkBitmap(bitmap, false);
  ASSERT_TRUE(png);
  auto valid = Item("favicon");
  valid.image = "data:image/png;base64," + base::Base64Encode(*png);
  auto huge = valid;
  // The decoder must reject IHDR dimensions before any pixel allocation.
  auto bytes = *png;
  bytes[16] = 0x7f;
  huge.image = "data:image/png;base64," + base::Base64Encode(bytes);
  auto external = Item("external");
  external.image = "https://example.invalid/icon.png";
  auto symbol = Item("folder");
  symbol.symbol = "folder";
  // Nested images decode at each level, from the one moved-in subtree.
  auto inner = valid;
  inner.children = std::vector{valid, huge};
  auto outer = valid;
  outer.children = std::vector{inner};
  ShellMenuModel menu({valid, huge, external, symbol, outer}, {}, {});
  auto description = menu.Describe();
  EXPECT_EQ(description[0].GetDict().FindBool("image"), true);
  EXPECT_EQ(description[1].GetDict().FindBool("image"), false);
  EXPECT_EQ(description[2].GetDict().FindBool("image"), false);
  EXPECT_EQ(description[3].GetDict().FindBool("image"), true);
  EXPECT_EQ(description[4].GetDict().FindBool("image"), true);
  const auto& nested =
      (*description[4].GetDict().FindList("children"))[0].GetDict();
  EXPECT_EQ(nested.FindBool("image"), true);
  const auto& leaves = *nested.FindList("children");
  ASSERT_EQ(leaves.size(), 2u);
  EXPECT_EQ(leaves[0].GetDict().FindBool("image"), true);
  EXPECT_EQ(*leaves[1].GetDict().FindString("imageUnavailable"),
            "unsupported_or_invalid_image");
  // A submenu, even with its subtree moved out, never executes.
  bool chose = false;
  ShellMenuModel chooser(
      {outer}, {},
      base::BindRepeating([](bool* chose, ShellMenuSelection) { *chose = true; },
                          &chose));
  chooser.ExecuteCommand(chooser.model().GetCommandIdAt(0), 0);
  EXPECT_FALSE(chose);
}

TEST(ShellMenuCompletionTest, CancellationSettlesOnceWhenRunnerOmitsClose) {
  base::test::TaskEnvironment tasks;
  int responses = 0, cleanups = 0;
  std::string result;
  {
    ShellMenuCompletion completion(
        base::BindOnce(
            [](int* count, std::string* out, const std::string& wire) {
              ++*count;
              *out = wire;
            },
            &responses, &result),
        base::BindOnce([](int* count) { ++*count; }, &cleanups), {});
    completion.Select({"stale", ""});
    completion.Cancel();  // Parent closes; deleting MenuRunner omits Close.
    completion.Cancel();
    completion.Close();
    EXPECT_FALSE(completion.pending());
    EXPECT_EQ(responses, 1);
    EXPECT_EQ(result, "{\"value\":null}");
    EXPECT_EQ(cleanups, 0);
  }
  tasks.RunUntilIdle();
  EXPECT_EQ(responses, 1);
  EXPECT_EQ(cleanups, 1);
}
TEST(ShellMenuCompletionTest,
     StandardSelectionIsDistinctAndDispatchesAfterClose) {
  base::test::TaskEnvironment tasks;
  std::string result;
  std::vector<std::string> events;
  ShellMenuActions actions;
  actions.available.insert("copy:");
  actions.dispatch = base::BindRepeating(
      [](std::vector<std::string>* out, std::string selector) {
        out->push_back(std::move(selector));
      },
      &events);
  ShellMenuCompletion completion(
      base::BindOnce(
          [](std::string* out, const std::string& wire) { *out = wire; },
          &result),
      base::BindOnce(
          [](std::vector<std::string>* out) { out->push_back("cleanup"); },
          &events),
      std::move(actions));
  completion.Select({"", "copy:"});
  completion.Close();
  EXPECT_TRUE(events.empty());
  auto parsed = base::JSONReader::ReadDict(result, base::JSON_PARSE_RFC);
  ASSERT_TRUE(parsed);
  EXPECT_TRUE(parsed->Find("value")->is_none());
  EXPECT_EQ(*parsed->FindString("selectedSelector"), "copy:");
  completion.Cancel();
  tasks.RunUntilIdle();
  EXPECT_EQ(events, (std::vector<std::string>{"cleanup", "copy:"}));
}
TEST(ShellMenuCompletionTest, NestedResponseLoopCannotRunCleanupEarly) {
  base::test::TaskEnvironment tasks;
  bool cleaned = false;
  ShellMenuCompletion completion(
      base::BindOnce(
          [](base::test::TaskEnvironment* tasks, bool* cleaned,
             const std::string&) {
            tasks->RunUntilIdle();
            EXPECT_FALSE(*cleaned);
          },
          &tasks, &cleaned),
      base::BindOnce([](bool* cleaned) { *cleaned = true; }, &cleaned), {});
  completion.Close();
  EXPECT_FALSE(cleaned);
  tasks.RunUntilIdle();
  EXPECT_TRUE(cleaned);
}
TEST(ShellMenuCompletionTest, ResponseMayDestroyItsOwnerDuringSelection) {
  base::test::TaskEnvironment tasks;
  int responses = 0, cleanups = 0;
  std::unique_ptr<ShellMenuCompletion> completion;
  completion = std::make_unique<ShellMenuCompletion>(
      base::BindOnce(
          [](std::unique_ptr<ShellMenuCompletion>* owner, int* responses,
             const std::string& wire) {
            EXPECT_EQ(wire, "{\"value\":\"chosen\"}");
            ++*responses;
            owner->reset();
          },
          &completion, &responses),
      base::BindOnce([](int* count) { ++*count; }, &cleanups),
      ShellMenuActions());
  completion->Select({"chosen", ""});
  completion->Close();
  EXPECT_FALSE(completion);
  tasks.RunUntilIdle();
  EXPECT_EQ(responses, 1);
  EXPECT_EQ(cleanups, 1);
}
}  // namespace
}  // namespace nncore
