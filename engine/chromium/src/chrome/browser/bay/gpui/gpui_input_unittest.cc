// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/gpui_input.h"

#include <string>
#include <vector>

#include "bay/core/public/nncore_gpui_host.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "ui/events/event_constants.h"
#include "ui/events/keycodes/keyboard_codes.h"

namespace bay::gpui {
namespace {

// The header's C enumerators are plain ints in C++.
constexpr uint32_t U(int value) {
  return static_cast<uint32_t>(value);
}

struct Key {
  std::string name;
  bool up = false;
};

std::vector<std::pair<std::string, bool>> Drain(HeldKeys<Key>& keys) {
  std::vector<std::pair<std::string, bool>> out;
  while (auto next = keys.Pop([](const Key& key) { return key.up; }))
    out.emplace_back(next->first.name, next->second);
  return out;
}

TEST(GpuiInputTest, ModifiersMapAltGrAsTypingNotAlt) {
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_SHIFT_DOWN | ui::EF_CONTROL_DOWN),
            U(NNCORE_GPUI_MOD_SHIFT | NNCORE_GPUI_MOD_CONTROL));
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_ALT_DOWN), U(NNCORE_GPUI_MOD_ALT));
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_ALT_DOWN | ui::EF_ALTGR_DOWN), 0u);
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_ALT_DOWN | ui::EF_CONTROL_DOWN |
                                    ui::EF_ALTGR_DOWN),
            0u);
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_COMMAND_DOWN),
            U(NNCORE_GPUI_MOD_PLATFORM));
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_CAPS_LOCK_ON),
            U(NNCORE_GPUI_MOD_CAPS_LOCK));
  EXPECT_EQ(ModifiersFromEventFlags(ui::EF_LEFT_MOUSE_BUTTON), 0u);
}

TEST(GpuiInputTest, CompositionKeysReachImeWhileShortcutsStillReachGpui) {
  for (int key : {ui::VKEY_RETURN, ui::VKEY_ESCAPE, ui::VKEY_BACK,
                  ui::VKEY_LEFT, ui::VKEY_RIGHT, ui::VKEY_F10, ui::VKEY_A}) {
    EXPECT_TRUE(ImeOwnsKey(true, key, 0));
    EXPECT_TRUE(ImeOwnsKey(true, key, NNCORE_GPUI_MOD_SHIFT));
    EXPECT_FALSE(ImeOwnsKey(false, key, 0));
    EXPECT_FALSE(ImeOwnsKey(true, key, NNCORE_GPUI_MOD_CONTROL));
    EXPECT_FALSE(ImeOwnsKey(true, key, NNCORE_GPUI_MOD_ALT));
    EXPECT_FALSE(ImeOwnsKey(true, key, NNCORE_GPUI_MOD_PLATFORM));
    EXPECT_FALSE(ImeOwnsKey(true, key, NNCORE_GPUI_MOD_FUNCTION));
  }
  EXPECT_FALSE(ImeOwnsKey(true, ui::VKEY_SHIFT, NNCORE_GPUI_MOD_SHIFT));
  EXPECT_TRUE(ImeOwnsKey(true, ui::VKEY_A,
                        ModifiersFromEventFlags(ui::EF_CONTROL_DOWN |
                                                ui::EF_ALT_DOWN |
                                                ui::EF_ALTGR_DOWN)));
}

TEST(GpuiInputTest, ButtonsPreferLeftThenMiddleThenRight) {
  EXPECT_EQ(ButtonFromEventFlags(0), U(NNCORE_GPUI_BUTTON_NONE));
  EXPECT_EQ(ButtonFromEventFlags(ui::EF_RIGHT_MOUSE_BUTTON),
            U(NNCORE_GPUI_BUTTON_RIGHT));
  EXPECT_EQ(ButtonFromEventFlags(ui::EF_RIGHT_MOUSE_BUTTON |
                                 ui::EF_LEFT_MOUSE_BUTTON),
            U(NNCORE_GPUI_BUTTON_LEFT));
  EXPECT_EQ(ButtonFromEventFlags(ui::EF_BACK_MOUSE_BUTTON),
            U(NNCORE_GPUI_BUTTON_BACK));
  EXPECT_EQ(ButtonFromEventFlags(ui::EF_FORWARD_MOUSE_BUTTON),
            U(NNCORE_GPUI_BUTTON_FORWARD));
}

