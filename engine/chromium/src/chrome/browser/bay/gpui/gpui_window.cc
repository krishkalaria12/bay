// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/gpui_window.h"

#include <algorithm>
#include <cmath>
#include <limits>
#include <utility>
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/memory/raw_ref.h"
#include "ui/base/metadata/metadata_header_macros.h"
#include "ui/base/metadata/metadata_impl_macros.h"

#include "base/functional/bind.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "chrome/browser/bay/gpui/composition_host.h"
#include "chrome/browser/bay/gpui/gpui_a11y.h"
#include "chrome/browser/bay/gpui/gpui_host.h"
#include "chrome/browser/bay/gpui/native_menu_bar.h"
#include "chrome/browser/bay/desktop/engine_services.h"
#include "chrome/browser/bay/desktop/host_session.h"
#include "chrome/browser/bay/desktop/shell_ui_options.h"
#include "chrome/browser/bay/desktop/tab_broker.h"
#include "chrome/browser/bay/desktop/window_placement.h"
#include "chrome/browser/bay/desktop/window_registry.h"
#include "chrome/browser/ui/browser_window.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#include "components/input/native_web_keyboard_event.h"
#include "content/public/browser/render_widget_host.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "ui/aura/client/focus_client.h"
#include "ui/aura/window.h"
#include "ui/aura/window_tree_host.h"
#include "ui/base/clipboard/file_info.h"
#include "ui/base/cursor/cursor.h"
#include "ui/base/cursor/mojom/cursor_type.mojom-shared.h"
#include "ui/base/dragdrop/drag_drop_types.h"
#include "ui/base/dragdrop/drop_target_event.h"
#include "ui/base/dragdrop/mojom/drag_drop_types.mojom.h"
#include "ui/base/dragdrop/os_exchange_data.h"
#include "ui/base/ime/input_method.h"
#include "ui/base/mojom/menu_source_type.mojom.h"
#include "ui/compositor/compositor.h"
#include "ui/compositor/layer_tree_owner.h"
#include "ui/display/screen.h"
#include "ui/events/event.h"
#include "ui/events/event_source.h"
#include "ui/gfx/geometry/rect_conversions.h"
#include "ui/menus/simple_menu_model.h"
#include "ui/native_theme/native_theme.h"
#include "ui/views/controls/menu/menu_controller.h"
#include "ui/views/controls/menu/menu_runner.h"
#include "ui/views/controls/textfield/textfield.h"
#include "ui/views/controls/webview/webview.h"
#include "ui/views/focus/focus_manager.h"
#include "ui/views/layout/fill_layout.h"
#include "ui/views/widget/widget.h"
#if BUILDFLAG(IS_WIN)
#include <windows.h>

#include "ui/display/win/screen_win.h"
#include "ui/views/win/hwnd_util.h"
#endif


