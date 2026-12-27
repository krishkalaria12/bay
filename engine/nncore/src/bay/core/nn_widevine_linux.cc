// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/nn_widevine_linux.h"

#include <utility>

#include "base/command_line.h"
#include "base/functional/bind.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/component_updater/widevine_cdm_component_installer.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#include "chrome/common/chrome_switches.h"
#include "chrome/common/media/cdm_registration.h"
#include "components/component_updater/component_updater_service.h"
#include "components/component_updater/pref_names.h"
#include "components/prefs/pref_service.h"
#include "components/update_client/crx_update_item.h"
#include "components/update_client/update_client_errors.h"

namespace nncore {
namespace {
using component_updater::GetWidevineHint;
using component_updater::kBayWidevineAllowed;
using component_updater::kBayWidevineId;
using component_updater::WidevineHint;
using Reply = base::OnceCallback<void(std::string)>;

// The updater posts the hint write and uninstall to workers. Never offer to
// restart until the worker has finished. The timeout covers disk work only.
void WaitForDisk(Reply reply, WidevineHint goal, base::TimeTicks deadline) {
  const auto hint = GetWidevineHint();
  if (hint == goal) {
    std::move(reply).Run(goal == WidevineHint::kRemoved ? "removed" : "restart");
    return;
  }
  if (base::TimeTicks::Now() < deadline &&
      (hint == WidevineHint::kWriting || goal == WidevineHint::kRemoved)) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce(&WaitForDisk, std::move(reply), goal, deadline),
        base::Milliseconds(100));
    return;
  }
  std::move(reply).Run("failed");
}

void FinishInstall(Reply reply, update_client::Error result) {
  if (result != update_client::Error::NONE &&
      result != update_client::Error::UPDATE_IN_PROGRESS) {
    std::move(reply).Run("failed");
    return;
  }
  WaitForDisk(std::move(reply), WidevineHint::kReady,
              base::TimeTicks::Now() + base::Seconds(10));
}
}  // namespace

void Widevine(std::string_view action, Reply reply) {
  auto* service = g_browser_process ? g_browser_process->component_updater()
                                    : nullptr;
  auto* local = g_browser_process ? g_browser_process->local_state() : nullptr;
  const bool active = WasWidevineRegistered();
  const auto hint = GetWidevineHint();
  if (action == "restart" && (hint == WidevineHint::kRemoved ||
                              (!active && hint == WidevineHint::kReady))) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&chrome::AttemptRestart));
    std::move(reply).Run("restart");
    return;
  }
  update_client::CrxUpdateItem item;
  if (!service || !local ||
      !service->GetComponentDetails(kBayWidevineId, &item)) {
    std::move(reply).Run("unavailable");
    return;
  }
  const bool allowed = local->GetBoolean(prefs::kComponentUpdatesEnabled) &&
                       !base::CommandLine::ForCurrentProcess()->HasSwitch(
                           switches::kDisableComponentUpdate);
  const bool managed = local->GetBoolean(kBayWidevineAllowed);
  if (action == "status") {
    if (active) {
      std::move(reply).Run(managed ? "active" : "external");
    } else if (hint == WidevineHint::kReady || hint == WidevineHint::kWriting) {
      FinishInstall(std::move(reply), update_client::Error::NONE);
    } else {
      std::move(reply).Run(allowed ? "missing" : "unavailable");
    }
    return;
  }
  if (action == "install" && allowed && !active) {
    local->SetBoolean(kBayWidevineAllowed, true);
    // A failed first install must not silently retry in the background.
    auto done = base::BindOnce(
        [](Reply reply, std::string state) {
          if (state == "failed" && g_browser_process &&
              g_browser_process->local_state()) {
            g_browser_process->local_state()->ClearPref(kBayWidevineAllowed);
          }
          std::move(reply).Run(std::move(state));
        },
        std::move(reply));
    service->GetOnDemandUpdater().UpdateWidevine(
        base::BindOnce(&FinishInstall, std::move(done)));
    return;
  }
  if (action == "remove" && active && managed) {
    local->ClearPref(kBayWidevineAllowed);
    if (service->UnregisterComponent(kBayWidevineId)) {
      WaitForDisk(std::move(reply), WidevineHint::kRemoved,
                  base::TimeTicks::Now() + base::Seconds(10));
      return;
    }
  }
  std::move(reply).Run("failed");
}
}  // namespace nncore