TEST(GpuiInputTest, HeldKeysWaitForTheirOwnAnswerInOrder) {
  HeldKeys<Key> keys;
  const auto first = keys.Offer({"a"});
  EXPECT_TRUE(keys.Follow({"a-char"}));
  const auto second = keys.Offer({"b"});
  EXPECT_NE(first, second);
  // The second answer alone releases nothing: "a" is still ahead of it.
  EXPECT_TRUE(keys.Answer(second, false));
  EXPECT_TRUE(Drain(keys).empty());
  EXPECT_TRUE(keys.Answer(first, false));
  EXPECT_EQ(Drain(keys), (std::vector<std::pair<std::string, bool>>{
                             {"a", true}, {"a-char", true}, {"b", true}}));
  EXPECT_TRUE(keys.empty());
}

TEST(GpuiInputTest, DeferredKeysCannotResumeAfterFocusChangesOrReactivation) {
  KeyFocus focus;
  struct PendingKey {
    uint64_t epoch;
    bool up;
  };
  HeldKeys<PendingKey> keys;
  const auto token = keys.Offer({focus.epoch(), false});
  keys.Follow({focus.epoch(), true});
  focus.Invalidate();  // A -> B.
  focus.Invalidate();  // B -> A still cannot receive the original A key.
  ASSERT_TRUE(keys.Answer(token, false));
  size_t delivered = 0;
  while (auto next = keys.Pop([](const auto& key) { return key.up; })) {
    if (next->second && focus.CanResume(next->first.epoch, true))
      ++delivered;
  }
  EXPECT_EQ(delivered, 0u);
  const auto current = focus.epoch();
  EXPECT_TRUE(focus.CanResume(current, true));
  EXPECT_FALSE(focus.CanResume(current, false));
  focus.Invalidate();  // Deactivation invalidates even after reactivation.
  EXPECT_FALSE(focus.CanResume(current, true));
}

TEST(GpuiInputTest, HandledKeysDropTheirCharsButNotKeyUps) {
  HeldKeys<Key> keys;
  const auto token = keys.Offer({"k"});
  keys.Follow({"k-char"});
  keys.Follow({"k-up", true});
  EXPECT_TRUE(keys.Answer(token, true));
  EXPECT_EQ(Drain(keys), (std::vector<std::pair<std::string, bool>>{
                             {"k", false}, {"k-up", true}}));
  // Nothing held: a later key goes straight through.
  EXPECT_FALSE(keys.Follow({"later"}));
}

TEST(GpuiInputTest, AMenuConsumedKeyDropsItsCharsUntilTheNextKey) {
  HeldKeys<Key> keys;
  const auto alt_f = keys.Offer({"alt-f"});
  keys.Follow({"f-char"});
  keys.Follow({"f-up", true});
  const auto next = keys.Offer({"g"});
  keys.Follow({"g-char"});
  EXPECT_TRUE(keys.Answer(alt_f, false));
  EXPECT_TRUE(keys.Answer(next, false));
  // GPUI declined Alt+F; the bar took it after Pop returned it for the page.
  auto first = keys.Pop([](const Key& key) { return key.up; });
  ASSERT_TRUE(first);
  EXPECT_EQ(first->first.name, "alt-f");
  EXPECT_TRUE(first->second);
  keys.ConsumeFollowers();
  EXPECT_EQ(Drain(keys), (std::vector<std::pair<std::string, bool>>{
                             {"f-up", true}, {"g", true}, {"g-char", true}}));
}

TEST(GpuiInputTest, LateDuplicateAndClearedAnswersAreRejected) {
  HeldKeys<Key> keys;
  const auto token = keys.Offer({"x"});
  EXPECT_FALSE(keys.Answer(token + 1, true));
  EXPECT_TRUE(keys.Answer(token, false));
  EXPECT_FALSE(keys.Answer(token, true));
  keys.Clear();
  EXPECT_TRUE(keys.empty());
  EXPECT_TRUE(Drain(keys).empty());
  EXPECT_FALSE(keys.Answer(token, false));
  EXPECT_FALSE(keys.Answer(0, false));
}