namespace bay::gpui {
namespace {
nncore_gpui_str Borrow(const std::string& value) {
  return {value.data(), value.size()};
}
// Long enough for a cold start's first frame, short enough to not look stuck.
constexpr base::TimeDelta kFirstFrameTimeout = base::Seconds(3);
double PrimaryHeight() {
  auto* screen = display::Screen::Get();
  return screen ? screen->GetPrimaryDisplay().bounds().height() : 0;
}

bool StateEquals(const nncore_gpui_window_state& a,
                 const nncore_gpui_window_state& b) {
  return a.flags == b.flags && a.frame.x == b.frame.x &&
         a.frame.y == b.frame.y && a.frame.width == b.frame.width &&
         a.frame.height == b.frame.height &&
         a.frame.has_origin == b.frame.has_origin &&
         a.content_width == b.content_width &&
         a.content_height == b.content_height &&
         a.scale_factor == b.scale_factor && a.mouse_x == b.mouse_x &&
         a.mouse_y == b.mouse_y && a.modifiers == b.modifiers &&
         a.content_origin_x == b.content_origin_x &&
         a.content_origin_y == b.content_origin_y;
}

#if BUILDFLAG(IS_WIN)
struct WinWheelSettings {
  UINT lines = 3;
  UINT chars = 3;
  base::TimeTicks updated_at;
};

WinWheelSettings& CachedWinWheelSettings() {
  static WinWheelSettings settings;
  return settings;
}

void InvalidateWinWheelSettings() {
  CachedWinWheelSettings().updated_at = base::TimeTicks();
}

const WinWheelSettings& GetWinWheelSettings() {
  auto& settings = CachedWinWheelSettings();
  const base::TimeTicks now = base::TimeTicks::Now();
  if (settings.updated_at.is_null() ||
      now - settings.updated_at >= base::Seconds(5)) {
    UINT lines = 3;
    UINT chars = 3;
    ::SystemParametersInfo(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
    ::SystemParametersInfo(SPI_GETWHEELSCROLLCHARS, 0, &chars, 0);
    settings.lines = lines;
    settings.chars = chars;
    settings.updated_at = now;
  }
  return settings;
}
#endif

ui::mojom::CursorType CursorTypeFor(uint32_t cursor) {
  using ui::mojom::CursorType;
  switch (cursor) {
    case NNCORE_GPUI_CURSOR_TEXT:
      return CursorType::kIBeam;
    case NNCORE_GPUI_CURSOR_CROSSHAIR:
      return CursorType::kCross;
    case NNCORE_GPUI_CURSOR_GRABBING:
      return CursorType::kGrabbing;
    case NNCORE_GPUI_CURSOR_GRAB:
      return CursorType::kGrab;
    case NNCORE_GPUI_CURSOR_POINTER:
      return CursorType::kHand;
    case NNCORE_GPUI_CURSOR_W_RESIZE:
      return CursorType::kWestResize;
    case NNCORE_GPUI_CURSOR_E_RESIZE:
      return CursorType::kEastResize;
    case NNCORE_GPUI_CURSOR_EW_RESIZE:
      return CursorType::kEastWestResize;
    case NNCORE_GPUI_CURSOR_N_RESIZE:
      return CursorType::kNorthResize;
    case NNCORE_GPUI_CURSOR_S_RESIZE:
      return CursorType::kSouthResize;
    case NNCORE_GPUI_CURSOR_NS_RESIZE:
      return CursorType::kNorthSouthResize;
    case NNCORE_GPUI_CURSOR_NWSE_RESIZE:
      return CursorType::kNorthWestSouthEastResize;
    case NNCORE_GPUI_CURSOR_NESW_RESIZE:
      return CursorType::kNorthEastSouthWestResize;
    case NNCORE_GPUI_CURSOR_COL_RESIZE:
      return CursorType::kColumnResize;
    case NNCORE_GPUI_CURSOR_ROW_RESIZE:
      return CursorType::kRowResize;
    case NNCORE_GPUI_CURSOR_VERTICAL_TEXT:
      return CursorType::kVerticalText;
    case NNCORE_GPUI_CURSOR_NOT_ALLOWED:
      return CursorType::kNotAllowed;
    case NNCORE_GPUI_CURSOR_ALIAS:
      return CursorType::kAlias;
    case NNCORE_GPUI_CURSOR_COPY:
      return CursorType::kCopy;
    case NNCORE_GPUI_CURSOR_CONTEXT_MENU:
      return CursorType::kContextMenu;
    default:
      return CursorType::kPointer;
  }
}

// Preserve FillLayout's per-axis minimum sizing while reserving native menu
// height above GPUI. Composition, hit testing and pointer conversion all use
// the resulting content view bounds, including the non-global Wayland path.
class MenuContentLayout final : public views::FillLayout {
 public:
  MenuContentLayout(views::View* content, views::View* menu)
      : content_(content), menu_(menu) {
    SetMinimumSizeEnabled(true);
  }
  gfx::Size GetMinimumSize(const views::View* host) const override {
    auto size = content_->GetMinimumSize();
    size.Enlarge(host->GetInsets().width(),
                 host->GetInsets().height() + MenuHeight());
    return size;
  }

 private:
  int MenuHeight() const {
    return menu_ && menu_->GetVisible()
               ? menu_->GetPreferredSize({}).height()
               : 0;
  }
  views::ProposedLayout CalculateProposedLayout(
      const views::SizeBounds& bounds) const override {
    auto layout = views::FillLayout::CalculateProposedLayout(bounds);
    const int height = MenuHeight();
    for (auto& child : layout.child_layouts) {
      if (child.child_view == content_) {
        child.bounds.Inset(gfx::Insets::TLBR(height, 0, 0, 0));
      } else if (child.child_view == menu_) {
        child.bounds.set_height(height);
      }
      child.available_size = views::SizeBounds(child.bounds.size());
    }
    return layout;
  }
  raw_ptr<views::View> content_;
  raw_ptr<views::View> menu_;
};
}  // namespace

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
    // GPUI answers right clicks. Textfield's Cut and Paste menu would open
    // over Bay's own.
    set_context_menu_controller(nullptr);
  }
  gfx::Size GetMinimumSize() const override {
    const auto fallback = views::Textfield::GetMinimumSize();
    const auto& requested = owner_->minimum_size_;
    return gfx::Size(requested.width() > 0 ? requested.width() : fallback.width(),
                     requested.height() > 0 ? requested.height()
                                            : fallback.height());
  }
  void OnPaint(gfx::Canvas*) override {}
  // GPUI names the shape. Textfield's own answer is a caret everywhere.
  ui::Cursor GetCursor(const ui::MouseEvent&) override { return cursor_; }
  void SetPointerCursor(ui::mojom::CursorType type) {
    if (cursor_.type() == type)
      return;
    cursor_ = ui::Cursor(type);
    // Views asks only when the pointer moves, before GPUI has seen that move.
    // Pages are native children with their own cursor, so leave theirs alone.
    if (pointer_inside_ && GetWidget())
      GetWidget()->SetCursor(cursor_);
  }
  void OnAccessibilityInitializing(ui::AXNodeData*) override {}
  void OnBoundsChanged(const gfx::Rect&) override {
    owner_->Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
  }
  bool OnMousePressed(const ui::MouseEvent& event) override {
    RequestFocus();
    Pointer(event, NNCORE_GPUI_POINTER_DOWN);
    return true;
  }
  void OnMouseReleased(const ui::MouseEvent& event) override {
    Pointer(event, NNCORE_GPUI_POINTER_UP);
  }
  bool OnMouseDragged(const ui::MouseEvent& event) override {
    Pointer(event, NNCORE_GPUI_POINTER_MOVE);
    return true;
  }
  void OnMouseMoved(const ui::MouseEvent& event) override {
    Pointer(event, NNCORE_GPUI_POINTER_MOVE);
  }
  void OnMouseExited(const ui::MouseEvent& event) override {
    pointer_inside_ = false;
    Pointer(event, NNCORE_GPUI_POINTER_EXIT);
  }
  bool GetDropFormats(int* formats,
                      std::set<ui::ClipboardFormatType>* format_types) override {
    *formats = ui::OSExchangeData::FILE_NAME;
    return true;
  }
  bool AreDropTypesRequired() override { return true; }
  bool CanDrop(const ui::OSExchangeData& data) override {
    return !owner_->detached_ && HasFileDrop() && data.HasFile();
  }
  void OnDragEntered(const ui::DropTargetEvent& event) override {
    auto files = DropFiles(event.data());
    if (files.empty())
      return;
    EmitFileDrop(NNCORE_GPUI_FILE_DROP_ENTERED, event.location_f(), files);
  }
  int OnDragUpdated(const ui::DropTargetEvent& event) override {
    if (owner_->detached_ || !HasFileDrop())
      return ui::DragDropTypes::DRAG_NONE;
    EmitFileDrop(NNCORE_GPUI_FILE_DROP_PENDING, event.location_f(), {});
    return ui::DragDropTypes::DRAG_COPY;
  }
  void OnDragExited() override {
    EmitFileDrop(NNCORE_GPUI_FILE_DROP_EXITED, gfx::PointF(), {});
  }
  views::View::DropCallback GetDropCallback(
      const ui::DropTargetEvent& event) override {
    auto files = DropFiles(event.data());
    if (files.empty() || owner_->detached_ || !HasFileDrop())
      return base::NullCallback();
    return base::BindOnce(
        [](base::WeakPtr<HostWindow> window, std::vector<base::FilePath> files,
           const ui::DropTargetEvent& drop_event,
           ui::mojom::DragOperation& output_drag_op,
           std::unique_ptr<ui::LayerTreeOwner>) {
          if (!window || window->detached_ || !window->session_ ||
              !window->root_) {
            output_drag_op = ui::mojom::DragOperation::kNone;
            return;
          }
          window->session_->RecordFileDrop(files);
          window->root_->EmitFileDrop(NNCORE_GPUI_FILE_DROP_SUBMIT,
                                      drop_event.location_f(), files);
          output_drag_op = ui::mojom::DragOperation::kCopy;
        },
        owner_->weak_factory_.GetWeakPtr(), std::move(files));
  }
  bool OnMouseWheel(const ui::MouseWheelEvent& event) override {
    owner_->MarkStateDirty();
    nncore_gpui_wheel_event value{};
    value.struct_size = sizeof(value);
    value.modifiers = ModifiersFromEventFlags(event.flags());
    value.x = event.x();
    value.y = event.y();
    // The distance a page scrolls for the same event, so Bay's own lists keep
    // the system's scroll speed.
#if BUILDFLAG(IS_WIN)
    const auto& wheel = GetWinWheelSettings();
    const float kNotch = ui::MouseWheelEvent::kWheelDelta;
    value.delta_x =
        WheelDistance(event.x_offset() / kNotch, wheel.chars, width());
    value.delta_y =
        WheelDistance(event.y_offset() / kNotch, wheel.lines, height());
#else
    value.delta_x = event.x_offset();
    value.delta_y = event.y_offset();
#endif
    value.unit = NNCORE_GPUI_WHEEL_PIXELS;
    owner_->delegate_.wheel(owner_->delegate_.context, &value);
    return true;
  }
  void OnScrollEvent(ui::ScrollEvent* event) override {
    owner_->MarkStateDirty();
    nncore_gpui_wheel_event value{};
    value.struct_size = sizeof(value);
    value.modifiers = ModifiersFromEventFlags(event->flags());
    value.x = event->x();
    value.y = event->y();
    value.delta_x = event->x_offset();
    value.delta_y = event->y_offset();
    value.unit = NNCORE_GPUI_WHEEL_PIXELS;
    value.phase = NNCORE_GPUI_PHASE_MOVED;
    owner_->delegate_.wheel(owner_->delegate_.context, &value);
    event->SetHandled();
  }
  void SetCompositionText(const ui::CompositionText& composition) override {
    const auto range = ReplacementRange();
    SendEdit(NNCORE_GPUI_IME_MARK, range, composition.text,
             composition.selection);
    snapshot_.Replace(range.GetMin(), range.GetMax(), composition.text);
    snapshot_.input.composition_start = range.GetMin();
    snapshot_.input.composition_end = range.GetMin() + composition.text.size();
    snapshot_.input.selection_start =
        range.GetMin() + composition.selection.GetMin();
    snapshot_.input.selection_end =
        range.GetMin() + composition.selection.GetMax();
  }
  size_t ConfirmCompositionText(bool) override {
    const auto length = HasCompositionText()
                            ? snapshot_.input.composition_end -
                                  snapshot_.input.composition_start
                            : 0;
    SendEdit(NNCORE_GPUI_IME_UNMARK, gfx::Range::InvalidRange(), u"",
             gfx::Range::InvalidRange());
    snapshot_.input.composition_start = snapshot_.input.composition_end = -1;
    return length;
  }
  void ClearCompositionText() override {
    if (HasCompositionText())
      Replace(gfx::Range(snapshot_.input.composition_start,
                         snapshot_.input.composition_end),
              u"");
  }
  bool HasCompositionText() const override {
    return snapshot_.input.composition_start >= 0 &&
           snapshot_.input.composition_end > snapshot_.input.composition_start;
  }
  void InsertText(const std::u16string& text,
                  InsertTextCursorBehavior) override {
    Replace(ReplacementRange(), text);
  }
  // Bindings run before IME. Only declined keys can produce character commits.
  // Windows sends UTF-16 surrogates as separate character messages.
  void InsertChar(const ui::KeyEvent& event) override {
    const char16_t character = event.GetCharacter();
    if (character >= 0xd800 && character <= 0xdbff) {
      pending_surrogate_ = character;
      return;
    }
    std::u16string text;
    if (pending_surrogate_) {
      text.push_back(character >= 0xdc00 && character <= 0xdfff
                         ? pending_surrogate_
                         : u'\ufffd');
      pending_surrogate_ = 0;
    }
    if (character >= u' ' || character == u'\r' || character == u'\n')
      text.push_back(character);
    if (!text.empty())
      Replace(ReplacementRange(), text);
  }
  gfx::Rect GetCaretBounds() const override {
    gfx::Point origin(snapshot_.input.caret.x, snapshot_.input.caret.y);
    views::View::ConvertPointToScreen(this, &origin);
    return {origin, gfx::Size(std::ceil(snapshot_.input.caret.width),
                              std::ceil(snapshot_.input.caret.height))};
  }
  gfx::Rect GetSelectionBoundingBox() const override {
    return GetCaretBounds();
  }
  bool GetCompositionCharacterBounds(size_t index,
                                     gfx::Rect* rect) const override {
    if (!HasCompositionText() ||
        index >= static_cast<size_t>(snapshot_.input.composition_end -
                                     snapshot_.input.composition_start))
      return false;
    *rect = GetCaretBounds();
    return true;
  }
  bool GetTextRange(gfx::Range* range) const override {
    if (!snapshot_.input.has_text)
      return false;
    *range = gfx::Range(snapshot_.input.text_start,
                        snapshot_.input.text_start + snapshot_.text.size());
    return true;
  }
  bool GetCompositionTextRange(gfx::Range* range) const override {
    if (!HasCompositionText())
      return false;
    *range = gfx::Range(snapshot_.input.composition_start,
                        snapshot_.input.composition_end);
    return true;
  }
  bool GetEditableSelectionRange(gfx::Range* range) const override {
    if (snapshot_.input.type == NNCORE_GPUI_TEXT_INPUT_NONE)
      return false;
    *range = gfx::Range(snapshot_.input.selection_start,
                        snapshot_.input.selection_end);
    return true;
  }
  bool SetEditableSelectionRange(const gfx::Range& range) override {
    if (!range.IsValid() || !snapshot_.Text(range.GetMin(), range.GetMax()))
      return false;
    SendEdit(NNCORE_GPUI_IME_SELECT, range, u"", gfx::Range::InvalidRange());
    snapshot_.input.selection_start = range.start();
    snapshot_.input.selection_end = range.end();
    return true;
  }
  bool DeleteRange(const gfx::Range& range)
#if BUILDFLAG(IS_MAC)
      override
#endif
  {
    return Replace(range, u"");
  }
  bool GetTextFromRange(const gfx::Range& range,
                        std::u16string* text) const override {
    if (!range.IsValid())
      return false;
    auto value = snapshot_.Text(range.GetMin(), range.GetMax());
    if (!value)
      return false;
    *text = std::move(*value);
    return true;
  }
  void ExtendSelectionAndDelete(size_t before, size_t after) override {
    const auto range = ReplacementRange();
    const auto start =
        range.GetMin() - std::min<size_t>(before, range.GetMin());
    const auto end =
        std::min<uint64_t>(static_cast<uint64_t>(range.GetMax()) + after,
                           std::numeric_limits<int32_t>::max());
    Replace(gfx::Range(start, end), u"");
  }
  void OnInputMethodChanged() override {}
  bool ChangeTextDirectionAndLayoutAlignment(
      base::i18n::TextDirection) override {
    return false;
  }
  bool IsTextEditCommandEnabled(ui::TextEditCommand) const override {
    return false;
  }
  void SetTextEditCommandForNextKeyEvent(ui::TextEditCommand) override {}
  bool ShouldDoLearning() override { return false; }
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  bool SetCompositionFromExistingText(
      const gfx::Range& range,
      const std::vector<ui::ImeTextSpan>&) override {
    const auto text = snapshot_.Text(range.GetMin(), range.GetMax());
    if (!text)
      return false;
    SendEdit(NNCORE_GPUI_IME_MARK, range, *text, gfx::Range(0, text->size()));
    snapshot_.input.composition_start = range.GetMin();
    snapshot_.input.composition_end = range.GetMax();
    return true;
  }
#endif
#if BUILDFLAG(IS_WIN)
  std::optional<gfx::Rect> GetProximateCharacterBounds(
      const gfx::Range&) const override {
    return std::nullopt;
  }
  std::optional<size_t> GetProximateCharacterIndexFromPoint(
      const gfx::Point&,
      ui::IndexFromPointFlags) const override {
    return std::nullopt;
  }
  void SetActiveCompositionForAccessibility(const gfx::Range&,
                                            const std::u16string&,
                                            bool) override {}
#endif
  ui::TextInputType GetTextInputType() const override {
    switch (snapshot_.input.type) {
      case NNCORE_GPUI_TEXT_INPUT_TEXT:
        return ui::TEXT_INPUT_TYPE_TEXT;
      case NNCORE_GPUI_TEXT_INPUT_PASSWORD:
        return ui::TEXT_INPUT_TYPE_PASSWORD;
      case NNCORE_GPUI_TEXT_INPUT_URL:
        return ui::TEXT_INPUT_TYPE_URL;
      case NNCORE_GPUI_TEXT_INPUT_SEARCH:
        return ui::TEXT_INPUT_TYPE_SEARCH;
      default:
        return ui::TEXT_INPUT_TYPE_NONE;
    }
  }
  void Configure(const nncore_gpui_text_input& input) {
    const auto previous_type = GetTextInputType();
    const auto previous_focus = snapshot_.input.focus_token;
    if (previous_focus != input.focus_token)
      pending_surrogate_ = 0;
    snapshot_.Update(
        input,
        base::UTF8ToUTF16(input.surrounding_text.data
                              ? std::string_view(input.surrounding_text.data,
                                                 input.surrounding_text.length)
                              : std::string_view()));
#if BUILDFLAG(IS_LINUX)
    // Ctrl+L can open a GPUI field before the first mouse press. Give its
    // input client native focus once, without taking it back on caret updates.
    if (previous_type == ui::TEXT_INPUT_TYPE_NONE &&
        GetTextInputType() != ui::TEXT_INPUT_TYPE_NONE && !HasFocus() &&
        GetWidget() && GetWidget()->IsActive() &&
        !(owner_->menu_bar_ && owner_->menu_bar_->tracking())) {
      RequestFocus();
    }
#endif
    if (auto* ime = GetInputMethod()) {
      if (previous_type != GetTextInputType() ||
          previous_focus != snapshot_.input.focus_token)
        ime->OnTextInputTypeChanged(this);
      ime->OnCaretBoundsChanged(this);
    }
  }
  const ImeSnapshot& snapshot() const { return snapshot_; }
  void SendCommand(const std::string& selector) {
    nncore_gpui_ime_edit edit{
        sizeof(edit),
        NNCORE_GPUI_IME_COMMAND,
        snapshot_.input.focus_token,
        -1,
        -1,
        -1,
        -1,
        Borrow(selector),
        ++snapshot_.input.edit_serial};
    owner_->delegate_.ime_edit(owner_->delegate_.context, &edit);
  }

