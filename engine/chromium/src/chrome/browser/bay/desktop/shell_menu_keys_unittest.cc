// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/shell_menu_keys.h"

#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/test/bind.h"
#include "bay/core/nn_shell_menu.h"
#include "testing/gtest/include/gtest/gtest.h"
#include "ui/base/mojom/menu_source_type.mojom.h"
#include "ui/events/event.h"
#include "ui/events/event_constants.h"
#include "ui/events/keycodes/dom/dom_code.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/events/test/event_generator.h"
#include "ui/views/controls/menu/menu_item_view.h"
#include "ui/views/controls/menu/menu_model_adapter.h"
#include "ui/views/controls/menu/menu_runner.h"
#include "ui/views/controls/menu/menu_types.h"
#include "ui/views/test/views_test_base.h"
#include "ui/views/widget/widget.h"

namespace bay {
namespace {
nncore::ShellMenuItem Item(std::string id,
                           std::u16string key,
                           std::vector<std::string> modifiers,
                           bool alternate = false) {
  nncore::ShellMenuItem item;
  item.id = std::move(id);
  item.title = u"Action";
  item.key = std::move(key);
  item.modifiers = std::move(modifiers);
  item.alternate = alternate;
  return item;
}

// The keys run ahead of the menu's own handler while MenuRunner tracks.
class ShellMenuKeysTest : public views::ViewsTestBase {
 protected:
  void SetUp() override {
    views::ViewsTestBase::SetUp();
    owner_ = std::make_unique<views::Widget>();
    owner_->Init(CreateParams(views::Widget::InitParams::CLIENT_OWNS_WIDGET,
                              views::Widget::InitParams::TYPE_POPUP));
    owner_->Show();
    auto hidden = Item("refresh", u"\uf708", {});  // F5.
    hidden.hidden = true;
    nncore::ShellMenuItem more;
    more.id = "more";
    more.title = u"More";
    more.children = std::vector{
        Item("close", u"w", {"control"}),
        Item("closeAll", u"w", {"control", "shift"}, /*alternate=*/true)};
    model_ = std::make_unique<nncore::ShellMenuModel>(
        std::vector{Item("refresh", u"r", {"control"}),
                    Item("forceRefresh", u"r", {"control", "shift"},
                         /*alternate=*/true),
                    hidden, more, Item("capture", u"", {}),
                    Item("capturePortrait", u"", {"alt"},
                         /*alternate=*/true)},
        nncore::ShellMenuActions(),
        base::BindLambdaForTesting(
            [this](nncore::ShellMenuSelection selection) {
              selected_.push_back(selection.id);
            }));
    adapter_ = std::make_unique<views::MenuModelAdapter>(
        &model_->model(), base::BindLambdaForTesting([this] { ++closed_; }));
    auto menu = adapter_->CreateMenu();
    root_ = menu.get();
    runner_ = std::make_unique<views::MenuRunner>(
        std::move(menu), views::MenuRunner::CONTEXT_MENU);
    runner_->RunMenuAt(owner_.get(), nullptr, gfx::Rect(10, 10, 0, 0),
                       views::MenuAnchorPosition::kTopLeft,
                       ui::mojom::MenuSourceType::kMouse);
    ASSERT_TRUE(runner_->IsRunning());
    keys_ = std::make_unique<ShellMenuKeys>(
        *model_, *root_, base::BindLambdaForTesting([this] {
          ++activated_;
          runner_->Cancel();
        }));
    generator_ = std::make_unique<ui::test::EventGenerator>(
        GetContext(), owner_->GetNativeWindow());
  }
  void TearDown() override {
    generator_.reset();
    keys_.reset();
    root_ = nullptr;
    runner_.reset();
    adapter_.reset();
    model_.reset();
    owner_->CloseNow();
    owner_.reset();
    views::ViewsTestBase::TearDown();
  }
  views::MenuItemView* View(size_t index) {
    return root_->GetMenuItemByID(model_->model().GetCommandIdAt(index));
  }
  views::MenuItemView* SubmenuView(size_t index) {
    return root_->GetMenuItemByID(
        model_->model().GetSubmenuModelAt(3)->GetCommandIdAt(index));
  }

