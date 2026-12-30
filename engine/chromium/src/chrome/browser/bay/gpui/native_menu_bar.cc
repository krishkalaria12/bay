// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/native_menu_bar.h"

#include <algorithm>
#include <utility>

#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/raw_ref.h"
#include "base/strings/string_util.h"
#include "base/task/single_thread_task_runner.h"
#include "build/build_config.h"
#include "ui/accessibility/ax_enums.mojom.h"
#include "ui/base/accelerators/accelerator_manager.h"
#include "ui/base/metadata/metadata_header_macros.h"
#include "ui/base/metadata/metadata_impl_macros.h"
#include "ui/base/mojom/menu_source_type.mojom.h"
#include "ui/menus/simple_menu_model.h"
#include "ui/events/event.h"
#include "ui/gfx/canvas.h"
#include "ui/views/accessibility/view_accessibility.h"
#include "ui/views/controls/button/menu_button.h"
#include "ui/views/controls/label.h"
#include "ui/views/controls/menu/menu_item_view.h"
#include "ui/views/controls/menu/menu_model_adapter.h"
#include "ui/views/controls/menu/menu_runner.h"
#include "ui/views/focus/focus_manager.h"
#include "ui/views/layout/box_layout.h"
#include "ui/views/widget/widget.h"

namespace bay::gpui {
namespace {
constexpr bool kUsePopup = BUILDFLAG(IS_LINUX);

class BarButton final : public views::MenuButton {
  METADATA_HEADER(BarButton, views::MenuButton)

 public:
  // The label holds the title in views' accelerator form, "&" before the
  // mnemonic and "&&" for a literal "&".
  BarButton(PressedCallback callback,
            const std::u16string& title,
            size_t mnemonic_index)
      : views::MenuButton(std::move(callback),
                          Prefixed(title, mnemonic_index)) {
    GetViewAccessibility().SetName(title);
    SetMnemonicUnderlined(false);
  }

  void SetMnemonicUnderlined(bool underlined) {
#if BUILDFLAG(IS_WIN)
    label()->SetDrawStringsFlags(underlined ? gfx::Canvas::SHOW_PREFIX
                                            : gfx::Canvas::HIDE_PREFIX);
#else
    using Mode = views::Label::MnemonicMode;
    label()->SetMnemonicMode(underlined ? Mode::kUnderline : Mode::kHide);
#endif
  }

 private:
  static std::u16string Prefixed(const std::u16string& title, size_t index) {
    std::u16string text;
    for (size_t i = 0; i < title.size(); ++i) {
      if (i == index)
        text += u'&';
      if (title[i] == u'&')
        text += u'&';
      text += title[i];
    }
    return text;
  }
};

BEGIN_METADATA(BarButton)
END_METADATA
}  // namespace

class NativeMenuBar::Adapter final : public views::MenuModelAdapter {
 public:
  Adapter(ui::MenuModel* model, NativeMenuBar& bar)
      : MenuModelAdapter(model,
                         base::BindRepeating(&NativeMenuBar::Closed,
                                             bar.weak_factory_.GetWeakPtr())),
        bar_(bar) {}