 private:
  gfx::Range ReplacementRange() const {
    return HasCompositionText() ? gfx::Range(snapshot_.input.composition_start,
                                             snapshot_.input.composition_end)
                                : gfx::Range(snapshot_.input.selection_start,
                                             snapshot_.input.selection_end);
  }
  void SendEdit(uint32_t kind,
                const gfx::Range& range,
                const std::u16string& text,
                const gfx::Range& selection) {
    const auto utf8 = base::UTF16ToUTF8(text);
    nncore_gpui_ime_edit edit{
        sizeof(edit),
        kind,
        snapshot_.input.focus_token,
        range.IsValid() ? static_cast<int32_t>(range.GetMin()) : -1,
        range.IsValid() ? static_cast<int32_t>(range.GetMax()) : -1,
        selection.IsValid() ? static_cast<int32_t>(selection.GetMin()) : -1,
        selection.IsValid() ? static_cast<int32_t>(selection.GetMax()) : -1,
        Borrow(utf8),
        ++snapshot_.input.edit_serial};
    owner_->delegate_.ime_edit(owner_->delegate_.context, &edit);
  }
  bool Replace(const gfx::Range& range, const std::u16string& text) {
    if (!range.IsValid() ||
        !snapshot_.Replace(range.GetMin(), range.GetMax(), text))
      return false;
    SendEdit(NNCORE_GPUI_IME_REPLACE, range, text, gfx::Range::InvalidRange());
    return true;
  }
  void Pointer(const ui::MouseEvent& event, uint32_t kind) {
    if (kind != NNCORE_GPUI_POINTER_EXIT)
      pointer_inside_ = true;
    owner_->MarkStateDirty();
    nncore_gpui_pointer_event value{};
    value.struct_size = sizeof(value);
    value.kind = kind;
    value.button = ButtonFromEventFlags(kind == NNCORE_GPUI_POINTER_MOVE
                                            ? event.flags()
                                            : event.changed_button_flags());
    value.click_count = event.GetClickCount();
    value.modifiers = ModifiersFromEventFlags(event.flags());
    value.x = event.x();
    value.y = event.y();
    owner_->delegate_.pointer(owner_->delegate_.context, &value);
  }
  bool HasFileDrop() const {
    return owner_->delegate_.struct_size >=
               offsetof(nncore_gpui_window_delegate, file_drop) +
                   sizeof(owner_->delegate_.file_drop) &&
           owner_->delegate_.file_drop != nullptr;
  }
  static std::vector<base::FilePath> DropFiles(const ui::OSExchangeData& data) {
    std::vector<base::FilePath> files;
    if (auto infos = data.GetFilenames()) {
      files.reserve(infos->size());
      for (const auto& info : *infos) {
        if (!info.path.empty())
          files.push_back(info.path);
      }
    }
    return files;
  }
  void EmitFileDrop(uint32_t kind,
                    gfx::PointF location,
                    const std::vector<base::FilePath>& files) {
    if (owner_->detached_ || !HasFileDrop())
      return;
    std::vector<std::string> utf8;
    std::vector<nncore_gpui_str> borrowed;
    utf8.reserve(files.size());
    borrowed.reserve(files.size());
    for (const auto& file : files)
      utf8.push_back(file.AsUTF8Unsafe());
    for (const auto& path : utf8)
      borrowed.push_back(Borrow(path));
    nncore_gpui_file_drop_event value{};
    value.struct_size = sizeof(value);
    value.kind = kind;
    value.x = location.x();
    value.y = location.y();
    value.paths = borrowed.empty() ? nullptr : borrowed.data();
    value.path_count = borrowed.size();
    owner_->delegate_.file_drop(owner_->delegate_.context, &value);
  }
  const raw_ref<HostWindow> owner_;
  ImeSnapshot snapshot_;
  char16_t pending_surrogate_ = 0;
  ui::Cursor cursor_{ui::mojom::CursorType::kPointer};
  bool pointer_inside_ = false;
};

BEGIN_METADATA(InputView)
END_METADATA

HostWindow::HostWindow(Host& host,
                       std::string id,
                       nncore_gpui_window_delegate delegate)
    : host_(&host), id_(std::move(id)), delegate_(delegate) {}
