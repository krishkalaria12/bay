// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_NN_SHELL_MENU_TYPES_H_
#define BAY_CORE_NN_SHELL_MENU_TYPES_H_
#include <cstdint>
#include <optional>
#include <set>
#include <string>
#include <vector>
#include "base/functional/callback.h"
namespace nncore {
struct ShellMenuItem {
  bool separator = false;
  std::string id;
  std::u16string title;
  // Legacy display hint. `key` and `modifiers` define an actual accelerator.
  std::u16string shortcut;
  std::u16string key;
  std::vector<std::string> modifiers;
  std::string selector;
  std::string symbol;
  std::string image;
  std::string role;
  std::optional<uint32_t> swatch;
  bool enabled = true;
  std::optional<bool> checked;
  bool hidden = false;
  bool alternate = false;
  std::optional<std::vector<ShellMenuItem>> children;
};

// Captured before showing a menu. Availability is a cached focus snapshot,
// never a synchronous call into Rust. Dispatch must enqueue an owned event for
// that exact parent/focus target and revalidate its lifetime and focus there.
// Missing bindings disable selectors, including editing actions. Callbacks may
// outlive the request; they must capture weak native/session references.
struct ShellMenuActions {
  std::set<std::string> available;
  base::RepeatingCallback<void(std::string)> dispatch;
  // Native cached modifier state when the triggering interaction occurred.
  // Supplies the initial alternate visibility before another key event.
  int event_flags = 0;
};

struct ShellMenuSelection {
  std::string id;
  std::string selector;
};

}  // namespace nncore
#endif  // BAY_CORE_NN_SHELL_MENU_TYPES_H_
