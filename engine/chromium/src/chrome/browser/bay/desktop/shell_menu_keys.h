// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_SHELL_MENU_KEYS_H_
#define CHROME_BROWSER_BAY_DESKTOP_SHELL_MENU_KEYS_H_

#include "base/functional/callback.h"
#include "base/memory/raw_ref.h"
#include "base/memory/weak_ptr.h"
#include "ui/events/event_handler.h"

namespace nncore {
class ShellMenuModel;
}
namespace views {
class MenuItemView;
}

namespace bay {
// Keys for a running shell popup: alternates follow the held modifiers, and a
// shortcut, hidden equivalents included, chooses its command. A Views menu adds
// a system-priority handler when it starts that consumes every key, and the
// newest handler of a priority runs first. So create this only after RunMenuAt
// returns with the menu still running, and destroy it when the menu closes.
class ShellMenuKeys final : public ui::EventHandler {
 public:
  // `activated` runs after a shortcut chose its command and should close the
  // menu. It may destroy this.
  ShellMenuKeys(nncore::ShellMenuModel& model,
                views::MenuItemView& root,
                base::RepeatingClosure activated);
  ShellMenuKeys(const ShellMenuKeys&) = delete;
  ShellMenuKeys& operator=(const ShellMenuKeys&) = delete;
  ~ShellMenuKeys() override;

  void OnKeyEvent(ui::KeyEvent* event) override;

 private:
  const raw_ref<nncore::ShellMenuModel> model_;
  const raw_ref<views::MenuItemView> root_;
  const base::RepeatingClosure activated_;
  base::WeakPtrFactory<ShellMenuKeys> weak_factory_{this};
};
}  // namespace bay

#endif  // CHROME_BROWSER_BAY_DESKTOP_SHELL_MENU_KEYS_H_
