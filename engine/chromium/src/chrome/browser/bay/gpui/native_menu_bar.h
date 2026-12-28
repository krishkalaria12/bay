// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_NATIVE_MENU_BAR_H_
#define CHROME_BROWSER_BAY_GPUI_NATIVE_MENU_BAR_H_

#include <memory>
#include <optional>
#include <vector>

#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/values.h"
#include "bay/core/nn_shell_menu.h"
#include "chrome/browser/bay/gpui/menu_navigation.h"
#include "ui/base/accelerators/accelerator.h"
#include "ui/base/metadata/metadata_header_macros.h"
#include "ui/views/view.h"

namespace views {
class MenuButton;
class MenuItemView;
class MenuRunner;
}  // namespace views

namespace bay::gpui {
// Windows reveals the bar on keyboard activation. Linux uses a popup so the
// GPUI viewport stays fixed. Both register the same window accelerators.
class NativeMenuBar final : public views::View {
  METADATA_HEADER(NativeMenuBar, views::View)

 public:
  using ActionFactory = base::RepeatingCallback<nncore::ShellMenuActions()>;
  using Selection = base::RepeatingCallback<void(nncore::ShellMenuSelection)>;
  using SaveFocus = base::RepeatingCallback<base::OnceClosure()>;
  NativeMenuBar(const std::vector<nncore::ShellMenuItem>& items,
                ActionFactory actions,
                Selection selected,
                SaveFocus save_focus,
                base::RepeatingClosure on_idle = {},
                base::RepeatingClosure on_visibility_changed = {});
  ~NativeMenuBar() override;
  void Update(const base::DictValue& states);
  base::ListValue Describe() const;
  bool HandleKey(const ui::KeyEvent& event);
  void Cancel();
  void SetFullscreen(bool fullscreen);
  bool tracking() const;
  // The bar holds Views focus and takes keys before GPUI.
  bool entered() const { return entered_; }

 private:
  class Adapter;
  struct Entry;
  void AddedToWidget() override;
  void RemovedFromWidget() override;
  bool AcceleratorPressed(const ui::Accelerator& accelerator) override;
  bool CanHandleAccelerators() const override;
  void Enter(std::optional<size_t> submenu = std::nullopt);
  void Leave();
  void Open(size_t index, bool keyboard);
  // The actions for the focus now, or for the one the bar took it from.
  nncore::ShellMenuActions Actions() const;
  void UpdateMnemonics();
  void UpdateVisibility();
  void ResetRunner();
  void Switch(bool forward);
  void Closed();
  void Selected(nncore::ShellMenuSelection selection);
  views::MenuItemView* Sibling(const gfx::Point& point,
                               views::MenuButton** button);

  ActionFactory actions_;
  Selection selected_;
  SaveFocus save_focus_;
  base::RepeatingClosure on_idle_;
  base::RepeatingClosure on_visibility_changed_;
  base::OnceClosure restore_focus_;
  // What the focused editor could do as the bar took its focus.
  decltype(nncore::ShellMenuActions::available) entered_actions_;
  std::unique_ptr<nncore::ShellMenuModel> model_;
  std::vector<std::unique_ptr<Entry>> entries_;
  std::unique_ptr<views::MenuRunner> runner_;
  base::DictValue pending_updates_;
  std::optional<nncore::ShellMenuSelection> pending_selection_;
  std::optional<size_t> switch_to_;
  MenuNavigation navigation_;
  bool entered_ = false;
  bool alt_down_ = false;
  bool fullscreen_ = false;
  base::WeakPtrFactory<NativeMenuBar> weak_factory_{this};
};
}  // namespace bay::gpui
#endif