HostWindow::~HostWindow() {
  Detach();
}
bool HostWindow::Initialize(BrowserWindowInterface* browser) {
  close_target_ = browser ? browser->GetWeakPtr() : nullptr;
  auto* shell = WebUIBrowserWindow::FromBrowser(browser);
  if (!shell || !shell->widget())
    return false;
  browser_ = browser->GetWeakPtr();
  widget_ = shell->widget();
  widget_->AddObserver(this);
  widget_->GetNativeWindow()->AddPreTargetHandler(this);
  ObserveKeyFocus();
  event_source_ = widget_->GetNativeWindow()->GetHost()->GetEventSource();
  event_source_->AddEventRewriter(this);
  auto* parent = widget_->GetClientContentsView();
#if BUILDFLAG(IS_LINUX)
  // The shell WebView has no document, but its full-size native child still
  // intercepts Aura input. Hide only that child. GPUI's InputView and the
  // page WebViews mounted inside it remain interactive.
  if (auto* shell_view = views::AsViewClass<views::WebView>(parent))
    shell_view->holder()->SetVisible(false);
#endif
  root_ = parent->AddChildView(std::make_unique<InputView>(*this));
  a11y_ = std::make_unique<GpuiA11y>(
      root_,
      base::BindRepeating(&HostWindow::DispatchA11yAction,
                          weak_factory_.GetWeakPtr()),
      base::BindRepeating(&HostWindow::OnA11yModeChanged,
                          weak_factory_.GetWeakPtr()));
  LayoutContent();
  session_ = std::make_unique<HostSession>(HostContext::ForWindow(*browser));
  // Popups from this window's ShellUI share the bar's standard actions.
  session_->SetMenuActionFactory(base::BindRepeating(
      [](base::WeakPtr<HostWindow> self, const HostContext& context) {
        return self && self->Matches(context.window())
                   ? self->MenuActions()
                   : nncore::ShellMenuActions();
      },
      weak_factory_.GetWeakPtr()));
  session_->SetEventSink(base::BindRepeating(
      [](base::WeakPtr<Host> host, const char* module, const char* event,
         base::Value value) {
        if (std::string_view(module) == "BayShell" &&
            std::string_view(event) == "onAppEvent")
          return;
        if (std::string_view(module) == "BayCEF" &&
            std::string_view(event) == "onSystemState")
          return;
        if (host)
          host->Emit(module, event, base::WriteJson(value).value_or("null"));
      },
      host_->GetWeakPtr()));
  composition_ = std::make_unique<CompositionHost>(
      root_,
      base::BindRepeating(
          [](base::WeakPtr<HostWindow> self,
             uint64_t view) -> content::WebContents* {
            return self ? self->Page(view) : nullptr;
          },
          weak_factory_.GetWeakPtr()),
      base::BindRepeating(
          [](base::WeakPtr<HostWindow> self,
             gfx::PointF point) -> std::optional<uint64_t> {
            return self ? self->HitTest(point.x(), point.y()) : std::nullopt;
          },
          weak_factory_.GetWeakPtr()),
      base::BindRepeating(
          [](base::WeakPtr<HostWindow> self, uint64_t view) {
            if (self && !self->detached_)
              self->delegate_.page_focused(self->delegate_.context, view);
          },
          weak_factory_.GetWeakPtr()));
  composition_->SetFrameReadyCallback(base::BindRepeating(
      [](base::WeakPtr<HostWindow> self) {
        if (self && !self->detached_)
          self->delegate_.frame_ready(self->delegate_.context);
      },
      weak_factory_.GetWeakPtr()));
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
  return true;
}
void HostWindow::Detach() {
  if (detached_)
    return;
  detached_ = true;
  weak_factory_.InvalidateWeakPtrs();
  StopFrameObservation();
  pending_page_move_.reset();
  pending_page_move_scheduled_ = false;
  ++pending_page_move_token_;
  last_state_.reset();
  state_dirty_ = true;
  focus_observation_.Reset();
  if (widget_) {
    widget_->GetNativeWindow()->RemovePreTargetHandler(this);
    widget_->RemoveObserver(this);
  }
  if (event_source_)
    event_source_->RemoveEventRewriter(this);
  event_source_ = nullptr;
  composition_.reset();
  keys_.Clear();
  pages_.clear();
  if (session_)
    session_->CancelMenu();
  session_.reset();
  CancelSystemMenu();
  RemoveMenuBar();
  caption_.reset();
  a11y_.reset();
  if (root_ && root_->parent())
    root_->parent()->SetLayoutManager(std::make_unique<views::FillLayout>());
  auto removed = root_ && root_->parent()
                     ? root_->parent()->RemoveChildViewT(root_.get())
                     : nullptr;
  root_ = nullptr;
  removed.reset();
  widget_ = nullptr;
  browser_ = {};
  host_->WindowDetached(this);
  delegate_.detached(delegate_.context);
}
void HostWindow::Close() {
  if (closing_)
    return;
  closing_ = true;
  auto browser = close_target_;
  close_target_ = {};
  Detach();
  // IDs can be reused after native destruction. Never close a replacement.
  if (browser && WindowRegistry::Get().Find(id_) == browser.get())
    WindowRegistry::Get().Close(id_);
}
void HostWindow::SetMinimumSize(double width, double height) {
  if (!widget_ || (width <= 0 && height <= 0))
    return;
  minimum_size_ = gfx::Size(static_cast<int>(std::ceil(width)),
                            static_cast<int>(std::ceil(height)));
  // The native frame queries ClientView -> contents -> InputView minimum size.
  LayoutContent();
}
bool HostWindow::Matches(BrowserWindowInterface* browser) const {
  return browser_.get() == browser;
}
void HostWindow::LayoutContent() {
  if (!widget_ || !root_)
    return;
  auto* parent = widget_->GetClientContentsView();
  parent->SetLayoutManager(
      std::make_unique<MenuContentLayout>(root_, menu_bar_));
  // The frame asks ClientView -> contents for the minimum size again.
  parent->InvalidateLayout();
  parent->DeprecatedLayoutImmediately();
  widget_->OnSizeConstraintsChanged();
  ApplyCaption();
}
void HostWindow::CancelSystemMenu() {
  if (system_menu_runner_)
    system_menu_runner_->Cancel();
  system_menu_runner_.reset();
  system_menu_model_.reset();
}
void HostWindow::ApplyCaption() {
  if (!caption_ || detached_ || !widget_ || !root_ || !browser_ ||
      WindowRegistry::Get().Find(id_) != browser_.get())
    return;
  base::DictValue adjusted = caption_->Clone();
  const int offset_y = root_->y();
  if (offset_y > 0) {
    if (auto* maximize = adjusted.FindList("maximize");
        maximize && maximize->size() == 4 && (*maximize)[1].is_double()) {
      (*maximize)[1] = base::Value((*maximize)[1].GetDouble() + offset_y);
    } else if (maximize && maximize->size() == 4 && (*maximize)[1].is_int()) {
      (*maximize)[1] = base::Value((*maximize)[1].GetInt() + offset_y);
    }
    if (const auto reveal = adjusted.FindDouble("reveal");
        reveal && *reveal > 0) {
      adjusted.Set("reveal", *reveal + offset_y);
    }
  }
  base::Value value(std::move(adjusted));
  WindowRegistry::Get().SetCaption(id_, &value);
}
void HostWindow::ShowSystemMenu(float x, float y) {
  if (detached_ || !widget_ || !root_ || !widget_->IsActive())
    return;
  gfx::Point screen_dip(static_cast<int>(std::round(x)),
                        static_cast<int>(std::round(y)));
  views::View::ConvertPointToScreen(root_, &screen_dip);
#if BUILDFLAG(IS_WIN)
  auto* screen_win = display::win::GetScreenWin();
  const gfx::Point pixel =
      screen_win ? screen_win->DIPToScreenPoint(screen_dip) : screen_dip;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(
          [](base::WeakPtr<HostWindow> self, gfx::Point pixel) {
            if (!self || self->detached_ || !self->widget_)
              return;
            if (HWND hwnd = views::HWNDForWidget(self->widget_))
              views::ShowSystemMenuAtScreenPixelLocation(hwnd, pixel);
          },
          weak_factory_.GetWeakPtr(), pixel));
#elif BUILDFLAG(IS_LINUX)
  CancelSystemMenu();
  enum SystemMenuCommand {
    kRestore = 1,
    kMinimize = 2,
    kMaximize = 3,
    kKeepOnTop = 4,
    kClose = 5,
  };
  class SystemMenuDelegate final : public ui::SimpleMenuModel::Delegate {
   public:
    explicit SystemMenuDelegate(base::WeakPtr<HostWindow> window)
        : window_(std::move(window)) {}
    bool IsCommandIdChecked(int id) const override {
      return id == kKeepOnTop && window_ && window_->widget_ &&
             window_->widget_->GetZOrderLevel() != ui::ZOrderLevel::kNormal;
    }
    bool IsCommandIdEnabled(int id) const override {
      if (!window_ || !window_->widget_)
        return false;
      const bool maximized = window_->widget_->IsMaximized();
      const bool fullscreen = window_->widget_->IsFullscreen();
      if (id == kRestore)
        return maximized && !fullscreen;
      if (id == kMaximize)
        return !maximized && !fullscreen;
      return true;
    }
    void ExecuteCommand(int id, int) override {
      auto window = window_;
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce(
                         [](base::WeakPtr<HostWindow> self, int cmd) {
                           if (!self || self->detached_ || !self->widget_)
                             return;
                           switch (cmd) {
                             case kRestore:
                               self->Command(NNCORE_GPUI_COMMAND_RESTORE);
                               break;
                             case kMinimize:
                               self->Command(NNCORE_GPUI_COMMAND_MINIMIZE);
                               break;
                             case kMaximize:
                               self->Command(
                                   NNCORE_GPUI_COMMAND_TOGGLE_MAXIMIZE);
                               break;
                             case kKeepOnTop:
                               self->Command(NNCORE_GPUI_COMMAND_TOGGLE_ON_TOP);
                               break;
                             case kClose:
                               self->RequestClose();
                               break;
                           }
                         },
                         std::move(window), id));
    }

   private:
    base::WeakPtr<HostWindow> window_;
  };
  // The delegate lives in a base listed before the model, so the model is
  // destroyed first and never holds a dangling delegate.
  struct DelegateHolder {
    std::unique_ptr<SystemMenuDelegate> owned_delegate;
  };
  struct OwnedModel final : private DelegateHolder, public ui::SimpleMenuModel {
    explicit OwnedModel(std::unique_ptr<SystemMenuDelegate> delegate)
        : DelegateHolder{std::move(delegate)},
          ui::SimpleMenuModel(owned_delegate.get()) {}
  };
  auto model =
      std::make_unique<OwnedModel>(std::make_unique<SystemMenuDelegate>(weak_factory_.GetWeakPtr()));
  model->AddItem(kRestore, u"Restore");
  model->AddItem(kMinimize, u"Minimize");
  model->AddItem(kMaximize, u"Maximize");
  model->AddSeparator(ui::NORMAL_SEPARATOR);
  model->AddCheckItem(kKeepOnTop, u"Always on Top");
  model->AddSeparator(ui::NORMAL_SEPARATOR);
  model->AddItem(kClose, u"Close");
  system_menu_model_ = std::move(model);
  system_menu_runner_ = std::make_unique<views::MenuRunner>(
      system_menu_model_.get(), views::MenuRunner::CONTEXT_MENU);
  system_menu_runner_->RunMenuAt(
      widget_, nullptr, gfx::Rect(screen_dip, gfx::Size()),
      views::MenuAnchorPosition::kTopLeft, ui::mojom::MenuSourceType::kMouse);