  std::unique_ptr<views::Widget> owner_;
  std::unique_ptr<nncore::ShellMenuModel> model_;
  std::unique_ptr<views::MenuModelAdapter> adapter_;
  std::unique_ptr<views::MenuRunner> runner_;
  raw_ptr<views::MenuItemView> root_ = nullptr;
  std::unique_ptr<ShellMenuKeys> keys_;
  std::unique_ptr<ui::test::EventGenerator> generator_;
  std::vector<std::string> selected_;
  int activated_ = 0;
  int closed_ = 0;
};

TEST_F(ShellMenuKeysTest, HeldModifierTogglesAlternatesInPlace) {
  views::MenuItemView* const refresh = View(0);
  views::MenuItemView* const force = View(1);
  views::MenuItemView* const close = SubmenuView(0);
  views::MenuItemView* const close_all = SubmenuView(1);
  ASSERT_TRUE(refresh && force && close && close_all);
  EXPECT_TRUE(refresh->GetVisible());
  EXPECT_FALSE(force->GetVisible());
  generator_->PressKey(ui::VKEY_SHIFT, ui::EF_SHIFT_DOWN);
  EXPECT_TRUE(runner_->IsRunning());
  // The same views: no rebuild under the running controller.
  EXPECT_EQ(View(0), refresh);
  EXPECT_EQ(SubmenuView(1), close_all);
  EXPECT_FALSE(refresh->GetVisible());
  EXPECT_TRUE(force->GetVisible());
  EXPECT_FALSE(close->GetVisible());
  EXPECT_TRUE(close_all->GetVisible());
  generator_->ReleaseKey(ui::VKEY_SHIFT, ui::EF_NONE);
  EXPECT_TRUE(refresh->GetVisible());
  EXPECT_FALSE(force->GetVisible());
  EXPECT_TRUE(close->GetVisible());
  EXPECT_FALSE(close_all->GetVisible());
  // Wayland sends pre-event modifier flags on the modifier key transition.
  generator_->PressKey(ui::VKEY_SHIFT, ui::EF_NONE);
  EXPECT_FALSE(refresh->GetVisible());
  EXPECT_TRUE(force->GetVisible());
  generator_->ReleaseKey(ui::VKEY_SHIFT, ui::EF_SHIFT_DOWN);
  EXPECT_TRUE(refresh->GetVisible());
  EXPECT_FALSE(force->GetVisible());
  EXPECT_TRUE(selected_.empty());
  EXPECT_EQ(closed_, 0);
}

// Windows menus close on Alt unless the keys keep it for its alternates.
TEST_F(ShellMenuKeysTest, AltRevealsAlternatesWithoutClosingTheMenu) {
  views::MenuItemView* const capture = View(4);
  views::MenuItemView* const portrait = View(5);
  ASSERT_TRUE(capture && portrait);
  generator_->PressKey(ui::VKEY_MENU, ui::EF_ALT_DOWN);
  EXPECT_TRUE(runner_->IsRunning());
  EXPECT_FALSE(capture->GetVisible());
  EXPECT_TRUE(portrait->GetVisible());
  generator_->ReleaseKey(ui::VKEY_MENU, ui::EF_NONE);
  EXPECT_TRUE(runner_->IsRunning());
  EXPECT_TRUE(capture->GetVisible());
  EXPECT_FALSE(portrait->GetVisible());
  EXPECT_EQ(closed_, 0);
}

TEST_F(ShellMenuKeysTest, HiddenEquivalentChoosesItsCommand) {
  // Windows WM_CHAR for 't' (0x74 == VKEY_F5) must not spoof F5.
  auto char_event = ui::KeyEvent::FromCharacter(
      u't', ui::VKEY_F5, ui::DomCode::NONE, ui::EF_NONE);
  generator_->Dispatch(&char_event);
  EXPECT_TRUE(selected_.empty());
  EXPECT_TRUE(runner_->IsRunning());
  generator_->PressKey(ui::VKEY_F5, ui::EF_NONE);
  EXPECT_EQ(selected_, std::vector<std::string>{"refresh"});
  EXPECT_EQ(activated_, 1);
  EXPECT_FALSE(runner_->IsRunning());
  EXPECT_EQ(closed_, 1);
}

// Without running first, the menu's handler would close on Control+R.
TEST_F(ShellMenuKeysTest, ControlShortcutsChooseTheirCommands) {
  generator_->PressKey(ui::VKEY_R, ui::EF_CONTROL_DOWN | ui::EF_SHIFT_DOWN);
  EXPECT_EQ(selected_, std::vector<std::string>{"forceRefresh"});
  EXPECT_EQ(activated_, 1);
  EXPECT_FALSE(runner_->IsRunning());
}

TEST_F(ShellMenuKeysTest, UnmatchedKeysReachTheMenu) {
  generator_->PressKey(ui::VKEY_ESCAPE, ui::EF_NONE);
  EXPECT_TRUE(selected_.empty());
  EXPECT_EQ(activated_, 0);
  EXPECT_FALSE(runner_->IsRunning());
  EXPECT_EQ(closed_, 1);
}
}  // namespace
}  // namespace bay
