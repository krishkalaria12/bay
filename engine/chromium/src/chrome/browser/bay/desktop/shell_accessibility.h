// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_SHELL_ACCESSIBILITY_H_
#define CHROME_BROWSER_BAY_DESKTOP_SHELL_ACCESSIBILITY_H_

#include <optional>
#include <string>

#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/values.h"
#include "ui/native_theme/native_theme_observer.h"

namespace ui {
class NativeTheme;
}

namespace bay {
// UI-sequence observer and query surface for system accessibility display
// preferences (reduceMotion and increaseContrast) on Windows and Linux.
class ShellAccessibility final : public ui::NativeThemeObserver {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;
  using EventSink = base::RepeatingCallback<void(bool, bool)>;
  struct Preferences {
    bool reduce_motion = false;
    bool increase_contrast = false;
    bool operator==(const Preferences&) const = default;
  };

  ShellAccessibility();
  ~ShellAccessibility() override;
  ShellAccessibility(const ShellAccessibility&) = delete;
  ShellAccessibility& operator=(const ShellAccessibility&) = delete;

  // Each connection gets a coalesced current-state event; replacing or clearing
  // the sink cancels old queued delivery.
  void SetEventSink(EventSink sink);
  static Preferences Current();
  static base::ListValue SupportedMethods();
  // An unhandled method leaves callback untouched.
  static bool Dispatch(const std::string& module,
                       const std::string& method,
                       const base::ListValue& args,
                       Response& callback);

 private:
  void OnNativeThemeUpdated(ui::NativeTheme* theme) override;
  void ScheduleEvent();
  void DeliverEvent();

  EventSink event_sink_;
  std::optional<Preferences> last_preferences_;
  bool event_pending_ = false;
  base::ScopedObservation<ui::NativeTheme, ui::NativeThemeObserver>
      native_observation_{this};
  base::WeakPtrFactory<ShellAccessibility> weak_factory_{this};
};
}  // namespace bay
#endif  // CHROME_BROWSER_BAY_DESKTOP_SHELL_ACCESSIBILITY_H_