 private:
  views::MenuItemView* GetSiblingMenu(views::MenuItemView*,
                                     const gfx::Point& point,
                                     views::MenuAnchorPosition* anchor,
                                     bool* mnemonics,
                                     views::MenuButton** button) override {
    *anchor = views::MenuAnchorPosition::kTopLeft;
    *mnemonics = true;
    return bar_->Sibling(point, button);
  }
#if BUILDFLAG(IS_WIN)
  // The Windows bar switches between sibling menus using CEF's callbacks.
  // Linux opens a single popup whose submenus are handled by MenuRunner.
  void OnUnhandledOpenSubmenu(views::MenuItemView*, bool rtl) override {
    bar_->Switch(!rtl);
  }
  void OnUnhandledCloseSubmenu(views::MenuItemView*, bool rtl) override {
    bar_->Switch(rtl);
  }
#endif
  raw_ref<NativeMenuBar> bar_;
};

struct NativeMenuBar::Entry {
  size_t index;
  raw_ptr<BarButton> button;
  std::unique_ptr<Adapter> adapter;
  std::unique_ptr<views::MenuItemView> owned_menu;
  raw_ptr<views::MenuItemView> menu = nullptr;
  char16_t mnemonic = 0;
  size_t mnemonic_index = std::u16string::npos;
};

NativeMenuBar::NativeMenuBar(const std::vector<nncore::ShellMenuItem>& items,
                             ActionFactory actions,
                             Selection selected,
                             SaveFocus save_focus,
                             base::RepeatingClosure on_idle,
                             base::RepeatingClosure on_visibility_changed)
    : actions_(std::move(actions)),
      selected_(std::move(selected)),
      save_focus_(std::move(save_focus)),
      on_idle_(std::move(on_idle)),
      on_visibility_changed_(std::move(on_visibility_changed)) {
  SetLayoutManager(std::make_unique<views::BoxLayout>());
  GetViewAccessibility().SetRole(ax::mojom::Role::kMenuBar);
  GetViewAccessibility().SetName(u"Application menu");
  SetVisible(false);
  model_ = std::make_unique<nncore::ShellMenuModel>(
      items, actions_.Run(),
      base::BindRepeating(&NativeMenuBar::Selected,
                          weak_factory_.GetWeakPtr()));
  auto& model = model_->model();
  for (size_t i = 0; i < model.GetItemCount(); ++i) {
    if (model.GetTypeAt(i) != ui::MenuModel::TYPE_SUBMENU ||
        !model.IsVisibleAt(i))
      continue;
    auto entry = std::make_unique<Entry>();
    entry->index = i;
    const auto title = model.GetLabelAt(i);
    // Titles are literal. Each menu's mnemonic is its first letter no
    // earlier menu took, so Alt+F opens File and Alt+E opens Edit.
    for (size_t pos = 0; pos < title.size(); ++pos) {
      const auto letter = base::ToLowerASCII(title[pos]);
      if (letter < u'a' || letter > u'z' ||
          std::ranges::any_of(entries_, [letter](const auto& other) {
            return other->mnemonic == letter;
          }))
        continue;
      entry->mnemonic = letter;
      entry->mnemonic_index = pos;
      break;
    }
    const size_t index = entries_.size();
    entry->button = AddChildView(std::make_unique<BarButton>(
        base::BindRepeating(
            [](base::WeakPtr<NativeMenuBar> bar, size_t index,
               const ui::Event& event) {
              if (bar)
                bar->Open(index, event.IsKeyEvent());
            },
            weak_factory_.GetWeakPtr(), index),
        title, entry->mnemonic_index));
    entry->button->SetFocusBehavior(FocusBehavior::ALWAYS);
    entry->button->GetViewAccessibility().SetRole(ax::mojom::Role::kMenuItem);
    if (entry->mnemonic)
      entry->button->GetViewAccessibility().SetKeyShortcuts(
          std::string("Alt+") +
          static_cast<char>(base::ToUpperASCII(entry->mnemonic)));
    entries_.push_back(std::move(entry));
  }
}
NativeMenuBar::~NativeMenuBar() {
  if (GetFocusManager())
    GetFocusManager()->UnregisterAccelerators(this);
  weak_factory_.InvalidateWeakPtrs();
  ResetRunner();
}
void NativeMenuBar::AddedToWidget() {
  for (const auto& accelerator : model_->Accelerators())
    GetFocusManager()->RegisterAccelerator(
        accelerator, ui::AcceleratorManager::kNormalPriority, this);
}
void NativeMenuBar::RemovedFromWidget() {
  GetFocusManager()->UnregisterAccelerators(this);
  Cancel();
}
void NativeMenuBar::Update(const base::DictValue& states) {
  // Rebuilding the popup model would invalidate its open submenu or selection.
  if (kUsePopup && tracking()) {
    pending_updates_.Merge(states.Clone());
    return;
  }
  model_->Update(states);
}
base::ListValue NativeMenuBar::Describe() const {
  return model_->Describe();
}
bool NativeMenuBar::CanHandleAccelerators() const {
  return GetWidget() && GetWidget()->IsActive();
}
bool NativeMenuBar::AcceleratorPressed(const ui::Accelerator& accelerator) {
  if (!CanHandleAccelerators() || tracking())
    return false;
  model_->SetActions(actions_.Run());
  return model_->ActivateAccelerator(accelerator);
}
bool NativeMenuBar::tracking() const {
  return runner_ && runner_->IsRunning();
}
nncore::ShellMenuActions NativeMenuBar::Actions() const {
  auto actions = actions_.Run();
  if (entered_)
    actions.available = entered_actions_;
  return actions;
}
void NativeMenuBar::UpdateMnemonics() {
  const bool show = !fullscreen_ && (entered_ || alt_down_ || tracking());
  for (auto& entry : entries_) {
    entry->button->SetMnemonicUnderlined(
        show && entry->mnemonic_index != std::u16string::npos);
  }
}
void NativeMenuBar::UpdateVisibility() {
  const bool visible = !kUsePopup && !fullscreen_ && (entered_ || tracking());
  if (GetVisible() == visible)
    return;
  SetVisible(visible);
  if (on_visibility_changed_)
    on_visibility_changed_.Run();
}
void NativeMenuBar::Enter(std::optional<size_t> submenu) {
  if (kUsePopup) {
    // Alt/F10 opens the application menu. Alt+letter goes straight to its
    // submenu. Neither changes the origin of the composited GPUI frame.
    if (runner_)
      return;
    model_->SetActions(actions_.Run());
    ui::MenuModel* menu = &model_->model();
    if (submenu)
      menu = menu->GetSubmenuModelAt(entries_[*submenu]->index);
    runner_ = std::make_unique<views::MenuRunner>(
        menu, views::MenuRunner::INVOKED_FROM_KEYBOARD |
                  views::MenuRunner::HAS_MNEMONICS |
                  views::MenuRunner::SHOULD_SHOW_MNEMONICS,
        base::BindRepeating(&NativeMenuBar::Closed, weak_factory_.GetWeakPtr()));
    const auto origin = GetWidget()->GetClientAreaBoundsInScreen().origin();
    runner_->RunMenuAt(GetWidget(), nullptr, gfx::Rect(origin, gfx::Size()),
                       views::MenuAnchorPosition::kTopLeft,
                       ui::mojom::MenuSourceType::kKeyboard);
    return;
  }
  if (!entered_) {
    entered_actions_ = actions_.Run().available;
    entered_ = true;
    UpdateVisibility();
    UpdateMnemonics();
    restore_focus_ = save_focus_.Run();
    GetFocusManager()->StoreFocusedView(false);
    navigation_.Select(0);
    entries_[0]->button->RequestFocus();
  }
  if (submenu)
    Open(*submenu, true);
}
void NativeMenuBar::Leave() {
  navigation_.Reset();
  alt_down_ = false;
  const bool was_entered = std::exchange(entered_, false);
  UpdateMnemonics();
  if (was_entered && GetWidget() && GetWidget()->IsActive() &&
      Contains(GetFocusManager()->GetFocusedView())) {
    GetFocusManager()->RestoreFocusedView();
    if (restore_focus_)
      std::move(restore_focus_).Run();
  }
  restore_focus_.Reset();
  UpdateVisibility();
}
void NativeMenuBar::Cancel() {
  pending_selection_.reset();
  switch_to_.reset();
  if (runner_)
    runner_->Cancel();
  Leave();
}
void NativeMenuBar::SetFullscreen(bool fullscreen) {
  if (fullscreen_ == fullscreen)
    return;
  fullscreen_ = fullscreen;
  Cancel();
  UpdateVisibility();
}
void NativeMenuBar::ResetRunner() {
  // MenuRunner owns the active root and every sibling adopted via
  // GetSiblingMenu; clear raw_ptrs before destroying it.
  for (auto& entry : entries_)
    entry->menu = nullptr;
  runner_.reset();
}
void NativeMenuBar::Open(size_t index, bool keyboard) {
  if (index >= entries_.size() || fullscreen_ || tracking())
    return;
  // A preceding closed runner owns every sibling it adopted. Destroy it
  // before adapters or models, after its close callback unwound.
  ResetRunner();
  for (auto& entry : entries_) {
    entry->owned_menu.reset();
    entry->adapter.reset();
    entry->adapter = std::make_unique<Adapter>(
        model_->model().GetSubmenuModelAt(entry->index), *this);
    entry->owned_menu = entry->adapter->CreateMenu();
    entry->menu = entry->owned_menu.get();
  }
  model_->SetActions(Actions());
  navigation_.Select(index);
  auto& entry = *entries_[index];
  int flags = views::MenuRunner::HAS_MNEMONICS;
  if (keyboard)
    flags |= views::MenuRunner::INVOKED_FROM_KEYBOARD |
             views::MenuRunner::SHOULD_SHOW_MNEMONICS;
  runner_ =
      std::make_unique<views::MenuRunner>(std::move(entry.owned_menu), flags);
  UpdateMnemonics();
  runner_->RunMenuAt(GetWidget(), entry.button->button_controller(),
                     entry.button->GetBoundsInScreen(),
                     views::MenuAnchorPosition::kTopLeft,
                     keyboard ? ui::mojom::MenuSourceType::kKeyboard
                              : ui::mojom::MenuSourceType::kMouse);
}
views::MenuItemView* NativeMenuBar::Sibling(const gfx::Point& point,
                                          views::MenuButton** button) {
  for (size_t i = 0; i < entries_.size(); ++i) {
    auto& entry = *entries_[i];
    if (!entry.button->GetBoundsInScreen().Contains(point))
      continue;
    navigation_.Select(i);
    *button = entry.button;
    // MenuRunner adopts sibling roots after GetSiblingMenu returns.
    if (entry.owned_menu)
      return entry.owned_menu.release();
    return entry.menu;
  }
  return nullptr;
}
void NativeMenuBar::Switch(bool forward) {
  switch_to_ = navigation_.Step(entries_.size(), forward);
  if (runner_)
    runner_->Cancel();
}
void NativeMenuBar::Selected(nncore::ShellMenuSelection selection) {
  pending_selection_ = std::move(selection);
  if (!tracking())
    Closed();
}
void NativeMenuBar::Closed() {
  // Never destroy MenuRunner or enter Rust from a native menu delegate stack.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
          [](base::WeakPtr<NativeMenuBar> self) {
            if (!self)
              return;
            self->ResetRunner();
            if (!self->pending_updates_.empty())
              self->model_->Update(std::exchange(self->pending_updates_, {}));
            if (auto next = std::exchange(self->switch_to_, std::nullopt)) {
              self->Open(*next, true);
              return;
            }
            self->Leave();
            auto selection =
                std::exchange(self->pending_selection_, std::nullopt);
            if (selection && self->CanHandleAccelerators()) {
              // Restore the original focus before making a fresh cached
              // availability snapshot. Its dispatcher revalidates that epoch.
              self->model_->SetActions(self->actions_.Run());
              if (!selection->selector.empty())
                self->model_->DispatchSelection(*selection);
              else
                self->selected_.Run(std::move(*selection));
            }
            if (self && !self->tracking() && self->on_idle_) {
              auto idle = self->on_idle_;
              idle.Run();
            }
          }, weak_factory_.GetWeakPtr()));
}
bool NativeMenuBar::HandleKey(const ui::KeyEvent& event) {
  if (!CanHandleAccelerators() || entries_.empty())
    return false;
  if (!kUsePopup || !tracking())
    model_->SetModifiers(event.flags());
  if (tracking()) {
    navigation_.OtherKey();
    return false;  // MenuController owns menu navigation and mnemonics.
  }
  const bool down = event.type() == ui::EventType::kKeyPressed;
  const int flags = event.flags();
  const bool plain = !(flags & (ui::EF_CONTROL_DOWN | ui::EF_ALT_DOWN |
                               ui::EF_COMMAND_DOWN | ui::EF_SHIFT_DOWN |
                               ui::EF_ALTGR_DOWN));
  if (event.key_code() == ui::VKEY_MENU) {
    if (down) {
      const bool solo = !(flags & (ui::EF_CONTROL_DOWN | ui::EF_COMMAND_DOWN |
                                   ui::EF_SHIFT_DOWN | ui::EF_ALTGR_DOWN));
      navigation_.AltDown(solo, event.is_repeat());
      if (solo && !alt_down_) {
        alt_down_ = true;
        UpdateMnemonics();
      }
      return false;
    }
    if (alt_down_) {
      alt_down_ = false;
      UpdateMnemonics();
    }
    if (navigation_.AltUp() && !fullscreen_) {
      entered_ ? Leave() : Enter();
      return true;
    }
    return false;
  }
  if (down)
    navigation_.OtherKey();
  if (down && event.key_code() == ui::VKEY_F10 && plain && !fullscreen_) {
    entered_ ? Leave() : Enter();
    return true;
  }
  if (down && entered_ && event.key_code() == ui::VKEY_ESCAPE) {
    Leave();
    return true;
  }
  if (down && entered_ && (event.key_code() == ui::VKEY_LEFT ||
                           event.key_code() == ui::VKEY_RIGHT)) {
    const auto index = navigation_.Step(entries_.size(),
                                       event.key_code() == ui::VKEY_RIGHT);
    entries_[index]->button->RequestFocus();
    return true;
  }
  if (down && entered_ && (event.key_code() == ui::VKEY_DOWN ||
                           event.key_code() == ui::VKEY_RETURN)) {
    Open(navigation_.selected().value_or(0), true);
    return true;
  }
  if (!down)
    return false;
  // A command's key comes before a menu's mnemonic, as Windows translates
  // accelerators before WM_SYSCHAR: Settings may bind Alt+letter.
  const ui::Accelerator accelerator(event);
  const auto registered = model_->Accelerators();
  if (std::ranges::find(registered, accelerator) != registered.end()) {
    if (entered_)
      Leave();
    if (GetFocusManager()->ProcessAccelerator(accelerator))
      return true;
  }
  if (fullscreen_ ||
      !(entered_ || ((flags & ui::EF_ALT_DOWN) &&
                     !(flags & (ui::EF_CONTROL_DOWN | ui::EF_ALTGR_DOWN |
                                ui::EF_COMMAND_DOWN)))))
    return false;
  const auto key = base::ToLowerASCII(event.GetUnmodifiedText());
  for (size_t i = 0; key && i < entries_.size(); ++i) {
    if (entries_[i]->mnemonic == key) {
      Enter(i);
      return true;
    }
  }
  return false;
}

BEGIN_METADATA(NativeMenuBar)
END_METADATA
}  // namespace bay::gpui
