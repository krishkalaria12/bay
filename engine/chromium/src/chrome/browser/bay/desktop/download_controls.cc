// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/download_controls.h"

#include <algorithm>
#include <memory>
#include <string_view>
#include <utility>

#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/location.h"
#include "base/path_service.h"
#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/bay/nn_dispatch.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/common/chrome_paths.h"

namespace bay {
namespace {

bool ValidProfileId(std::string_view id) {
  return id.size() <= 128 &&
         id.find_first_not_of(
             "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
             "0123456789-_") == std::string_view::npos;
}

void OnListed(void* context, const char* json) {
  std::unique_ptr<std::string> profile(static_cast<std::string*>(context));
  DownloadControls::Get().Listed(*profile, json ? json : "{}");
}

}  // namespace

DownloadControls& DownloadControls::Get() {
  static base::NoDestructor<DownloadControls> controls;
  return *controls;
}

DownloadControls::DownloadControls() = default;
DownloadControls::~DownloadControls() = default;

void DownloadControls::Start(Sink sink) {
  sink_ = std::move(sink);
  auto* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (started_ || !manager)
    return;
  started_ = true;
  observation_.Observe(manager);
  for (const auto& profile : LoadedProfiles())
    Watch(profile);
}

base::DictValue DownloadControls::Adopt(const base::DictValue& download,
                                        const std::string& profile) {
  auto adopted = download.Clone();
  adopted.Set("profile", profile);
  return adopted;
}

std::vector<base::DictValue> DownloadControls::Downloads(
    const base::Value& result,
    const std::string& profile) {
  std::vector<base::DictValue> downloads;
  const auto* dict = result.GetIfDict();
  const auto* list = dict ? dict->FindList("downloads") : nullptr;
  if (!list)
    return downloads;
  for (const auto& entry : *list) {
    if (const auto* download = entry.GetIfDict())
      downloads.push_back(Adopt(*download, profile));
  }
  return downloads;
}

std::optional<std::string> DownloadControls::ProfileId(Profile* profile) {
  if (!profile || profile->IsOffTheRecord() || profile->IsSystemProfile() ||
      profile->IsGuestSession())
    return std::nullopt;
  base::FilePath root;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &root) ||
      profile->GetPath().DirName() != root)
    return std::nullopt;
  const std::string name = profile->GetPath().BaseName().AsUTF8Unsafe();
  if (name == "Default")
    return "";
  if (name.empty() || !ValidProfileId(name))
    return std::nullopt;
  return name;
}

std::vector<std::string> DownloadControls::LoadedProfiles() {
  std::vector<std::string> ids;
  auto* manager =
      g_browser_process ? g_browser_process->profile_manager() : nullptr;
  if (!manager)
    return ids;
  for (Profile* profile : manager->GetLoadedProfiles()) {
    auto id = ProfileId(profile);
    if (id && std::find(ids.begin(), ids.end(), *id) == ids.end())
      ids.push_back(std::move(*id));
  }
  std::stable_sort(ids.begin(), ids.end(),
                   [](const std::string& a, const std::string& b) {
                     return a.empty() && !b.empty();
                   });
  return ids;
}

void DownloadControls::OnProfileAdded(Profile* profile) {
  auto id = ProfileId(profile);
  if (!id)
    return;
  // After the manager has finished adding it, so the engine finds it loaded.
  base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
                     [](std::string profile) {
                       DownloadControls::Get().Watch(profile);
                     },
                     std::move(*id)));
}

void DownloadControls::OnProfileManagerDestroying() {
  observation_.Reset();
  started_ = false;
}

void DownloadControls::Watch(const std::string& profile) {
  base::FilePath root;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &root))
    return;
  const std::string path =
      root.AppendASCII(profile.empty() ? "Default" : profile).AsUTF8Unsafe();
  // The engine replies exactly once (an unsent reply says "no reply"), maybe
  // before DispatchEngineCall returns: OnListed owns the context.
  auto* context = new std::string(profile);
  if (!DispatchEngineCall("nn_downloads_list", path.c_str(), "{}", &OnListed,
                          context)) {
    delete context;
  }
}

void DownloadControls::Listed(const std::string& profile,
                              const std::string& json) {
  const auto result = base::JSONReader::Read(json, base::JSON_PARSE_RFC);
  if (!result)
    return;
  // As NNCoreServices watchDownloads: what a profile holds when it loads,
  // earlier sessions' history included (the app keeps what it already has).
  for (auto& download : Downloads(*result, profile)) {
    if (sink_)
      sink_.Run(std::move(download));
  }
}

}  // namespace bay
