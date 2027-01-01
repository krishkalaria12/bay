// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_spare.h"

#include "chrome/browser/performance_manager/public/user_tuning/battery_saver_mode_manager.h"
#include "content/public/browser/spare_render_process_host_manager.h"

NN_ENGINE_SERVICE(nn_spare_warmup, SpareWarmup) {
  using performance_manager::user_tuning::BatterySaverModeManager;
  bay::calls::SpareWarmed answer;
  if (BatterySaverModeManager::HasInstance() &&
      BatterySaverModeManager::GetInstance()->IsBatterySaverActive()) {
    answer.reason = "batterySaver";
    return call.TakeReply().Send(std::move(answer));
  }
  answer.warmed = content::SpareRenderProcessHostManager::Get().WarmupSpare(
                      call.profile()) != nullptr;
  if (!answer.warmed) {
    answer.reason = "failed";
  }
  call.TakeReply().Send(std::move(answer));
}