TEST(GpuiInputTest, FramesFlipBetweenTopLeftAndBottomLeft) {
  const TopLeftRect top_left{100, 50, 800, 600};
  const auto bottom_left = FlipFrame(top_left, 1080);
  EXPECT_DOUBLE_EQ(bottom_left.y, 430);
  const auto back = FlipFrame(bottom_left, 1080);
  EXPECT_DOUBLE_EQ(back.y, 50);
  EXPECT_DOUBLE_EQ(back.x, 100);
  EXPECT_DOUBLE_EQ(FlipFrame({-1440.5, -200.25, 900, 640}, 900).y, 460.25);
}

TEST(GpuiInputTest, FramePacerCoalescesAndShowsOnce) {
  FramePacer pacer;
  EXPECT_FALSE(pacer.Step());
  EXPECT_TRUE(pacer.Request());
  EXPECT_FALSE(pacer.Request());
  EXPECT_TRUE(pacer.Step());
  EXPECT_FALSE(pacer.Step());
  EXPECT_FALSE(pacer.TakeHeldShow());
  pacer.HoldShow(true);
  EXPECT_EQ(pacer.TakeHeldShow(), std::optional<bool>(true));
  EXPECT_FALSE(pacer.TakeHeldShow());
  pacer.HoldShow(false);
  EXPECT_EQ(pacer.TakeHeldShow(), std::optional<bool>(false));
}

}  // namespace
}  // namespace bay::gpui

namespace bay::gpui {
namespace {
TEST(GpuiInputTest, ImeSnapshotUsesAbsoluteUtf16Ranges) {
  ImeSnapshot snapshot;
  nncore_gpui_text_input input{};
  input.has_text = 1;
  input.text_start = 10;
  input.focus_token = 4;
  input.selection_start = 12;
  input.selection_end = 14;
  snapshot.Update(input, u"ab\U0001f642cd");
  EXPECT_EQ(snapshot.Text(12, 14), u"\U0001f642");
  EXPECT_FALSE(snapshot.Text(9, 12));
  EXPECT_FALSE(snapshot.Text(10, 17));
  EXPECT_TRUE(snapshot.Replace(12, 14, u"e\u0301"));
  EXPECT_EQ(snapshot.Text(10, 16), u"abe\u0301cd");
  EXPECT_EQ(snapshot.input.selection_start, 14);
}
TEST(GpuiInputTest, ImeSnapshotsDoNotUndoNewerEditsOrExposeSecureText) {
  ImeSnapshot snapshot;
  nncore_gpui_text_input input{};
  input.has_text = 1;
  input.focus_token = 7;
  input.edit_serial = 3;
  snapshot.Update(input, u"new");
  input.edit_serial = 2;
  snapshot.Update(input, u"old");
  EXPECT_EQ(snapshot.Text(0, 3), u"new");
  input.focus_token = 8;
  input.edit_serial = 0;
  input.has_text = 0;
  snapshot.Update(input, u"");
  EXPECT_FALSE(snapshot.Text(0, 0));
  EXPECT_TRUE(snapshot.Replace(0, 0, u"secret"));
  EXPECT_FALSE(snapshot.Text(0, 6));
  EXPECT_EQ(snapshot.input.selection_end, 6);
}
TEST(GpuiInputTest, WheelStepsFollowTheSystemSetting) {
  EXPECT_FLOAT_EQ(WheelDistance(1, 3, 600), 100);
  EXPECT_FLOAT_EQ(WheelDistance(-2, 6, 600), -400);
  EXPECT_FLOAT_EQ(WheelDistance(0.25f, 3, 600), 25);
  EXPECT_FLOAT_EQ(WheelDistance(1, 0, 600), 0);
  EXPECT_FLOAT_EQ(WheelDistance(-1, 0xffffffff, 600), -600);
}
}  // namespace
}  // namespace bay::gpui
