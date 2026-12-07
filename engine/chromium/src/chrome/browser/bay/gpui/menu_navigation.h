// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_MENU_NAVIGATION_H_
#define CHROME_BROWSER_BAY_GPUI_MENU_NAVIGATION_H_

#include <cstddef>
#include <optional>

namespace bay::gpui {
// A lone Alt release enters the bar. AltGr, repeats and Alt chords never do.
class MenuNavigation {
 public:
  void AltDown(bool eligible, bool repeat) {
    if (!repeat)
      alt_pending_ = eligible;
  }
  bool AltUp() {
    const bool enter = alt_pending_;
    alt_pending_ = false;
    return enter;
  }
  void OtherKey() { alt_pending_ = false; }
  void Reset() {
    alt_pending_ = false;
    selected_.reset();
  }
  void Select(size_t index) { selected_ = index; }
  std::optional<size_t> selected() const { return selected_; }
  size_t Step(size_t count, bool forward) {
    if (!count) {
      selected_.reset();
      return 0;
    }
    selected_ = selected_ ? (*selected_ + (forward ? 1 : count - 1)) % count
                          : 0;
    return *selected_;
  }

 private:
  bool alt_pending_ = false;
  std::optional<size_t> selected_;
};
}  // namespace bay::gpui
#endif
