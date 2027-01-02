// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_GPUI_WINDOW_H_
#define CHROME_BROWSER_BAY_GPUI_GPUI_WINDOW_H_

#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>

#include "base/memory/raw_ptr.h"
#include "base/memory/ref_counted.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/values.h"
#include "bay/core/nn_shell_menu_types.h"
#include "bay/core/public/nncore_gpui_host.h"
#include "chrome/browser/bay/gpui/gpui_input.h"
#include "ui/aura/client/focus_change_observer.h"
#include "ui/aura/client/focus_client.h"
#include "ui/compositor/compositor_animation_observer.h"
#include "ui/events/event_handler.h"
#include "ui/events/event_rewriter.h"
#include "ui/gfx/geometry/size.h"
#include "ui/views/widget/widget_observer.h"

class BrowserWindowInterface;
namespace content {
class WebContents;
}
namespace ui {
class KeyEvent;
class EventSource;
}  // namespace ui
namespace views {
class MenuRunner;
class Widget;
}
namespace ui {
class SimpleMenuModel;
}
namespace bay {
class HostSession;
}

namespace bay::gpui {
class CompositionHost;
class GpuiA11y;
class Host;
class InputView;
class NativeMenuBar;

// The app's reference keeps this handle alive after the native widget closes.
// All methods, references and delegate callbacks are confined to the UI thread.
class HostWindow final : public base::RefCounted<HostWindow>,
                         public views::WidgetObserver,
                         public aura::client::FocusChangeObserver,
                         public ui::EventHandler,
                         public ui::EventRewriter,
                         public ui::CompositorAnimationObserver {
 public:
  HostWindow(Host& host, std::string id, nncore_gpui_window_delegate delegate);
  bool Initialize(BrowserWindowInterface* browser);
  void Detach();
  void Close();
  bool RequestClose();
  void Show(uint32_t flags);
  void Place(const nncore_gpui_window_frame* frame,
             double width,
             double height);
  nncore_gpui_window_state State() const;
  bool Command(uint32_t command);
  void SetTitle(const std::string& title);
  void SetMinimumSize(double width, double height);
  void SetOpacity(float opacity);
  void SetTextInput(const nncore_gpui_text_input& input);
  void SetA11yTree(const std::string& tree_json);
  void SetCursor(uint32_t cursor);
  void RequestFrame();
  bool ReplyKey(uint64_t token, bool handled);
  void DispatchKey(const ui::KeyEvent& event, bool before_page, uint64_t token);
  int Reserve(const nncore_gpui_frame_params& params, uint64_t* token);
  int Submit(uint64_t token, const nncore_gpui_frame& frame);
  bool Cancel(uint64_t token);
  bool AttachPage(uint64_t view, uint64_t lease);
  uint64_t SetLoadingPill(uint64_t view,
                          uint64_t lease,
                          const nncore_gpui_loading_pill* style);
  bool DetachPage(uint64_t view);
  void DetachTransfer(const std::string& key);
  void ReplacePageContents(content::WebContents* old_contents,
                           content::WebContents* new_contents,
                           uint64_t lease);
  bool FocusPage(uint64_t lease);
  bool UnmountPage(uint64_t lease);
  bool live() const { return !!widget_; }
  bool Matches(BrowserWindowInterface* browser) const;
  std::optional<std::string> WindowService(const std::string& method,
                                           const std::string& args);
  const std::string& id() const { return id_; }
  HostSession* session() const { return session_.get(); }
  const nncore_gpui_window_delegate& delegate() const { return delegate_; }

 private:
  friend class base::RefCounted<HostWindow>;
  friend class InputView;
  ~HostWindow() override;
  void Notify(uint32_t events);
  void MarkStateDirty() { state_dirty_ = true; }
  bool NeedsStateSync() const;
  struct PendingPagePointer {
    uint64_t view = 0;
    uint64_t lease = 0;
    base::WeakPtr<content::WebContents> page;
    nncore_gpui_pointer_event value{};
    uint64_t generation = 0;
  };
  void DeliverPagePointer(const PendingPagePointer& event);
  void FlushPendingPageMove(uint64_t token);
  content::WebContents* Page(uint64_t view) const;
  std::optional<uint64_t> HitTest(float x, float y) const;
  void OnKeyEvent(ui::KeyEvent* event) override;
  void OnMouseEvent(ui::MouseEvent* event) override;
  ui::EventDispatchDetails RewriteEvent(
      const ui::Event& event,
      const Continuation continuation) override;
  void OnWidgetDestroying(views::Widget* widget) override;
  void OnWidgetBoundsChanged(views::Widget* widget,
                             const gfx::Rect& bounds) override;
  void OnWidgetActivationChanged(views::Widget* widget, bool active) override;
  void OnWidgetVisibilityChanged(views::Widget* widget, bool visible) override;
  void OnWidgetThemeChanged(views::Widget* widget) override;
  void OnWindowFocused(aura::Window* gained, aura::Window* lost) override;
  void ObserveKeyFocus();
  struct MenuTarget;
  nncore::ShellMenuActions MenuActions();
  void RunMenuAction(const MenuTarget& target, const std::string& selector);
  void MenuChosen(const std::string& generation,
                  nncore::ShellMenuSelection selection);
  base::OnceClosure SaveMenuFocus();
  void InstallMenuBar(const std::vector<nncore::ShellMenuItem>& items,
                      const std::string& generation);
  void FlushPendingMenuBar();
  void RemoveMenuBar();
  void ShowSystemMenu(float x, float y);
  void CancelSystemMenu();
  void ApplyCaption();
  void LayoutContent();
  void DispatchA11yAction(uint64_t node_id, const std::string& action_json);
  void OnA11yModeChanged();
  void OnAnimationStep(base::TimeTicks timestamp) override;
  void OnCompositingShuttingDown(ui::Compositor* compositor) override;
  void StopFrameObservation();
  void ShowHeld();
  struct HeldKey {
    std::unique_ptr<ui::KeyEvent> event;
    Continuation continuation;
    uint64_t focus_epoch;
    bool native_ime = false;
  };

  raw_ptr<Host> host_;
  const std::string id_;
  nncore_gpui_window_delegate delegate_;
  base::WeakPtr<BrowserWindowInterface> browser_;
  // Composition detach must not lose an owned utility's exact native close target.
  base::WeakPtr<BrowserWindowInterface> close_target_;
  gfx::Size minimum_size_;
  raw_ptr<views::Widget> widget_ = nullptr;
  struct PendingMenuBar {
    std::vector<nncore::ShellMenuItem> items;
    std::string generation;
    std::vector<base::DictValue> updates;
  };
  raw_ptr<InputView> root_ = nullptr;
  raw_ptr<NativeMenuBar> menu_bar_ = nullptr;
  std::string menu_generation_;
  std::optional<PendingMenuBar> pending_menu_bar_;
  int menu_event_flags_ = 0;
  std::optional<base::DictValue> caption_;
  std::unique_ptr<ui::SimpleMenuModel> system_menu_model_;
  std::unique_ptr<views::MenuRunner> system_menu_runner_;
  raw_ptr<ui::EventSource> event_source_ = nullptr;
  raw_ptr<ui::Compositor> observing_compositor_ = nullptr;
  std::unique_ptr<HostSession> session_;
  std::unique_ptr<CompositionHost> composition_;
  std::unique_ptr<GpuiA11y> a11y_;
  std::map<uint64_t, uint64_t> pages_;
  HeldKeys<HeldKey> keys_;
  KeyFocus key_focus_;
  base::ScopedObservation<aura::client::FocusClient,
                          aura::client::FocusChangeObserver>
      focus_observation_{this};
  uint64_t text_focus_token_ = 0;
  FramePacer pacer_;
  std::optional<nncore_gpui_window_state> last_state_;
  bool state_dirty_ = true;
  std::optional<PendingPagePointer> pending_page_move_;
  bool pending_page_move_scheduled_ = false;
  uint64_t pending_page_move_token_ = 0;
  uint32_t modifiers_ = 0;
  bool closing_ = false;
  bool fullscreen_ = false;
  bool first_frame_ = false;
  bool detached_ = false;
  base::WeakPtrFactory<HostWindow> weak_factory_{this};
};
}  // namespace bay::gpui

#endif  // CHROME_BROWSER_BAY_GPUI_GPUI_WINDOW_H_
