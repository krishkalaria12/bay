// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_process.h"

#include <optional>
#include <utility>

#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/strings/utf_string_conversions.h"
#include "chrome/browser/browser_process.h"
#include "components/component_updater/component_updater_service.h"
#include "components/update_client/crx_update_item.h"
#include "components/update_client/update_client.h"
#include "content/public/browser/browser_thread.h"

namespace bay {
namespace {

// The arguments of a call that needs no profile, or nullopt (and the reply
// has the error).
std::optional<base::DictValue> ArgsOf(const char* args_json, Reply& reply) {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  if (!args_json || !*args_json) {
    return base::DictValue();
  }
  std::optional<base::Value> parsed =
      base::JSONReader::Read(args_json, base::JSON_PARSE_CHROMIUM_EXTENSIONS);
  if (!parsed || !parsed->is_dict()) {
    reply.Error("arguments are not a JSON object");
    return std::nullopt;
  }
  return std::move(*parsed).TakeDict();
}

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

NN_ENGINE_CALL(nn_components_list) {
  bay::Reply out(reply, context);
  if (!bay::ArgsOf(args_json, out)) {
    return;
  }
  base::ListValue components;
  component_updater::ComponentUpdateService* updater =
      g_browser_process ? g_browser_process->component_updater() : nullptr;
  if (updater) {
    for (const component_updater::ComponentInfo& info :
         updater->GetComponents()) {
      update_client::CrxUpdateItem item;
      const char* state = updater->GetComponentDetails(info.id, &item)
                              ? bay::StateName(item.state)
                              : "unknown";
      components.Append(
          base::DictValue()
              .Set("id", info.id)
              .Set("name", base::UTF16ToUTF8(info.name))
              .Set("version",
                   info.version.IsValid() ? info.version.GetString() : "")
              .Set("state", state));
    }
  }
  out.Send(base::DictValue().Set("components", std::move(components)));
}
