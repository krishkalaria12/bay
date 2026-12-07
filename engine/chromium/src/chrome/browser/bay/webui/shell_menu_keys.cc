// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/shell_menu_keys.h"

#include <algorithm>
#include <utility>
#include <vector>

#include "bay/core/nn_shell_menu.h"
#include "build/build_config.h"
#include "ui/aura/env.h"
#include "ui/base/accelerators/accelerator.h"
#include "ui/events/event.h"
#include "ui/events/keycodes/keyboard_codes.h"
#include "ui/views/controls/menu/menu_item_view.h"

namespace bay {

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
  // Toggle the item views in place. A model structure change would make
  // MenuModelAdapter rebuild every item under an open submenu and selection.
  std::vector<views::MenuItemView*> showing;
  for (const auto& [id, visible] : model_->ApplyModifiers(event->flags())) {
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
