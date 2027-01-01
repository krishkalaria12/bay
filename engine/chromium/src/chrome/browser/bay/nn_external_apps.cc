// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/nn_external_apps.h"

#include <string>
#include <utility>
#include <vector>

#include "build/build_config.h"
#include "chrome/browser/bay/nn_external_apps_platform.h"
#include "chrome/common/pref_names.h"
#include "components/prefs/pref_service.h"
#include "components/prefs/scoped_user_pref_update.h"

#if BUILDFLAG(IS_LINUX)
#include "base/functional/bind.h"
#include "base/task/thread_pool.h"
#endif

namespace bay {
namespace {
const char* const kPairs = prefs::kProtocolHandlerPerOriginAllowedProtocols;

using Allowances = std::vector<calls::ExternalApp>;

Allowances ResolveAllowances(Allowances allowances) {
  for (calls::ExternalApp& allowance : allowances) {
    const base::DictValue found = AppForScheme(allowance.scheme);
    if (const std::string* app = found.FindString("app")) {
      allowance.app = *app;
    }
    if (const std::string* icon = found.FindString("icon")) {
      allowance.icon = *icon;
    }
  }
  return allowances;
}

void SendAllowances(ReplyOf<calls::ExternalApps> reply, Allowances allowances) {
  calls::ExternalApps answer;
  answer.allowances = std::move(allowances);
  reply.Send(std::move(answer));
}
}  // namespace
}  // namespace bay

NN_ENGINE_SERVICE(nn_external_apps_allowances, ExternalAppsAllowances) {
  bay::Allowances allowances;
  for (const auto [origin, schemes] : call.profile()->GetPrefs()->GetDict(bay::kPairs)) {
    if (!schemes.is_dict()) continue;
    for (const auto [scheme, allowed] : schemes.GetDict()) {
      if (allowed.is_bool() && allowed.GetBool()) {
        bay::calls::ExternalApp& allowance = allowances.emplace_back();
        allowance.origin = origin;
        allowance.scheme = scheme;
      }
    }
  }
#if BUILDFLAG(IS_LINUX)
  // Only copied values cross the worker boundary. Reply::Send and its
  // destruction remain on UI, even if the profile goes away in the meantime.
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&bay::ResolveAllowances, std::move(allowances)),
      base::BindOnce(&bay::SendAllowances, call.TakeReply()));
#else
  bay::SendAllowances(call.TakeReply(),
                       bay::ResolveAllowances(std::move(allowances)));
#endif
}

NN_ENGINE_SERVICE(nn_external_apps_remove, ExternalAppsRemove) {
  const std::string& origin = call->origin;
  const std::string& scheme = call->scheme;
  if (origin.empty() || scheme.empty()) {
    return call.TakeReply().Error("origin and scheme required");
  }
  ScopedDictPrefUpdate pairs(call.profile()->GetPrefs(), bay::kPairs);
  if (base::DictValue* schemes = pairs->FindDict(origin)) {
    schemes->Remove(scheme);
    if (schemes->empty()) pairs->Remove(origin);
  }
  call.TakeReply().Ok();
}