#endif
}
void HostWindow::InstallMenuBar(const std::vector<nncore::ShellMenuItem>& items,
                                const std::string& generation) {
  RemoveMenuBar();
  menu_generation_ = generation;
  auto weak = weak_factory_.GetWeakPtr();
  menu_bar_ = widget_->GetClientContentsView()->AddChildView(
      std::make_unique<NativeMenuBar>(
          items,
          base::BindRepeating(
              [](base::WeakPtr<HostWindow> self) {
                return self ? self->MenuActions() : nncore::ShellMenuActions();
              },
              weak),
          base::BindRepeating(&HostWindow::MenuChosen, weak, menu_generation_),
          base::BindRepeating(
              [](base::WeakPtr<HostWindow> self) {
                return self ? self->SaveMenuFocus() : base::OnceClosure();
              },
              weak),
          base::BindRepeating(
              [](base::WeakPtr<HostWindow> self) {
                if (self)
                  self->FlushPendingMenuBar();
              },
              weak),
          base::BindRepeating(
              [](base::WeakPtr<HostWindow> self) {
                if (!self || self->detached_)
                  return;
                self->LayoutContent();
                self->Notify(NNCORE_GPUI_WINDOW_EVENT_STATE |
                             NNCORE_GPUI_WINDOW_EVENT_FRAME);
              },
              weak)));
  menu_bar_->SetFullscreen(widget_->IsFullscreen());
  LayoutContent();
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE | NNCORE_GPUI_WINDOW_EVENT_FRAME);
}
void HostWindow::FlushPendingMenuBar() {
  if (!pending_menu_bar_ || detached_ || !widget_ ||
      (menu_bar_ && menu_bar_->tracking()))
    return;
  auto pending = std::exchange(pending_menu_bar_, std::nullopt);
  InstallMenuBar(pending->items, pending->generation);
  if (menu_bar_) {
    for (const auto& states : pending->updates)
      menu_bar_->Update(states);
  }
}
void HostWindow::RemoveMenuBar() {
  menu_generation_.clear();
  pending_menu_bar_.reset();
  if (!menu_bar_)
    return;
  // Drop MenuContentLayout's raw_ptr to menu_bar_ before destroying the view.
  auto* parent = menu_bar_->parent();
  auto removed = parent ? parent->RemoveChildViewT(menu_bar_.get()) : nullptr;
  menu_bar_ = nullptr;
  if (parent && root_)
    parent->SetLayoutManager(
        std::make_unique<MenuContentLayout>(root_, nullptr));
}
// BayShell's per-window native controls: menu bar, system menu and caption
// geometry. Each answers {value}. A stale menu generation is refused.
std::optional<std::string> HostWindow::WindowService(const std::string& method,
                                                     const std::string& json) {
  if (method != "setMenuBar" && method != "updateMenuBar" &&
      method != "removeMenuBar" && method != "describeMenuBar" &&
      method != "showWindowMenu" && method != "setWindowCaption")
    return std::nullopt;
  auto reply = [](base::Value value) {
    return base::WriteJson(base::DictValue().Set("value", std::move(value)))
        .value();
  };
  const auto args = base::JSONReader::ReadList(json, base::JSON_PARSE_RFC);
  if (!args || detached_ || !widget_ || !browser_ ||
      WindowRegistry::Get().Find(id_) != browser_.get())
    return reply(base::Value(false));
  if (method == "showWindowMenu") {
    if (args->size() != 2 || !(*args)[0].GetIfDouble() ||
        !(*args)[1].GetIfDouble())
      return reply(base::Value(false));
    ShowSystemMenu(static_cast<float>(*(*args)[0].GetIfDouble()),
                   static_cast<float>(*(*args)[1].GetIfDouble()));
    return reply(base::Value(true));
  }
  if (method == "setWindowCaption") {
    if (args->size() != 2 || !(*args)[0].is_string() ||
        !(*args)[1].is_dict() || (*args)[0].GetString() != id_)
      return std::nullopt;
    caption_ = (*args)[1].GetDict().Clone();
    ApplyCaption();
    return reply(base::Value(true));
  }
  if (method == "describeMenuBar")
    return reply(base::Value(menu_bar_ ? menu_bar_->Describe()
                                       : base::ListValue()));
  if (method == "setMenuBar") {
    if (args->size() != 2 || !(*args)[0].is_list() || !(*args)[1].is_string())
      return reply(base::Value(false));
    auto items =
        ParseShellMenuArgs(base::ListValue().Append((*args)[0].Clone()));
    if (!items)
      return reply(base::Value(false));
    const std::string generation = (*args)[1].GetString();
    if (menu_bar_ && menu_bar_->tracking()) {
      // Keep an open dropdown undisturbed across background state updates;
      // install the new bar as soon as the open menu closes.
      pending_menu_bar_ = PendingMenuBar{std::move(*items), generation, {}};
      return reply(base::Value(true));
    }
    InstallMenuBar(*items, generation);
    return reply(base::Value(true));
  } else {
    const size_t at = method == "removeMenuBar" ? 0 : 1;
    if (args->size() != at + 1 || !(*args)[at].is_string())
      return reply(base::Value(false));
    const std::string& gen = (*args)[at].GetString();
    const bool matches_pending =
        pending_menu_bar_ && pending_menu_bar_->generation == gen;
    if (!matches_pending && gen != menu_generation_)
      return reply(base::Value(false));
    if (method == "updateMenuBar") {
      if (!(*args)[0].is_dict())
        return reply(base::Value(false));
      if (matches_pending) {
        pending_menu_bar_->updates.push_back((*args)[0].GetDict().Clone());
        return reply(base::Value(true));
      }
      if (!menu_bar_)
        return reply(base::Value(false));
      menu_bar_->Update((*args)[0].GetDict());
      return reply(base::Value(true));
    }
    RemoveMenuBar();
  }
  LayoutContent();
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE | NNCORE_GPUI_WINDOW_EVENT_FRAME);
  return reply(base::Value(true));
}
// A command chosen from this window's bar. Rust queues it and runs it in this
// window only while the same bar and windows are still current.
void HostWindow::MenuChosen(const std::string& generation,
                            nncore::ShellMenuSelection selection) {
  if (!widget_ || !widget_->IsActive() || generation != menu_generation_ ||
      !browser_ || WindowRegistry::Get().Find(id_) != browser_.get())
    return;
  host_->Emit("BayShell", "onMenuBarCommand",
              base::WriteJson(base::DictValue()
                                  .Set("window", id_)
                                  .Set("generation", generation)
                                  .Set("id", selection.id))
                  .value());
}
base::OnceClosure HostWindow::SaveMenuFocus() {
  for (const auto& [view, lease] : pages_) {
    auto* page = session_->PageForLease(lease);
    auto* native = page ? page->GetRenderWidgetHostView() : nullptr;
    if (native && native->HasFocus()) {
      return base::BindOnce(
          [](base::WeakPtr<HostWindow> self, uint64_t lease,
             base::WeakPtr<content::WebContents> page) {
            if (self && self->session_ && self->widget_->IsActive() && page &&
                self->session_->PageForLease(lease) == page.get())
              page->Focus();
          },
          weak_factory_.GetWeakPtr(), lease, page->GetWeakPtr());
    }
  }
  return base::BindOnce(
      [](base::WeakPtr<HostWindow> self, uint64_t token) {
        if (self && self->root_ && self->widget_->IsActive() &&
            token == self->text_focus_token_)
          self->root_->RequestFocus();
      },
      weak_factory_.GetWeakPtr(), text_focus_token_);
}
// What a standard action acts on, captured when the menu or key was offered.
struct HostWindow::MenuTarget {
  uint64_t epoch = 0;
  base::WeakPtr<content::WebContents> page;
  content::GlobalRenderFrameHostId frame;
  uint64_t lease = 0;
  uint64_t gpui_focus_token = 0;
};
// A cached availability snapshot for the exact focus now. Never calls Rust.
nncore::ShellMenuActions HostWindow::MenuActions() {
  nncore::ShellMenuActions actions;
  actions.event_flags = menu_event_flags_;
  if (!widget_ || !widget_->IsActive() || !session_ || detached_)
    return actions;
  ObserveKeyFocus();
  MenuTarget target;
  target.epoch = key_focus_.epoch();
  for (const auto& [view, lease] : pages_) {
    auto* page = session_->PageForLease(lease);
    auto* native = page ? page->GetRenderWidgetHostView() : nullptr;
    auto* focused = page ? page->GetFocusedFrame() : nullptr;
    if (!native || !native->HasFocus() || !focused)
      continue;
    target.page = page->GetWeakPtr();
    target.frame = focused->GetGlobalId();
    target.lease = lease;
    const bool editable = page->IsFocusedElementEditable();
    const bool selection = !native->GetSelectedText().empty();
    actions.available.insert("selectAll:");
    if (selection)
      actions.available.insert("copy:");
    if (editable) {
      actions.available.insert(
          {"paste:", "pasteAsPlainText:", "undo:", "redo:"});
      if (selection)
        actions.available.insert({"cut:", "delete:"});
    }
    break;
  }
  if (!target.page && root_ && root_->HasFocus() && text_focus_token_ != 0 &&
      root_->GetTextInputType() != ui::TEXT_INPUT_TYPE_NONE) {
    target.gpui_focus_token = text_focus_token_;
    const auto& input = root_->snapshot().input;
    const bool has_selection = input.selection_start != input.selection_end;
    const bool masked = input.type == NNCORE_GPUI_TEXT_INPUT_PASSWORD;
    actions.available.insert(
        {"selectAll:", "paste:", "pasteAsPlainText:", "undo:", "redo:",
         "delete:"});
    if (has_selection && !masked)
      actions.available.insert({"cut:", "copy:"});
  }
  actions.available.insert(
      {"performMiniaturize:", "performZoom:", "toggleFullScreen:"});
  actions.dispatch = base::BindRepeating(
      [](base::WeakPtr<HostWindow> self, const MenuTarget& target,
         std::string selector) {
        base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
            FROM_HERE, base::BindOnce(&HostWindow::RunMenuAction, self, target,
                                      std::move(selector)));
      },
      weak_factory_.GetWeakPtr(), std::move(target));
  return actions;
}
// Runs on its own task, after the menu closed, while the captured focus,
// window and page are all still the ones it was offered for.
void HostWindow::RunMenuAction(const MenuTarget& target,
                               const std::string& selector) {
  if (!widget_ || !session_ ||
      !key_focus_.CanResume(target.epoch, widget_->IsActive()) || !browser_ ||
      WindowRegistry::Get().Find(id_) != browser_.get())
    return;
  if (selector == "performMiniaturize:" || selector == "performZoom:" ||
      selector == "toggleFullScreen:") {
    Command(selector == "performMiniaturize:" ? NNCORE_GPUI_COMMAND_MINIMIZE
            : selector == "performZoom:"
                ? NNCORE_GPUI_COMMAND_TOGGLE_MAXIMIZE
                : NNCORE_GPUI_COMMAND_TOGGLE_FULLSCREEN);
    return;
  }
  if (!target.page && target.gpui_focus_token != 0) {
    if (root_ && root_->HasFocus() &&
        text_focus_token_ == target.gpui_focus_token) {
      root_->SendCommand(selector);
    }
    return;
  }
  auto* page = target.page.get();
  if (!page || session_->PageForLease(target.lease) != page)
    return;
  auto* native = page->GetRenderWidgetHostView();
  auto* focused = page->GetFocusedFrame();
  if (!native || !native->HasFocus() || !focused ||
      focused->GetGlobalId() != target.frame)
    return;
  if (selector == "copy:")
    page->Copy();
  else if (selector == "cut:")
    page->Cut();
  else if (selector == "paste:")
    page->Paste();
  else if (selector == "pasteAsPlainText:")
    page->PasteAndMatchStyle();
  else if (selector == "delete:")
    page->Delete();
  else if (selector == "selectAll:")
    page->SelectAll();
  else if (selector == "undo:")
    page->Undo();
  else if (selector == "redo:")
    page->Redo();
}
bool HostWindow::RequestClose() {
  if (closing_ || detached_)
    return false;
  Notify(NNCORE_GPUI_WINDOW_EVENT_CLOSE_REQUEST);
  return true;
}
void HostWindow::Show(uint32_t flags) {
  if (!widget_)
    return;
  const bool focus = flags & NNCORE_GPUI_SHOW_FOCUS;
  if ((flags & NNCORE_GPUI_SHOW_AFTER_FIRST_FRAME) && !first_frame_) {
    pacer_.HoldShow(focus);
    RequestFrame();
    // A first frame that never comes must not leave Bay running with no window.
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE,
        base::BindOnce(&HostWindow::ShowHeld, weak_factory_.GetWeakPtr()),
        kFirstFrameTimeout);
    return;
  }
  if (focus)
    widget_->Show();
  else
    widget_->ShowInactive();
}
void HostWindow::ShowHeld() {
  if (auto focus = pacer_.TakeHeldShow())
    Show(*focus ? NNCORE_GPUI_SHOW_FOCUS : 0);
}
void HostWindow::Place(const nncore_gpui_window_frame* frame,
                       double width,
                       double height) {
  if (!widget_)
    return;
  if (frame) {
    auto rect = FlipFrame({frame->x, frame->y, frame->width, frame->height},
                          PrimaryHeight());
    if (GlobalWindowCoordinates() && frame->has_origin)
      widget_->SetBounds(gfx::Rect(rect.x, rect.y, rect.width, rect.height));
    else
      widget_->SetSize(gfx::Size(rect.width, rect.height));
  } else if (width > 0 && height > 0)
    widget_->CenterWindow(gfx::Size(width, height));
}
nncore_gpui_window_state HostWindow::State() const {
  nncore_gpui_window_state state{};
  state.struct_size = sizeof(state);
  state.modifiers = modifiers_;
  if (!widget_)
    return state;
  auto bounds = widget_->GetWindowBoundsInScreen();
  auto frame = FlipFrame({double(bounds.x()), double(bounds.y()),
                          double(bounds.width()), double(bounds.height())},
                         PrimaryHeight());
  const bool global = GlobalWindowCoordinates();
  state.frame = {global ? frame.x : 0, global ? frame.y : 0, frame.width,
                 frame.height, global};
  const auto content_bounds = root_->GetBoundsInScreen();
  state.content_origin_x = global ? content_bounds.x() : 0;
  state.content_origin_y = global ? content_bounds.y() : 0;
  state.content_width = root_->width();
  state.content_height = root_->height();
  state.scale_factor = widget_->GetCompositor()->device_scale_factor();
  state.flags = (widget_->IsActive() ? NNCORE_GPUI_WINDOW_ACTIVE : 0) |
                (widget_->IsVisible() ? NNCORE_GPUI_WINDOW_VISIBLE : 0) |
                (widget_->IsMaximized() ? NNCORE_GPUI_WINDOW_MAXIMIZED : 0) |
                (widget_->IsMinimized() ? NNCORE_GPUI_WINDOW_MINIMIZED : 0) |
                (widget_->IsFullscreen() ? NNCORE_GPUI_WINDOW_FULLSCREEN : 0) |
                (widget_->GetNativeTheme()->preferred_color_scheme() ==
                         ui::NativeTheme::PreferredColorScheme::kDark
                     ? NNCORE_GPUI_WINDOW_DARK
                     : 0) |
                (widget_->GetZOrderLevel() != ui::ZOrderLevel::kNormal
                     ? NNCORE_GPUI_WINDOW_ON_TOP
                     : 0) |
                (GpuiA11y::IsPlatformActive() ? NNCORE_GPUI_WINDOW_A11Y_ACTIVE
                                              : 0);
  if (auto* screen = display::Screen::Get()) {
    auto cursor = screen->GetCursorScreenPoint();
    views::View::ConvertPointFromScreen(root_, &cursor);
    state.mouse_x = cursor.x();
    state.mouse_y = cursor.y();
    if (root_->GetLocalBounds().Contains(cursor))
      state.flags |= NNCORE_GPUI_WINDOW_HOVERED;
  }
  return state;
}
bool HostWindow::Command(uint32_t command) {
  if (!widget_)
    return false;
  switch (command) {
    case NNCORE_GPUI_COMMAND_ACTIVATE:
      widget_->Activate();
      break;
    case NNCORE_GPUI_COMMAND_MINIMIZE:
      widget_->Minimize();
      break;
    case NNCORE_GPUI_COMMAND_TOGGLE_MAXIMIZE:
      if (widget_->IsMaximized())
        widget_->Restore();
      else
        widget_->Maximize();
      break;
    case NNCORE_GPUI_COMMAND_TOGGLE_FULLSCREEN:
      widget_->SetFullscreen(!widget_->IsFullscreen());
      break;
    case NNCORE_GPUI_COMMAND_RESTORE:
      widget_->Restore();
      break;
    case NNCORE_GPUI_COMMAND_TOGGLE_ON_TOP:
      widget_->SetZOrderLevel(widget_->GetZOrderLevel() ==
                                      ui::ZOrderLevel::kNormal
                                  ? ui::ZOrderLevel::kFloatingWindow
                                  : ui::ZOrderLevel::kNormal);
      break;
    case NNCORE_GPUI_COMMAND_FOCUS_CONTENT:
      root_->RequestFocus();
      break;
    case NNCORE_GPUI_COMMAND_START_MOVE:
      if (!widget_->IsMoveLoopSupported())
        return false;
      base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE,
          base::BindOnce(
              [](base::WeakPtr<HostWindow> self) {
                if (!self || self->detached_ || !self->widget_ ||
                    !self->widget_->IsMoveLoopSupported())
                  return;
                gfx::Vector2d offset;
                if (auto* screen = display::Screen::Get()) {
                  offset = screen->GetCursorScreenPoint() -
                           self->widget_->GetWindowBoundsInScreen().origin();
                }
                self->widget_->PrepareForMoveLoop(
                    views::Widget::MoveLoopSource::kMouse);
                self->widget_->RunMoveLoop(
                    offset, views::Widget::MoveLoopSource::kMouse,
                    views::Widget::MoveLoopEscapeBehavior::kDontHide);
              },
              weak_factory_.GetWeakPtr()));
      return true;
    default:
      return false;
  }
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
  return true;
}
void HostWindow::SetTitle(const std::string& title) {
  if (widget_)
    WindowRegistry::Get().SetTitle(id_, title);
}
void HostWindow::SetOpacity(float opacity) {
  if (widget_)
    widget_->SetOpacity(std::clamp(opacity, 0.f, 1.f));
}
void HostWindow::SetTextInput(const nncore_gpui_text_input& input) {
  if (text_focus_token_ != input.focus_token) {
    text_focus_token_ = input.focus_token;
    key_focus_.Invalidate();
  }
  if (root_)
    root_->Configure(input);
}
void HostWindow::SetA11yTree(const std::string& tree_json) {
  if (!detached_ && a11y_)
    a11y_->ApplyTreeJson(tree_json);
}
void HostWindow::SetCursor(uint32_t cursor) {
  if (!detached_ && root_)
    root_->SetPointerCursor(CursorTypeFor(cursor));
}
void HostWindow::DispatchA11yAction(uint64_t node_id,
                                    const std::string& action_json) {
  if (detached_ ||
      delegate_.struct_size <
          offsetof(nncore_gpui_window_delegate, a11y_action) +
              sizeof(delegate_.a11y_action) ||
      !delegate_.a11y_action) {
    return;
  }
  delegate_.a11y_action(delegate_.context, node_id, Borrow(action_json));
}
void HostWindow::OnA11yModeChanged() {
  if (!detached_ && widget_)
    Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
}
void HostWindow::RequestFrame() {
  if (!widget_ || !pacer_.Request())
    return;
  if (!widget_->IsVisible()) {
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(&HostWindow::OnAnimationStep, weak_factory_.GetWeakPtr(),
                       base::TimeTicks()));
    return;
  }
  observing_compositor_ = widget_->GetCompositor();
  observing_compositor_->AddAnimationObserver(this);
}
void HostWindow::StopFrameObservation() {
  if (observing_compositor_)
    observing_compositor_->RemoveAnimationObserver(this);
  observing_compositor_ = nullptr;
}
bool HostWindow::NeedsStateSync() const {
  if (state_dirty_ || !last_state_)
    return true;
  if (!widget_)
    return false;
  if (widget_->GetCompositor()->device_scale_factor() !=
      last_state_->scale_factor)
    return true;
  const bool fullscreen = widget_->IsFullscreen();
  if (fullscreen != fullscreen_ || modifiers_ != last_state_->modifiers)
    return true;
  constexpr uint32_t kCheapFlagsMask =
      NNCORE_GPUI_WINDOW_ACTIVE | NNCORE_GPUI_WINDOW_VISIBLE |
      NNCORE_GPUI_WINDOW_MAXIMIZED | NNCORE_GPUI_WINDOW_MINIMIZED |
      NNCORE_GPUI_WINDOW_FULLSCREEN | NNCORE_GPUI_WINDOW_ON_TOP;
  const uint32_t cheap_flags =
      (widget_->IsActive() ? NNCORE_GPUI_WINDOW_ACTIVE : 0) |
      (widget_->IsVisible() ? NNCORE_GPUI_WINDOW_VISIBLE : 0) |
      (widget_->IsMaximized() ? NNCORE_GPUI_WINDOW_MAXIMIZED : 0) |
      (widget_->IsMinimized() ? NNCORE_GPUI_WINDOW_MINIMIZED : 0) |
      (fullscreen ? NNCORE_GPUI_WINDOW_FULLSCREEN : 0) |
      (widget_->GetZOrderLevel() != ui::ZOrderLevel::kNormal
           ? NNCORE_GPUI_WINDOW_ON_TOP
           : 0);
  return (last_state_->flags & kCheapFlagsMask) != cheap_flags;
}
void HostWindow::OnAnimationStep(base::TimeTicks) {
  StopFrameObservation();
  if (!detached_ && pacer_.Step()) {
    if (NeedsStateSync())
      Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
    delegate_.frame(delegate_.context);
  }
}
void HostWindow::OnCompositingShuttingDown(ui::Compositor*) {
  StopFrameObservation();
  Detach();
}
void HostWindow::Notify(uint32_t events) {
  if (detached_)
    return;
  state_dirty_ = false;
  auto state = State();
  const bool fullscreen = state.flags & NNCORE_GPUI_WINDOW_FULLSCREEN;
  if (fullscreen != fullscreen_) {
    events |= fullscreen ? NNCORE_GPUI_WINDOW_EVENT_FULLSCREEN_ENTERED
                         : NNCORE_GPUI_WINDOW_EVENT_FULLSCREEN_EXITED;
    fullscreen_ = fullscreen;
    if (menu_bar_) {
      menu_bar_->SetFullscreen(fullscreen);
      LayoutContent();
      state = State();
    }
  }
  if (events == NNCORE_GPUI_WINDOW_EVENT_STATE && last_state_ &&
      StateEquals(*last_state_, state))
    return;
  last_state_ = state;
  delegate_.state(delegate_.context, events, &state);
}
void HostWindow::OnWidgetDestroying(views::Widget*) {
  closing_ = true;
  close_target_ = {};
  Notify(NNCORE_GPUI_WINDOW_EVENT_CLOSED);
  Detach();
}
void HostWindow::OnWidgetBoundsChanged(views::Widget*, const gfx::Rect&) {
  ObserveKeyFocus();
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE | NNCORE_GPUI_WINDOW_EVENT_FRAME);
}
void HostWindow::OnWidgetActivationChanged(views::Widget*, bool active) {
  key_focus_.Invalidate();
#if BUILDFLAG(IS_WIN)
  if (active)
    InvalidateWinWheelSettings();
#endif
  if (!active) {
    CancelSystemMenu();
    if (menu_bar_)
      menu_bar_->Cancel();
  }
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE |
         (active ? NNCORE_GPUI_WINDOW_EVENT_FOCUS : 0));
}
void HostWindow::OnWindowFocused(aura::Window*, aura::Window*) {
  key_focus_.Invalidate();
}
void HostWindow::ObserveKeyFocus() {
  auto* focus = widget_
                    ? aura::client::GetFocusClient(widget_->GetNativeWindow())
                    : nullptr;
  if (focus_observation_.GetSource() == focus)
    return;
  key_focus_.Invalidate();
  focus_observation_.Reset();
  if (focus)
    focus_observation_.Observe(focus);
}
void HostWindow::OnWidgetVisibilityChanged(views::Widget*, bool) {
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
}
void HostWindow::OnWidgetThemeChanged(views::Widget*) {
  Notify(NNCORE_GPUI_WINDOW_EVENT_STATE);
}
std::optional<uint64_t> HostWindow::HitTest(float x, float y) const {
  uint64_t id = 0;
  if (!detached_ && delegate_.hit_test(delegate_.context, x, y, &id))
    return id;
  return std::nullopt;
}
content::WebContents* HostWindow::Page(uint64_t view) const {
  const auto it = pages_.find(view);
  return session_ && it != pages_.end() ? session_->PageForLease(it->second)
                                        : nullptr;
}
bool HostWindow::AttachPage(uint64_t view, uint64_t lease) {
  if (!session_ || !session_->PageForLease(lease))
    return false;
  for (const auto& [id, current] : pages_)
    if (id != view && current == lease)
      return false;
  pages_[view] = lease;
  return true;
}
uint64_t HostWindow::SetLoadingPill(uint64_t view,
                                    uint64_t lease,
                                    const nncore_gpui_loading_pill* style) {
  if (!composition_ || !pages_.contains(view))
    return 0;
  return composition_->SetLoadingPill(view, lease, style);
}
bool HostWindow::DetachPage(uint64_t view) {
  key_focus_.Invalidate();
  if (composition_)
    composition_->DetachPage(view);
  return pages_.erase(view) != 0;
}
void HostWindow::DetachTransfer(const std::string& key) {
  std::vector<uint64_t> detach;
  for (const auto& [view, lease] : pages_) {
    auto* contents = session_ ? session_->PageForLease(lease) : nullptr;
    if (contents && TabBroker::Get().KeyFor(contents) == key) {
      host_->CancelPage(this, lease);
      detach.push_back(view);
    }
  }
  for (auto view : detach)
    DetachPage(view);
  if (!detach.empty())
    keys_.Clear();
}
void HostWindow::ReplacePageContents(content::WebContents* old_contents,
                                     content::WebContents* new_contents,
                                     uint64_t lease) {
  if (detached_ || !session_ || !old_contents || !new_contents)
    return;
  bool owned = false;
  for (const auto& [view, current] : pages_) {
    if (current == lease) {
      owned = true;
      break;
    }
  }
  if (!owned || session_->PageForLease(lease) != new_contents)
    return;
  session_->engine_services().TrackTab(new_contents);
  if (composition_ && composition_->ReplacePage(old_contents, new_contents))
    RequestFrame();
}
bool HostWindow::FocusPage(uint64_t lease) {
  if (!session_ || !session_->ActivatePage(lease))
    return false;
  for (const auto& [view, current] : pages_)
    if (current == lease)
      return composition_ && composition_->FocusPage(view);
  return false;
}
bool HostWindow::UnmountPage(uint64_t lease) {
  if (!session_)
    return false;
  host_->CancelPage(this, lease);
  std::vector<uint64_t> detach;
  for (const auto& [view, current] : pages_)
    if (current == lease)
      detach.push_back(view);
  for (auto view : detach)
    DetachPage(view);
  keys_.Clear();
  return session_->UnmountPage(lease);
}
int HostWindow::Reserve(const nncore_gpui_frame_params& params,
                        uint64_t* token) {
  if (!composition_)
    return NNCORE_GPUI_RESERVE_UNAVAILABLE;
  const auto result =
      composition_->ReserveFrame({params.generation, params.pixel_width,
                                  params.pixel_height, params.scale_factor});
  *token = result.token;
  switch (result.status) {
    case ReserveStatus::kReady:
      return NNCORE_GPUI_RESERVE_READY;
    case ReserveStatus::kDeferred:
      return NNCORE_GPUI_RESERVE_DEFERRED;
    case ReserveStatus::kUnavailable:
      return NNCORE_GPUI_RESERVE_UNAVAILABLE;
  }
}
int HostWindow::Submit(uint64_t token, const nncore_gpui_frame& frame) {
  if (!composition_ || composition_->SubmitReservedFrame(token, frame) !=
                           ReservedSubmitResult::kAccepted)
    return NNCORE_GPUI_SUBMIT_TERMINAL;
  first_frame_ = true;
  ShowHeld();
  return NNCORE_GPUI_SUBMIT_ACCEPTED;
}
bool HostWindow::Cancel(uint64_t token) {
  return composition_ && composition_->CancelReservation(token);
}
void HostWindow::DispatchKey(const ui::KeyEvent& event,
                             bool before_page,
                             uint64_t token) {
  const uint32_t next_modifiers = ModifiersFromEventFlags(event.flags());
  if (next_modifiers != modifiers_) {
    modifiers_ = next_modifiers;
    MarkStateDirty();
  }
  const auto key = KeyName(event.key_code());
  nncore_gpui_key_event value{};
  value.struct_size = sizeof(value);
  value.kind = IsModifierKey(event.key_code()) ? NNCORE_GPUI_KEY_MODIFIERS
               : event.type() == ui::EventType::kKeyReleased
                   ? NNCORE_GPUI_KEY_UP
                   : NNCORE_GPUI_KEY_DOWN;
  value.modifiers = modifiers_;
  value.is_repeat = event.is_repeat();
  value.key = Borrow(key);
  value.key_char = Borrow("");
  if (before_page)
    delegate_.key_before_page(delegate_.context, &value, token);
  else
    delegate_.key_dispatch(delegate_.context, &value, token);
}
ui::EventDispatchDetails HostWindow::RewriteEvent(
    const ui::Event& event,
    const Continuation continuation) {
  if (detached_ || !widget_ || !widget_->IsActive() || !event.IsKeyEvent())
    return SendEvent(continuation, &event);
  ObserveKeyFocus();
  const auto& key = *event.AsKeyEvent();
  menu_event_flags_ = key.flags();
  // While the bar holds Views focus (Alt, F10 or a mnemonic) or tracks an
  // open menu, it owns the keyboard: GPUI gets no first refusal.
  if (menu_bar_ && (menu_bar_->entered() || menu_bar_->tracking())) {
    if (!key.is_char() && menu_bar_->HandleKey(key))
      return DiscardEvent(continuation);
    return SendEvent(continuation, &event);
  }
  // Context menus run independently of the menu bar. Let Views handle
  // navigation and dismissal before GPUI can consume those keys.
  if (views::MenuController::GetForOwnerWidget(widget_))
    return SendEvent(continuation, &event);
  if (key.is_char()) {
    if (keys_.Follow({std::make_unique<ui::KeyEvent>(key), continuation,
                     key_focus_.epoch()}))
      return DiscardEvent(continuation);
    return SendEvent(continuation, &event);
  }
  bool page_focused = false;
  for (const auto& [view, lease] : pages_) {
    auto* page = session_->PageForLease(lease);
    auto* native = page ? page->GetRenderWidgetHostView() : nullptr;
    if (native && native->HasFocus()) {
      page_focused = true;
      break;
    }
  }
  const uint32_t modifiers = ModifiersFromEventFlags(key.flags());
  const bool native_ime =
      !page_focused && root_ && root_->HasFocus() &&
      ImeOwnsKey(root_->HasCompositionText(), key.key_code(), modifiers);
  const auto token =
      keys_.Offer({std::make_unique<ui::KeyEvent>(key), continuation,
                   key_focus_.epoch(), native_ime});
  if (native_ime) {
    if (modifiers_ != modifiers) {
      modifiers_ = modifiers;
      MarkStateDirty();
    }
    ReplyKey(token, false);
  } else {
    DispatchKey(key, page_focused, token);
  }
  return DiscardEvent(continuation);
}
void HostWindow::DeliverPagePointer(const PendingPagePointer& event) {
  if (detached_ || !session_ || !event.page)
    return;
  const auto current = pages_.find(event.view);
  if (current == pages_.end() || current->second != event.lease ||
      session_->PageForLease(event.lease) != event.page.get())
    return;
  delegate_.page_pointer(delegate_.context, &event.value, event.generation);
}
void HostWindow::FlushPendingPageMove(uint64_t token) {
  if (detached_ || token != pending_page_move_token_)
    return;
  pending_page_move_scheduled_ = false;
  if (auto move = std::exchange(pending_page_move_, std::nullopt))
    DeliverPagePointer(*move);
}
void HostWindow::OnMouseEvent(ui::MouseEvent* event) {
  if (detached_ || !widget_ || !root_ || !session_ || !event->target())
    return;
  uint32_t kind;
  switch (event->type()) {
    case ui::EventType::kMousePressed:
      kind = NNCORE_GPUI_POINTER_DOWN;
      break;
    case ui::EventType::kMouseReleased:
      kind = NNCORE_GPUI_POINTER_UP;
      break;
    case ui::EventType::kMouseMoved:
    case ui::EventType::kMouseDragged:
      kind = NNCORE_GPUI_POINTER_MOVE;
      break;
    case ui::EventType::kMouseExited:
      kind = NNCORE_GPUI_POINTER_EXIT;
      break;
    default:
      return;
  }
  MarkStateDirty();
  auto* target = static_cast<aura::Window*>(event->target());
  for (const auto& [view, lease] : pages_) {
    auto* page = session_->PageForLease(lease);
    auto* native = page ? page->GetNativeView() : nullptr;
    if (!native || !native->Contains(target))
      continue;
    gfx::Point point = event->location();
    aura::Window::ConvertPointToTarget(target, widget_->GetNativeWindow(),
                                       &point);
    views::View::ConvertPointFromWidget(root_, &point);
    nncore_gpui_pointer_event value{};
    value.struct_size = sizeof(value);
    value.kind = kind;
    value.button = ButtonFromEventFlags(kind == NNCORE_GPUI_POINTER_MOVE
                                            ? event->flags()
                                            : event->changed_button_flags());
    value.click_count = event->GetClickCount();
    value.modifiers = ModifiersFromEventFlags(event->flags());
    value.x = point.x();
    value.y = point.y();
    PendingPagePointer pending{view, lease, page->GetWeakPtr(), value,
                               composition_->generation()};
    // Observation only. Chrome receives this event unchanged. Defer app work
    // until native dispatch unwinds and discard observations of moved pages.
    if (event->type() == ui::EventType::kMouseMoved) {
      // Coalesce high-poll mouse moves into a single pending slot instead of
      // allocating and posting a task for every move.
      pending_page_move_ = std::move(pending);
      if (!pending_page_move_scheduled_) {
        pending_page_move_scheduled_ = true;
        const uint64_t token = ++pending_page_move_token_;
        base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
            FROM_HERE, base::BindOnce(&HostWindow::FlushPendingPageMove,
                                      weak_factory_.GetWeakPtr(), token));
      }
      return;
    }
    // Preserve strict ordering: fold any queued move ahead of this discrete
    // pointer event and invalidate the older flush task.
    auto prior_move = std::exchange(pending_page_move_, std::nullopt);
    pending_page_move_scheduled_ = false;
    ++pending_page_move_token_;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(
            [](base::WeakPtr<HostWindow> self,
               std::optional<PendingPagePointer> prior,
               PendingPagePointer current) {
              if (!self || self->detached_)
                return;
              if (prior)
                self->DeliverPagePointer(*prior);
              self->DeliverPagePointer(current);
            },
            weak_factory_.GetWeakPtr(), std::move(prior_move),
            std::move(pending)));
    return;
  }
}
void HostWindow::OnKeyEvent(ui::KeyEvent* event) {
  if (detached_ || !session_)
    return;
  if (!root_->HasFocus())
    return;
  // This is after native IME. Bindings were already offered before IME by
  // RewriteEvent. Prevent Textfield default editing without resetting IME or
  // suppressing its pending InsertChar/InsertText, unlike StopPropagation.
  event->SetHandled();
}
bool HostWindow::ReplyKey(uint64_t token, bool handled) {
  ObserveKeyFocus();
  if (!keys_.Answer(token, handled))
    return false;
  while (auto next = keys_.Pop([](const HeldKey& key) {
    return key.event->type() == ui::EventType::kKeyReleased;
  })) {
    if (next->second && widget_ &&
        key_focus_.CanResume(next->first.focus_epoch, widget_->IsActive())) {
      // The bar takes keys, never their chars: those follow or drop with them.
      if (menu_bar_ && !next->first.native_ime &&
          !next->first.event->is_char() &&
          menu_bar_->HandleKey(*next->first.event)) {
        keys_.ConsumeFollowers();
        continue;
      }
      const auto details =
          SendEvent(next->first.continuation, next->first.event.get());
      if (details.dispatcher_destroyed || detached_)
        break;
    }
  }
  return true;
}

}  // namespace bay::gpui

