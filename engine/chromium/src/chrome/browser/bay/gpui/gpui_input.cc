// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/gpui_input.h"

#include <limits>
#include "bay/core/public/nncore_gpui_host.h"
#include "ui/events/event_constants.h"
#include "ui/events/keycodes/keyboard_codes.h"

namespace bay::gpui {

uint32_t ModifiersFromEventFlags(int flags) {
  uint32_t modifiers = 0;
  if (flags & ui::EF_SHIFT_DOWN)
    modifiers |= NNCORE_GPUI_MOD_SHIFT;
  if ((flags & ui::EF_CONTROL_DOWN) && !(flags & ui::EF_ALTGR_DOWN))
    modifiers |= NNCORE_GPUI_MOD_CONTROL;
  // AltGr types characters; GPUI must not read it as an Alt shortcut.
  if ((flags & ui::EF_ALT_DOWN) && !(flags & ui::EF_ALTGR_DOWN))
    modifiers |= NNCORE_GPUI_MOD_ALT;
  if (flags & ui::EF_COMMAND_DOWN)
    modifiers |= NNCORE_GPUI_MOD_PLATFORM;
  if (flags & ui::EF_FUNCTION_DOWN)
    modifiers |= NNCORE_GPUI_MOD_FUNCTION;
  if (flags & ui::EF_CAPS_LOCK_ON)
    modifiers |= NNCORE_GPUI_MOD_CAPS_LOCK;
  return modifiers;
}

uint32_t ButtonFromEventFlags(int flags) {
  if (flags & ui::EF_LEFT_MOUSE_BUTTON)
    return NNCORE_GPUI_BUTTON_LEFT;
  if (flags & ui::EF_MIDDLE_MOUSE_BUTTON)
    return NNCORE_GPUI_BUTTON_MIDDLE;
  if (flags & ui::EF_RIGHT_MOUSE_BUTTON)
    return NNCORE_GPUI_BUTTON_RIGHT;
  if (flags & ui::EF_BACK_MOUSE_BUTTON)
    return NNCORE_GPUI_BUTTON_BACK;
  if (flags & ui::EF_FORWARD_MOUSE_BUTTON)
    return NNCORE_GPUI_BUTTON_FORWARD;
  return NNCORE_GPUI_BUTTON_NONE;
}

float WheelDistance(float ticks, uint32_t lines, float page) {
  constexpr float kPixelsPerLine = 100.0f / 3.0f;
  return ticks * (lines == std::numeric_limits<uint32_t>::max()
                      ? page
                      : lines * kPixelsPerLine);
}

bool IsModifierKey(int keyboard_code) {
  switch (keyboard_code) {
    case ui::VKEY_SHIFT:
    case ui::VKEY_LSHIFT:
    case ui::VKEY_RSHIFT:
    case ui::VKEY_CONTROL:
    case ui::VKEY_LCONTROL:
    case ui::VKEY_RCONTROL:
    case ui::VKEY_MENU:
    case ui::VKEY_LMENU:
    case ui::VKEY_RMENU:
    case ui::VKEY_LWIN:
    case ui::VKEY_RWIN:
    case ui::VKEY_CAPITAL:
    case ui::VKEY_ALTGR:
      return true;
    default:
      return false;
  }
}

bool ImeOwnsKey(bool composing, int keyboard_code, uint32_t modifiers) {
  return composing && !IsModifierKey(keyboard_code) &&
         !(modifiers & (NNCORE_GPUI_MOD_CONTROL | NNCORE_GPUI_MOD_ALT |
                        NNCORE_GPUI_MOD_PLATFORM | NNCORE_GPUI_MOD_FUNCTION));
}

std::string KeyName(int code) {
  if (code >= ui::VKEY_A && code <= ui::VKEY_Z)
    return std::string(1, static_cast<char>('a' + (code - ui::VKEY_A)));
  if (code >= ui::VKEY_0 && code <= ui::VKEY_9)
    return std::string(1, static_cast<char>('0' + (code - ui::VKEY_0)));
  if (code >= ui::VKEY_NUMPAD0 && code <= ui::VKEY_NUMPAD9)
    return std::string(1, static_cast<char>('0' + (code - ui::VKEY_NUMPAD0)));
  if (code >= ui::VKEY_F1 && code <= ui::VKEY_F24)
    return "f" + std::to_string(code - ui::VKEY_F1 + 1);
  switch (code) {
    case ui::VKEY_BACK:
      return "backspace";
    case ui::VKEY_TAB:
      return "tab";
    case ui::VKEY_RETURN:
      return "enter";
    case ui::VKEY_ESCAPE:
      return "escape";
    case ui::VKEY_SPACE:
      return "space";
    case ui::VKEY_PRIOR:
      return "pageup";
    case ui::VKEY_NEXT:
      return "pagedown";
    case ui::VKEY_END:
      return "end";
    case ui::VKEY_HOME:
      return "home";
    case ui::VKEY_LEFT:
      return "left";
    case ui::VKEY_UP:
      return "up";
    case ui::VKEY_RIGHT:
      return "right";
    case ui::VKEY_DOWN:
      return "down";
    case ui::VKEY_INSERT:
      return "insert";
    case ui::VKEY_DELETE:
      return "delete";
    case ui::VKEY_APPS:
      return "menu";
    case ui::VKEY_MULTIPLY:
      return "*";
    case ui::VKEY_ADD:
      return "+";
    case ui::VKEY_SUBTRACT:
    case ui::VKEY_OEM_MINUS:
      return "-";
    case ui::VKEY_DECIMAL:
    case ui::VKEY_OEM_PERIOD:
      return ".";
    case ui::VKEY_DIVIDE:
    case ui::VKEY_OEM_2:
      return "/";
    case ui::VKEY_OEM_1:
      return ";";
    case ui::VKEY_OEM_PLUS:
      return "=";
    case ui::VKEY_OEM_COMMA:
      return ",";
    case ui::VKEY_OEM_3:
      return "`";
    case ui::VKEY_OEM_4:
      return "[";
    case ui::VKEY_OEM_5:
    case ui::VKEY_OEM_102:
      return "\\";
    case ui::VKEY_OEM_6:
      return "]";
    case ui::VKEY_OEM_7:
      return "'";
    default:
      return std::string();
  }
}

void ImeSnapshot::Update(const nncore_gpui_text_input& value,
                         std::u16string surrounding) {
  if (value.focus_token == input.focus_token &&
      value.edit_serial < input.edit_serial) {
    input.caret = value.caret;
    input.type = value.type;
    return;
  }
  input = value;
  input.surrounding_text = {nullptr, 0};
  text = std::move(surrounding);
}
std::optional<std::u16string> ImeSnapshot::Text(int32_t start,
                                                int32_t end) const {
  if (!input.has_text || start < 0 || end < start ||
      static_cast<uint32_t>(start) < input.text_start ||
      static_cast<uint64_t>(end) > input.text_start + text.size())
    return std::nullopt;
  return text.substr(start - input.text_start, end - start);
}
bool ImeSnapshot::Replace(int32_t start,
                          int32_t end,
                          const std::u16string& replacement) {
  if (start < 0 || end < start ||
      replacement.size() >
          static_cast<size_t>(std::numeric_limits<int32_t>::max() - start))
    return false;
  if (Text(start, end))
    text.replace(start - input.text_start, end - start, replacement);
  else
    input.has_text = 0;
  input.selection_start = input.selection_end =
      start + static_cast<int32_t>(replacement.size());
  input.composition_start = input.composition_end = -1;
  return true;
}

TopLeftRect FlipFrame(const TopLeftRect& rect, double primary_height) {
  // The same flip converts both ways: y' = H - (y + h).
  return {rect.x, primary_height - (rect.y + rect.height), rect.width,
          rect.height};
}

}  // namespace bay::gpui
