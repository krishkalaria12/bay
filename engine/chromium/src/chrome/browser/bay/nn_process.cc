// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_process.h"

#include <utility>

#include "base/strings/string_number_conversions.h"
#include "base/strings/utf_string_conversions.h"
#include "bay/core/nn_telemetry.h"
#include "chrome/browser/browser_process.h"
#include "components/component_updater/component_updater_service.h"
#include "components/update_client/crx_update_item.h"
#include "components/update_client/update_client.h"

namespace bay {
namespace {

const char* StateName(update_client::ComponentState state) {
  using update_client::ComponentState;
  switch (state) {
    case ComponentState::kNew:
      return "new";
    case ComponentState::kChecking:
      return "checking";
    case ComponentState::kCanUpdate:
      return "canUpdate";
    case ComponentState::kDownloading:
      return "downloading";
    case ComponentState::kDecompressing:
      return "decompressing";
    case ComponentState::kPatching:
      return "patching";
    case ComponentState::kUpdating:
      return "updating";
    case ComponentState::kUpdated:
      return "updated";
    case ComponentState::kUpToDate:
      return "upToDate";
    case ComponentState::kUpdateError:
      return "updateError";
    case ComponentState::kRun:
      return "run";
  }
  return "unknown";
}

}  // namespace
}  // namespace bay

NN_ENGINE_PROCESS_SERVICE(nn_components_list, ComponentsList) {
  bay::calls::Components answer;
  component_updater::ComponentUpdateService* updater =
      g_browser_process ? g_browser_process->component_updater() : nullptr;
  if (updater) {
    for (const component_updater::ComponentInfo& info :
         updater->GetComponents()) {
      update_client::CrxUpdateItem item;
      bay::calls::Component& component = answer.components.emplace_back();
      component.id = info.id;
      component.name = base::UTF16ToUTF8(info.name);
      if (info.version.IsValid()) {
        component.version = info.version.GetString();
      }
      component.state = updater->GetComponentDetails(info.id, &item)
                            ? bay::StateName(item.state)
                            : "unknown";
    }
  }
  call.TakeReply().Send(std::move(answer));
}

NN_ENGINE_PROCESS_SERVICE(nn_telemetry_set_period, TelemetrySetPeriod) {
  uint64_t epoch;
  const double since_ms = call->since_ms;
  if (!base::StringToUint64(call->epoch, &epoch) || !(since_ms >= 0) ||
      since_ms > 9007199254740991.) {
    return call.TakeReply().Error("invalid telemetry period");
  }
  bay::EngineMetrics().SetPeriod(epoch, static_cast<int64_t>(since_ms));
  call.TakeReply().Ok();
}

NN_ENGINE_PROCESS_SERVICE(nn_telemetry_take, TelemetryTake) {
  uint64_t epoch;
  if (!base::StringToUint64(call->epoch, &epoch)) {
    return call.TakeReply().Error("invalid telemetry epoch");
  }
  const bay::EngineTotals counts = bay::EngineMetrics().Take(epoch);
  call.TakeReply().Send({
      .engine_rejected = static_cast<double>(counts.rejected),
      .engine_process_gone = static_cast<double>(counts.process_gone),
      .engine_pip_skips = static_cast<double>(counts.pip_skips),
      .history_queries = static_cast<double>(counts.history_queries),
      .history_query_us = static_cast<double>(counts.history_query_us),
      .omnibox_ok = static_cast<double>(counts.suggest_ok),
      .omnibox_failed = static_cast<double>(counts.suggest_failed),
      .omnibox_blocked = static_cast<double>(counts.suggest_blocked),
      .omnibox_throttled = static_cast<double>(counts.suggest_throttled),
  });
}
