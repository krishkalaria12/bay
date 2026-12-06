// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/gpui_window.h"

#include <algorithm>
#include <cmath>
#include "base/json/json_writer.h"
#include "base/memory/raw_ref.h"
#include "ui/base/metadata/metadata_header_macros.h"
#include "ui/base/metadata/metadata_impl_macros.h"
#include <utility>

#include "base/functional/bind.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/bay/gpui/composition_host.h"
#include "chrome/browser/bay/gpui/gpui_host.h"
#include "chrome/browser/bay/webui/host_session.h"
#include "chrome/browser/bay/webui/window_placement.h"
#include "chrome/browser/bay/webui/window_registry.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#include "components/input/native_web_keyboard_event.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/web_contents.h"
#include "ui/aura/window.h"
#include "ui/base/ime/input_method.h"
#include "ui/compositor/compositor.h"
#include "ui/display/screen.h"
#include "ui/events/event.h"
#include "ui/gfx/geometry/rect_conversions.h"
#include "ui/native_theme/native_theme.h"
#include "ui/views/controls/textfield/textfield.h"
#include "ui/views/layout/fill_layout.h"
#include "ui/views/widget/widget.h"

#include "chrome/browser/bay/gpui/app/buildflags.h"

#if BUILDFLAG(BAY_GPUI_RUNTIME)
namespace bay::gpui {
namespace {
nncore_gpui_str Borrow(const std::string& value) { return {value.data(), value.size()}; }
double PrimaryHeight() {
  auto* screen = display::Screen::Get();
  return screen ? screen->GetPrimaryDisplay().bounds().height() : 0;
}
}

// Textfield supplies the platform's TextInputClient registration and native IME
// bookkeeping. GPUI owns the actual text and paints it. Composition/commit and
// caret operations cross the ABI; no Chromium text is painted in this view.
class InputView final : public views::Textfield {
 public:
  METADATA_HEADER(InputView, views::Textfield)
 public:
  explicit InputView(HostWindow& owner) : owner_(owner) {
    SetBorder(nullptr);
    SetBackground(nullptr);
    SetAccessibleName(u"Bay");
    SetLayoutManager(std::make_unique<views::FillLayout>());
  }
  void OnPaint(gfx::Canvas*) override {}
  bool OnMousePressed(const ui::MouseEvent& event) override {
    RequestFocus();
    Pointer(event, NNCORE_GPUI_POINTER_DOWN);
    return true;
  }
  void OnMouseReleased(const ui::MouseEvent& event) override { Pointer(event, NNCORE_GPUI_POINTER_UP); }
  bool OnMouseDragged(const ui::MouseEvent& event) override { Pointer(event, NNCORE_GPUI_POINTER_MOVE); return true; }
  void OnMouseMoved(const ui::MouseEvent& event) override { Pointer(event, NNCORE_GPUI_POINTER_MOVE); }
  void OnMouseExited(const ui::MouseEvent& event) override { Pointer(event, NNCORE_GPUI_POINTER_EXIT); }
  bool OnMouseWheel(const ui::MouseWheelEvent& event) override {
    nncore_gpui_wheel_event value{};
    value.struct_size = sizeof(value);
    value.modifiers = ModifiersFromEventFlags(event.flags());
    value.x = event.x(); value.y = event.y();
    value.delta_x = static_cast<float>(event.x_offset()) / ui::MouseWheelEvent::kWheelDelta;
    value.delta_y = static_cast<float>(event.y_offset()) / ui::MouseWheelEvent::kWheelDelta;
    value.unit = NNCORE_GPUI_WHEEL_LINES;
    owner_->delegate_.wheel(owner_->delegate_.context, &value);
    return true;
  }
  void OnScrollEvent(ui::ScrollEvent* event) override {
    nncore_gpui_wheel_event value{};
    value.struct_size = sizeof(value);
    value.modifiers = ModifiersFromEventFlags(event->flags());
    value.x = event->x(); value.y = event->y();
    value.delta_x = event->x_offset(); value.delta_y = event->y_offset();
    value.unit = NNCORE_GPUI_WHEEL_PIXELS;
    value.phase = NNCORE_GPUI_PHASE_MOVED;
    owner_->delegate_.wheel(owner_->delegate_.context, &value);
    event->SetHandled();
  }
  void SetCompositionText(const ui::CompositionText& composition) override {
    composition_ = composition.text;
    const auto text = base::UTF16ToUTF8(composition.text);
    owner_->delegate_.ime_composition(owner_->delegate_.context, Borrow(text),
        composition.selection.start(), composition.selection.end());
  }
  size_t ConfirmCompositionText(bool) override {
    const auto count = composition_.size();
    const auto text = base::UTF16ToUTF8(std::exchange(composition_, {}));
    owner_->delegate_.ime_commit(owner_->delegate_.context, Borrow(text));
    return count;
  }
  void ClearCompositionText() override {
    composition_.clear();
    owner_->delegate_.ime_composition(owner_->delegate_.context, {nullptr, 0}, -1, -1);
  }
  bool HasCompositionText() const override { return !composition_.empty(); }
  void InsertText(const std::u16string& text, InsertTextCursorBehavior) override {
    composition_.clear();
    const auto utf8 = base::UTF16ToUTF8(text);
    owner_->delegate_.ime_commit(owner_->delegate_.context, Borrow(utf8));
  }
  void InsertChar(const ui::KeyEvent& event) override { owner_->DispatchKey(event, false); }
  gfx::Rect GetCaretBounds() const override {
    gfx::Point origin(input_.caret.x, input_.caret.y);
    views::View::ConvertPointToScreen(this, &origin);
    return {origin, gfx::Size(std::ceil(input_.caret.width), std::ceil(input_.caret.height))};
  }
  ui::TextInputType GetTextInputType() const override {
    switch (input_.type) {
      case NNCORE_GPUI_TEXT_INPUT_TEXT: return ui::TEXT_INPUT_TYPE_TEXT;
      case NNCORE_GPUI_TEXT_INPUT_PASSWORD: return ui::TEXT_INPUT_TYPE_PASSWORD;
      case NNCORE_GPUI_TEXT_INPUT_URL: return ui::TEXT_INPUT_TYPE_URL;
      case NNCORE_GPUI_TEXT_INPUT_SEARCH: return ui::TEXT_INPUT_TYPE_SEARCH;
      default: return ui::TEXT_INPUT_TYPE_NONE;
    }
  }
  void Configure(const nncore_gpui_text_input& input) {
    input_ = input;
    if (auto* ime = GetInputMethod()) {
      ime->OnTextInputTypeChanged(this);
      ime->OnCaretBoundsChanged(this);
    }
  }
 private:
  void Pointer(const ui::MouseEvent& event, uint32_t kind) {
    nncore_gpui_pointer_event value{};
    value.struct_size = sizeof(value); value.kind = kind;
    value.button = ButtonFromEventFlags(kind == NNCORE_GPUI_POINTER_MOVE ? event.flags() : event.changed_button_flags());
    value.click_count = event.GetClickCount();
    value.modifiers = ModifiersFromEventFlags(event.flags());
    value.x = event.x(); value.y = event.y();
    owner_->delegate_.pointer(owner_->delegate_.context, &value);
  }
  const raw_ref<HostWindow> owner_;
  nncore_gpui_text_input input_{};
  std::u16string composition_;
};

BEGIN_METADATA(InputView)
END_METADATA

HostWindow::HostWindow(Host& host, std::string id, nncore_gpui_window_delegate delegate)
    : host_(&host), id_(std::move(id)), delegate_(delegate) {}
HostWindow::~HostWindow() { Detach(); }
bool HostWindow::Initialize(BrowserWindowInterface* browser) {
  auto* shell = WebUIBrowserWindow::FromBrowser(browser);
  if (!shell || !shell->widget()) return false;
  browser_ = browser->GetWeakPtr();
  widget_ = shell->widget();
  widget_->AddObserver(this);
  widget_->GetNativeWindow()->AddPreTargetHandler(this);
  auto* parent = widget_->GetClientContentsView();
  parent->SetLayoutManager(std::make_unique<views::FillLayout>());
  root_ = parent->AddChildView(std::make_unique<InputView>(*this));
  root_->SetBoundsRect(parent->GetLocalBounds());
  session_ = std::make_unique<HostSession>(HostContext::ForWindow(*browser));
  session_->SetEventSink(base::BindRepeating(
      [](base::WeakPtr<Host> host, const char* module, const char* event, base::Value value) {
        if (host) host->Emit(module, event, base::WriteJson(value).value_or("null"));
      }, host_->GetWeakPtr()));
  composition_ = std::make_unique<CompositionHost>(root_,
      base::BindRepeating([](base::WeakPtr<HostWindow> self, uint64_t view) -> content::WebContents* { return self ? self->Page(view) : nullptr; }, weak_factory_.GetWeakPtr()),
      base::BindRepeating([](base::WeakPtr<HostWindow> self, gfx::PointF point) -> std::optional<uint64_t> {
        return self ? self->HitTest(point.x(), point.y()) : std::nullopt;
      }, weak_factory_.GetWeakPtr()),
      base::BindRepeating([](base::WeakPtr<HostWindow> self, uint64_t view) {
        if (self && !self->detached_)
          self->delegate_.page_focused(self->delegate_.context, view);
      }, weak_factory_.GetWeakPtr()));
  composition_->SetFrameReadyCallback(base::BindRepeating([](base::WeakPtr<HostWindow> self) {
    if (self && !self->detached_) self->delegate_.frame_ready(self->delegate_.context);
  }, weak_factory_.GetWeakPtr()));
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
  return true;
}
void HostWindow::Detach() {
  if (detached_) return;
  detached_ = true;
  weak_factory_.InvalidateWeakPtrs();
  StopFrameObservation();
  if (widget_) {
    widget_->GetNativeWindow()->RemovePreTargetHandler(this);
    widget_->RemoveObserver(this);
  }
  composition_.reset();
  keys_.Clear();
  pages_.clear();
  session_.reset();
  if (root_ && root_->parent()) root_->parent()->RemoveChildViewT(root_.get());
  root_ = nullptr; widget_ = nullptr; browser_ = {};
  host_->WindowDetached(this);
  delegate_.detached(delegate_.context);
}
void HostWindow::Close() {
  if (detached_) return;
  closing_ = true;
  auto browser = browser_;
  Detach();
  if (browser) WindowRegistry::Get().Close(id_);
}
bool HostWindow::Matches(BrowserWindowInterface* browser) const { return browser_.get() == browser; }
bool HostWindow::RequestClose() {
  if (closing_ || detached_) return false;
  Notify(NNCORE_GPUI_WINDOW_EVENT_CLOSE_REQUEST);
  return true;
}
void HostWindow::Show(uint32_t flags) {
  if (!widget_) return;
  const bool focus = flags & NNCORE_GPUI_SHOW_FOCUS;
  if ((flags & NNCORE_GPUI_SHOW_AFTER_FIRST_FRAME) && !first_frame_) {
    pacer_.HoldShow(focus);
    RequestFrame();
    return;
  }
  if (focus) widget_->Show(); else widget_->ShowInactive();
}
void HostWindow::Place(const nncore_gpui_window_frame* frame, double width, double height) {
  if (!widget_) return;
  if (frame) {
    auto rect = FlipFrame({frame->x, frame->y, frame->width, frame->height}, PrimaryHeight());
    if (GlobalWindowCoordinates() && frame->has_origin)
      widget_->SetBounds(gfx::Rect(rect.x, rect.y, rect.width, rect.height));
    else widget_->SetSize(gfx::Size(rect.width, rect.height));
  } else if (width > 0 && height > 0) widget_->CenterWindow(gfx::Size(width, height));
}
nncore_gpui_window_state HostWindow::State() const {
  nncore_gpui_window_state state{};
  state.struct_size = sizeof(state);
  if (!widget_) return state;
  auto bounds = widget_->GetWindowBoundsInScreen();
  auto frame = FlipFrame({double(bounds.x()), double(bounds.y()), double(bounds.width()), double(bounds.height())}, PrimaryHeight());
  const bool global = GlobalWindowCoordinates();
  state.frame = {global ? frame.x : 0, global ? frame.y : 0, frame.width, frame.height, global};
  state.content_width = root_->width(); state.content_height = root_->height();
  state.scale_factor = widget_->GetCompositor()->device_scale_factor();
  state.flags = (widget_->IsActive() ? NNCORE_GPUI_WINDOW_ACTIVE : 0) |
      (widget_->IsVisible() ? NNCORE_GPUI_WINDOW_VISIBLE : 0) |
      (widget_->IsMaximized() ? NNCORE_GPUI_WINDOW_MAXIMIZED : 0) |
      (widget_->IsMinimized() ? NNCORE_GPUI_WINDOW_MINIMIZED : 0) |
      (widget_->IsFullscreen() ? NNCORE_GPUI_WINDOW_FULLSCREEN : 0) |
      (widget_->GetNativeTheme()->preferred_color_scheme() == ui::NativeTheme::PreferredColorScheme::kDark ? NNCORE_GPUI_WINDOW_DARK : 0) |
      (widget_->GetZOrderLevel() != ui::ZOrderLevel::kNormal ? NNCORE_GPUI_WINDOW_ON_TOP : 0);
  if (auto* screen = display::Screen::Get()) {
    auto cursor = screen->GetCursorScreenPoint();
    views::View::ConvertPointFromScreen(root_, &cursor);
    state.mouse_x = cursor.x(); state.mouse_y = cursor.y();
    if (root_->GetLocalBounds().Contains(cursor)) state.flags |= NNCORE_GPUI_WINDOW_HOVERED;
  }
  return state;
}
bool HostWindow::Command(uint32_t command) {
  if (!widget_) return false;
  switch (command) {
    case NNCORE_GPUI_COMMAND_ACTIVATE: widget_->Activate(); break;
    case NNCORE_GPUI_COMMAND_MINIMIZE: widget_->Minimize(); break;
    case NNCORE_GPUI_COMMAND_TOGGLE_MAXIMIZE: if (widget_->IsMaximized()) widget_->Restore(); else widget_->Maximize(); break;
    case NNCORE_GPUI_COMMAND_TOGGLE_FULLSCREEN: widget_->SetFullscreen(!widget_->IsFullscreen()); break;
    case NNCORE_GPUI_COMMAND_RESTORE: widget_->Restore(); break;
    case NNCORE_GPUI_COMMAND_TOGGLE_ON_TOP: widget_->SetZOrderLevel(widget_->GetZOrderLevel() == ui::ZOrderLevel::kNormal ? ui::ZOrderLevel::kFloatingWindow : ui::ZOrderLevel::kNormal); break;
    case NNCORE_GPUI_COMMAND_FOCUS_CONTENT: root_->RequestFocus(); break;
    default: return false;
  }
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
  return true;
}
void HostWindow::SetTitle(const std::string& title) { if (widget_) WindowRegistry::Get().SetTitle(id_, title); }
void HostWindow::SetOpacity(float opacity) { if (widget_) widget_->SetOpacity(std::clamp(opacity, 0.f, 1.f)); }
void HostWindow::SetTextInput(const nncore_gpui_text_input& input) { if (root_) root_->Configure(input); }
void HostWindow::RequestFrame() {
  if (!widget_ || !pacer_.Request()) return;
  observing_compositor_ = widget_->GetCompositor();
  observing_compositor_->AddAnimationObserver(this);
}
void HostWindow::StopFrameObservation() {
  if (observing_compositor_) observing_compositor_->RemoveAnimationObserver(this);
  observing_compositor_ = nullptr;
}
void HostWindow::OnAnimationStep(base::TimeTicks) {
  StopFrameObservation();
  if (!detached_ && pacer_.Step()) delegate_.frame(delegate_.context);
}
void HostWindow::OnCompositingShuttingDown(ui::Compositor*) { StopFrameObservation(); Detach(); }
void HostWindow::Notify(uint32_t events) {
  if (detached_) return;
  auto state = State(); delegate_.state(delegate_.context, events, &state);
}
void HostWindow::OnWidgetDestroying(views::Widget*) {
  Notify(NNCORE_GPUI_WINDOW_EVENT_CLOSED);
  Detach();
}
void HostWindow::OnWidgetBoundsChanged(views::Widget*, const gfx::Rect&) { Notify(NNCORE_GPUI_WINDOW_EVENT_STATE | NNCORE_GPUI_WINDOW_EVENT_FRAME); }
void HostWindow::OnWidgetActivationChanged(views::Widget*, bool active) { Notify(NNCORE_GPUI_WINDOW_EVENT_STATE | (active ? NNCORE_GPUI_WINDOW_EVENT_FOCUS : 0)); }
void HostWindow::OnWidgetVisibilityChanged(views::Widget*, bool) { Notify(NNCORE_GPUI_WINDOW_EVENT_STATE); }
std::optional<uint64_t> HostWindow::HitTest(float x, float y) const {
  uint64_t id = 0;
  if (!detached_ && delegate_.hit_test(delegate_.context, x, y, &id)) return id;
  return std::nullopt;
}
content::WebContents* HostWindow::Page(uint64_t view) const {
  const auto it = pages_.find(view);
  return session_ && it != pages_.end() ? session_->PageForLease(it->second) : nullptr;
}
bool HostWindow::AttachPage(uint64_t view, uint64_t lease) {
  if (!session_ || !session_->PageForLease(lease)) return false;
  for (const auto& [id, current] : pages_) if (id != view && current == lease) return false;
  pages_[view] = lease; return true;
}
bool HostWindow::DetachPage(uint64_t view) { return pages_.erase(view) != 0; }
bool HostWindow::FocusPage(uint64_t lease) {
  for (const auto& [view, current] : pages_) if (current == lease) return composition_ && composition_->FocusPage(view);
  return false;
}
bool HostWindow::UnmountPage(uint64_t lease) {
  if (!session_) return false;
  host_->CancelPage(this, lease);
  std::erase_if(pages_, [lease](const auto& page) { return page.second == lease; });
  keys_.Clear();
  return session_->UnmountPage(lease);
}
int HostWindow::Reserve(const nncore_gpui_frame_params& params, uint64_t* token) {
  if (!composition_) return NNCORE_GPUI_RESERVE_UNAVAILABLE;
  const auto result = composition_->ReserveFrame({params.generation, params.pixel_width, params.pixel_height, params.scale_factor});
  *token = result.token;
  switch (result.status) {
    case ReserveStatus::kReady: return NNCORE_GPUI_RESERVE_READY;
    case ReserveStatus::kDeferred: return NNCORE_GPUI_RESERVE_DEFERRED;
    case ReserveStatus::kUnavailable: return NNCORE_GPUI_RESERVE_UNAVAILABLE;
  }
}
int HostWindow::Submit(uint64_t token, const nncore_gpui_frame& frame) {
  if (!composition_ || composition_->SubmitReservedFrame(token, frame) != ReservedSubmitResult::kAccepted) return NNCORE_GPUI_SUBMIT_TERMINAL;
  first_frame_ = true;
  if (auto focus = pacer_.TakeHeldShow()) Show(*focus ? NNCORE_GPUI_SHOW_FOCUS : 0);
  return NNCORE_GPUI_SUBMIT_ACCEPTED;
}
bool HostWindow::Cancel(uint64_t token) { return composition_ && composition_->CancelReservation(token); }
void HostWindow::DispatchKey(const ui::KeyEvent& event, bool before_page) {
  const auto key = KeyName(event.key_code());
  const auto text = event.GetText() ? base::UTF16ToUTF8(std::u16string(1, event.GetText())) : std::string();
  nncore_gpui_key_event value{};
  value.struct_size = sizeof(value);
  value.kind = IsModifierKey(event.key_code()) ? NNCORE_GPUI_KEY_MODIFIERS : event.type() == ui::EventType::kKeyReleased ? NNCORE_GPUI_KEY_UP : NNCORE_GPUI_KEY_DOWN;
  value.modifiers = ModifiersFromEventFlags(event.flags());
  value.is_repeat = event.is_repeat(); value.key = Borrow(key); value.key_char = Borrow(text);
  if (!before_page) { delegate_.key(delegate_.context, &value); return; }
  auto* page = browser_ ? browser_->GetTabStripModel()->GetActiveWebContents() : nullptr;
  // The focused Aura child may belong to another profile held by this frame.
  for (const auto& [view, lease] : pages_) {
    auto* candidate = session_->PageForLease(lease);
    auto* native = candidate ? candidate->GetRenderWidgetHostView() : nullptr;
    if (native && native->HasFocus()) { page = candidate; break; }
  }
  if (!page) return;
  const auto token = keys_.Offer({std::make_unique<ui::KeyEvent>(event), page->GetWeakPtr()});
  delegate_.key_before_page(delegate_.context, &value, token);
}
void HostWindow::OnKeyEvent(ui::KeyEvent* event) {
  if (detached_ || !session_) return;
  for (const auto& [view, lease] : pages_) {
    auto* page = session_->PageForLease(lease);
    auto* native = page ? page->GetRenderWidgetHostView() : nullptr;
    if (native && native->HasFocus()) {
      // Hold before native delivery. A reply dispatches directly to the renderer,
      // bypassing this pre-target hook; Chrome's accelerators are disabled here.
      DispatchKey(*event, true); event->StopPropagation(); return;
    }
  }
  DispatchKey(*event, false);
  event->StopPropagation();
}
bool HostWindow::ReplyKey(uint64_t token, bool handled) {
  if (!keys_.Answer(token, handled)) return false;
  while (auto next = keys_.Pop([](const HeldKey& key) { return key.event->type() == ui::EventType::kKeyReleased; })) {
    if (next->second && next->first.page) {
      auto* view = next->first.page->GetRenderWidgetHostView();
      if (view && view->HasFocus()) view->GetRenderWidgetHost()->ForwardKeyboardEvent(input::NativeWebKeyboardEvent(*next->first.event));
    }
  }
  return true;
}
}  // namespace bay::gpui

#endif
