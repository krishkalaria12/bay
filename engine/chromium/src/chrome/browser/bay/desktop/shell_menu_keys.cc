// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/shell_menu_keys.h"

#include <algorithm>
#include <utility>
#include <vector>

#include "bay/core/nn_shell_menu.h"
#include "build/build_config.h"
#include "ui/aura/env.h"
#include "ui/base/accelerators/accelerator.h"
#include "ui/events/event.h"
#include "ui/events/event_constants.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/views/controls/menu/menu_item_view.h"

namespace bay {
namespace {
// Wayland sends pre-event modifier flags on wl_keyboard::key without calling
// KeyEvent::NormalizeFlags(), so apply the modifier key's own transition.
int HeldModifiers(const ui::KeyEvent& event) {
  int flags = event.flags();
  int modifier = 0;
  switch (event.key_code()) {
    case ui::VKEY_SHIFT:
    case ui::VKEY_LSHIFT:
    case ui::VKEY_RSHIFT:
      modifier = ui::EF_SHIFT_DOWN;
      break;
    case ui::VKEY_MENU:
    case ui::VKEY_LMENU:
    case ui::VKEY_RMENU:
      modifier = ui::EF_ALT_DOWN;
      break;
    default:
      return flags;
  }
  return event.type() == ui::EventType::kKeyPressed ? (flags | modifier)
                                                    : (flags & ~modifier);
}
}  // namespace

ShellMenuKeys::ShellMenuKeys(nncore::ShellMenuModel& model,
                             views::MenuItemView& root,
                             base::RepeatingClosure activated)
    : model_(model), root_(root), activated_(std::move(activated)) {
  aura::Env::GetInstance()->AddPreTargetHandler(
      this, ui::EventTarget::Priority::kSystem);
}

ShellMenuKeys::~ShellMenuKeys() {
  aura::Env::GetInstance()->RemovePreTargetHandler(this);
}

void ShellMenuKeys::OnKeyEvent(ui::KeyEvent* event) {
  // Windows WM_CHAR events carry a UTF-16 code unit in key_code(), not a VKEY.
  if (event->is_char())
    return;
  // Toggle the item views in place. A model structure change would make
  // MenuModelAdapter rebuild every item under an open submenu and selection.
  std::vector<views::MenuItemView*> showing;
  for (const auto& [id, visible] :
       model_->ApplyModifiers(HeldModifiers(*event))) {
    auto* item = root_->GetMenuItemByID(id);
    if (!item)
      continue;
    item->SetVisible(visible);
    // A submenu that isn't showing lays itself out when it opens.
    auto* parent = item->GetParentMenuItem();
    if (parent && parent->SubmenuIsShowing() &&
        std::ranges::find(showing, parent) == showing.end())
      showing.push_back(parent);
  }
  const auto alive = weak_factory_.GetWeakPtr();
  // Relayout and reposition. A selection inside a changed menu moves back to
  // it, closing any submenu opened from that menu: AppKit keeps it open.
  for (auto* menu : showing) {
    menu->ChildrenChanged();
    // Accessibility callbacks can close the menu, and with it this.
    if (!alive)
      return;
  }
  if (event->type() != ui::EventType::kKeyPressed)
    return;
#if BUILDFLAG(IS_WIN)
  // MenuController closes a Windows menu on Alt, the key that reveals these.
  if (event->key_code() == ui::VKEY_MENU &&
      (model_->AlternateModifiers() & ui::EF_ALT_DOWN)) {
    event->StopPropagation();
    return;
  }
#endif
  if (!model_->ActivateAccelerator(ui::Accelerator(*event)))
    return;
  event->StopPropagation();
  // Closing the menu destroys this.
  auto activated = activated_;
  activated.Run();
}

}  // namespace bay
