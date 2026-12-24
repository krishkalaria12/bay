// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_GPUI_INPUT_H_
#define CHROME_BROWSER_BAY_GPUI_GPUI_INPUT_H_

#include <cstdint>
#include <deque>
#include <map>
#include <optional>
#include <string>
#include <utility>
#include "bay/core/public/nncore_gpui_host.h"

// Pure input translation and bookkeeping for the GPUI host: no Views, Aura or
// base dependencies, so it runs in plain unit tests on any machine.
namespace bay::gpui {

// ui::EventFlags (ui/events/event_constants.h) to NNCORE_GPUI_MOD_*.
uint32_t ModifiersFromEventFlags(int flags);
// The button ui::MouseEvent::changed_button_flags() (or the held buttons for
// a move) names, as NNCORE_GPUI_BUTTON_*. The lowest-numbered held button
// wins: left, then middle, right, back, forward.
uint32_t ButtonFromEventFlags(int flags);

// How far one Windows wheel event scrolls, in DIPs: the same distance a page
// moves (ui/events/blink/web_input_event_builders_win.cc). `ticks` is in notches
// and `lines` the system's setting, whose largest value means a page at a time.
float WheelDistance(float ticks, uint32_t lines, float page);

// GPUI's keystroke name for a ui::KeyboardCode. Letters and digits are
// lowercase ASCII, named keys use GPUI's names ("enter", "pageup", "f12"),
// and US-layout punctuation keys map to their unshifted character. Returns an
// empty string for keys GPUI has no name for (lone modifiers, media keys).
std::string KeyName(int keyboard_code);
// Whether the code is only a modifier (shift, control, alt, meta, caps lock).
bool IsModifierKey(int keyboard_code);
// Composition editing belongs to native IME; modified shortcuts still reach GPUI.
bool ImeOwnsKey(bool composing, int keyboard_code, uint32_t modifiers);

// Retained keys belong to the focus that received them. An A -> B -> A
// transition still invalidates A's old keys, as does deactivation/reactivation.
class KeyFocus {
 public:
  uint64_t epoch() const { return epoch_; }
  void Invalidate() { ++epoch_; }
  bool CanResume(uint64_t epoch, bool active) const {
    return active && epoch == epoch_;
  }

 private:
  uint64_t epoch_ = 0;
};

// Keys held for GPUI's key_before_page answer, in arrival order per page.
// Answers resolve the head of the queue only once it is first: a later key
// waits for the one before it, so a page never sees keys out of order.
template <typename Key>
class HeldKeys {
 public:
  // Holds a key GPUI is asked about. Returns its nonzero token.
  uint64_t Offer(Key key) {
    const uint64_t token = ++next_token_;
    queue_.push_back({token, std::move(key), State::kPending});
    return token;
  }
  // A key that follows a held one (its char or key-up) and waits behind it.
  // Returns false when nothing is held, so the caller delivers it at once.
  bool Follow(Key key) {
    if (queue_.empty())
      return false;
    queue_.push_back({0, std::move(key), State::kFollower});
    return true;
  }
  // Records GPUI's answer. False for an unknown or already answered token.
  bool Answer(uint64_t token, bool handled) {
    for (auto& entry : queue_) {
      if (entry.token == token && token && entry.answer == State::kPending) {
        entry.answer = handled ? State::kHandled : State::kPage;
        return true;
      }
    }
    return false;
  }
  // The next key ready to leave the queue, in order: second is true when the
  // page receives it. Followers of a key GPUI handled are dropped with it
  // until the next offered key, except key-ups, which the page always gets so
  // its pressed state stays balanced (IsKeyUp decides).
  template <typename IsKeyUp>
  std::optional<std::pair<Key, bool>> Pop(IsKeyUp is_key_up) {
    while (!queue_.empty()) {
      auto& head = queue_.front();
      if (head.answer == State::kPending)
        return std::nullopt;
      if (head.answer == State::kFollower) {
        const bool deliver = !dropping_ || is_key_up(head.key);
        auto key = std::move(head.key);
        queue_.pop_front();
        if (deliver)
          return std::make_pair(std::move(key), true);
        continue;
      }
      dropping_ = head.answer == State::kHandled;
      auto key = std::move(head.key);
      const bool to_page = !dropping_;
      queue_.pop_front();
      return std::make_pair(std::move(key), to_page);
    }
    dropping_ = false;
    return std::nullopt;
  }
  bool empty() const { return queue_.empty(); }
  // A native menu consumed a key after GPUI declined it. Its character
  // followers must be dropped by the same queue, just like a GPUI binding.
  void ConsumeFollowers() { dropping_ = true; }
  // The page or window went away: nothing held is delivered.
  void Clear() {
    queue_.clear();
    dropping_ = false;
  }

 private:
  enum class State { kPending, kFollower, kHandled, kPage };
  struct Entry {
    uint64_t token;
    Key key;
    State answer;
  };
  std::deque<Entry> queue_;
  uint64_t next_token_ = 0;
  bool dropping_ = false;
};

// The bounded GPUI surrounding-text snapshot used for synchronous native IME
// queries. Offsets count UTF-16 code units, including surrogate pairs. Native
// edits update this shadow until the queued GPUI edit publishes a fresh
// snapshot.
class ImeSnapshot {
 public:
  void Update(const nncore_gpui_text_input& input, std::u16string text);
  bool Replace(int32_t start, int32_t end, const std::u16string& text);
  std::optional<std::u16string> Text(int32_t start, int32_t end) const;
  nncore_gpui_text_input input{};
  std::u16string text;
};

// Bottom-left-origin window frames (bay_engine::host::WindowFrame) from
// top-left screen rectangles, relative to the primary display's height.
struct TopLeftRect {
  double x;
  double y;
  double width;
  double height;
};
TopLeftRect FlipFrame(const TopLeftRect& rect, double primary_height);

// Coalesces frame requests and remembers whether a window waits for its
// first accepted frame before showing.
class FramePacer {
 public:
  // True when this request starts a new wait for the next compositor step.
  bool Request() { return !std::exchange(requested_, true); }
  // A compositor step: true when the delegate gets its frame callback.
  bool Step() { return std::exchange(requested_, false); }
  bool requested() const { return requested_; }
  void HoldShow(bool focus) { held_show_ = focus ? kFocus : kInactive; }
  // The first frame was accepted: the held show, if any, happens once.
  std::optional<bool> TakeHeldShow() {
    if (held_show_ == kNone)
      return std::nullopt;
    const bool focus = held_show_ == kFocus;
    held_show_ = kNone;
    return focus;
  }

 private:
  enum HeldShow { kNone, kFocus, kInactive };
  bool requested_ = false;
  HeldShow held_show_ = kNone;
};

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_GPUI_INPUT_H_
