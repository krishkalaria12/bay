// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_NN_SHELL_MENU_H_
#define BAY_CORE_NN_SHELL_MENU_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "base/values.h"
#include "bay/core/nn_shell_menu_types.h"
#include "ui/menus/simple_menu_model.h"

namespace nncore {
// Once-only request settlement, also used when MenuRunner destruction omits
// its close notification. Cleanup and selector dispatch run after tracking
// unwinds. Application command selection remains a legacy string/null value.
class ShellMenuCompletion {
 public:
  ShellMenuCompletion(base::OnceCallback<void(const std::string&)> response,
                      base::OnceClosure done,
                      ShellMenuActions actions);
  ~ShellMenuCompletion();
  bool pending() const { return !response_.is_null(); }
  void Select(ShellMenuSelection selection);
  void Close();
  void Cancel();

 private:
  base::OnceCallback<void(const std::string&)> response_;
  base::OnceClosure done_;
  ShellMenuActions actions_;
  std::optional<ShellMenuSelection> selected_;
};

// One model implementation shared by the shell popup and the desktop menu bar.
// Every occurrence gets a native ID, even when application IDs are duplicated.
class ShellMenuModel final : public ui::SimpleMenuModel::Delegate {
 public:
  ShellMenuModel(std::vector<ShellMenuItem> items,
                 ShellMenuActions actions,
                 base::RepeatingCallback<void(ShellMenuSelection)> selected);
  ~ShellMenuModel() override;
  ui::SimpleMenuModel& model() { return model_; }
  base::ListValue Describe() const;
  // Refresh a cached target snapshot before opening a bar menu. Never query
  // Rust from a delegate call while a native menu is tracking.
  void SetActions(ShellMenuActions actions);
  // Unique equivalents in descriptor order, including disabled/hidden items.
  // Activation resolves collisions to the first currently enabled command.
  std::vector<ui::Accelerator> Accelerators() const;
  // Sets enabled/checked on every occurrence of an application command, hidden
  // ones included, and the title only on occurrences that aren't hidden.
  void Update(const base::DictValue& states);
  // Shows the alternates these held modifiers reveal. Notifies the menu
  // delegate, which rebuilds a Views menu: only while the menu isn't showing.
  void SetModifiers(int event_flags);
  // The same without notifying. Returns each native ID whose visibility
  // changed, with its new visibility, for a showing menu to apply in place: a
  // rebuild would leave an open submenu and the selection on deleted items.
  std::map<int, bool> ApplyModifiers(int event_flags);
  // Alt/Shift flags that reveal at least one shown alternate.
  int AlternateModifiers() const;
  // Includes hidden shortcuts. First enabled occurrence wins a collision.
  bool ActivateAccelerator(const ui::Accelerator& accelerator);
  void DispatchSelection(const ShellMenuSelection& selection) const;

  bool IsCommandIdEnabled(int command_id) const override;
  bool IsCommandIdChecked(int command_id) const override;
  void ExecuteCommand(int command_id, int event_flags) override;

 private:
  struct Command;
  // Consumes `items`, moving each subtree into its submenu.
  void Build(std::vector<ShellMenuItem>& items,
             ui::SimpleMenuModel& model,
             int parent_id);
  base::ListValue Describe(const ui::SimpleMenuModel& model) const;
  ShellMenuActions actions_;
  base::RepeatingCallback<void(ShellMenuSelection)> selected_;
  std::map<int, Command> commands_;
  std::vector<std::unique_ptr<ui::SimpleMenuModel>> submenus_;
  ui::SimpleMenuModel model_;
};
}  // namespace nncore
#endif  // BAY_CORE_NN_SHELL_MENU_H_
