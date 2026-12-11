// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/shell_accessibility.h"

#include <utility>

#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "base/task/single_thread_task_runner.h"
#include "ui/color/color_provider_key.h"
#include "ui/gfx/animation/animation.h"
#include "ui/native_theme/native_theme.h"

namespace bay {
namespace {
std::string Success(base::Value value = {}) {
  return base::WriteJson(base::DictValue().Set("value", std::move(value)))
      .value_or("{}");
}
}  // namespace

ShellAccessibility::ShellAccessibility() = default;
ShellAccessibility::~ShellAccessibility() {
  SetEventSink({});
}

void ShellAccessibility::SetEventSink(EventSink sink) {
  weak_factory_.InvalidateWeakPtrs();
  event_pending_ = false;
  last_preferences_.reset();
  native_observation_.Reset();
  event_sink_ = std::move(sink);
  if (!event_sink_)
    return;
  if (auto* theme = ui::NativeTheme::GetInstanceForNativeUi())
    native_observation_.Observe(theme);
  ScheduleEvent();
}

// static
ShellAccessibility::Preferences ShellAccessibility::Current() {
  const auto* theme = ui::NativeTheme::GetInstanceForNativeUi();
  const bool increase_contrast =
      theme &&
      (theme->preferred_contrast() == ui::NativeTheme::PreferredContrast::kMore ||
       theme->forced_colors() != ui::ColorProviderKey::ForcedColors::kNone);
  const bool reduce_motion = !gfx::Animation::ShouldRenderRichAnimation();
  return {reduce_motion, increase_contrast};
}

void ShellAccessibility::OnNativeThemeUpdated(ui::NativeTheme* theme) {
  ScheduleEvent();
}

void ShellAccessibility::ScheduleEvent() {
  if (event_pending_ || !event_sink_)
    return;
  event_pending_ = true;
  // NativeTheme notifications are synchronous and forbid reentrant observer
  // iteration. Deliver after that stack returns and coalesce redundant changes.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&ShellAccessibility::DeliverEvent,
                                weak_factory_.GetWeakPtr()));
}

void ShellAccessibility::DeliverEvent() {
  event_pending_ = false;
  const auto current = Current();
  if (last_preferences_ == current)
    return;
  last_preferences_ = current;
  // The sink may replace itself or destroy this owner.
  auto sink = event_sink_;
  sink.Run(current.reduce_motion, current.increase_contrast);
}

// static
base::ListValue ShellAccessibility::SupportedMethods() {
  return base::ListValue().Append("BayShell.accessibilityPreferences");
}

// static
bool ShellAccessibility::Dispatch(const std::string& module,
                                  const std::string& method,
                                  const base::ListValue& args,
                                  Response& callback) {
  if (module != "BayShell" || method != "accessibilityPreferences")
    return false;
  const auto prefs = Current();
  std::move(callback).Run(
      Success(base::Value(base::DictValue()
                              .Set("reduceMotion", prefs.reduce_motion)
                              .Set("increaseContrast",
                                   prefs.increase_contrast))));
  return true;
}
}  // namespace bay
