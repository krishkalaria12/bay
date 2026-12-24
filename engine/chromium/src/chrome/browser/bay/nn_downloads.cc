// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_downloads.h"

#include <stdlib.h>

#include <algorithm>
#include <map>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "chrome/browser/download/download_crx_util.h"
#include "chrome/browser/download/download_prefs.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_observer.h"
#include "chrome/common/pref_names.h"
#include "components/download/content/public/all_download_item_notifier.h"
#include "components/download/public/common/download_interrupt_reasons.h"
#include "components/download/public/common/download_item.h"
#include "components/prefs/pref_service.h"
#include "components/sessions/content/session_tab_helper.h"
#include "content/public/browser/download_item_utils.h"
#include "content/public/browser/download_manager.h"
#include "extensions/browser/webstore_installer.h"

namespace bay {
namespace {

using download::DownloadItem;

constexpr base::TimeDelta kProgressInterval = base::Milliseconds(100);

const char* StateName(const DownloadItem& item) {
  switch (item.GetState()) {
    case DownloadItem::COMPLETE:
      return "finished";
    case DownloadItem::CANCELLED:
      return "cancelled";
    case DownloadItem::INTERRUPTED:
      return "failed";
    default:
      return "downloading";
  }
}

// Chrome's own downloads of an extension to install (the Web Store's .crx, which
// WebstoreInstaller fetches and CrxInstaller installs and deletes), and transient ones: never
// the user's downloads.
bool Listed(DownloadItem* item) {
  // The installer's own download says so from the start (its approval comes a moment later).
  if (item->IsTransient() ||
      item->GetDownloadSource() == download::DownloadSource::EXTENSION_INSTALLER ||
      extensions::WebstoreInstaller::GetAssociatedApproval(*item)) {
    return false;
  }
  content::BrowserContext* context =
      content::DownloadItemUtils::GetBrowserContext(item);
  return !context || !download_crx_util::IsTrustedExtensionDownload(
                         Profile::FromBrowserContext(context), *item);
}

bool IsOffTheRecord(DownloadItem* item) {
  content::BrowserContext* context =
      content::DownloadItemUtils::GetBrowserContext(item);
  return context && context->IsOffTheRecord();
}

base::DictValue Describe(DownloadItem* item) {
  base::FilePath path = item->GetTargetFilePath();
  if (path.empty()) {
    path = item->GetFullPath();
  }
  base::FilePath name = item->GetFileNameToReportUser();
  if (name.empty()) {
    name = path.BaseName();
  }
  const int64_t total = item->GetTotalBytes();
  const bool off_the_record = IsOffTheRecord(item);
  auto* source = content::DownloadItemUtils::GetWebContents(item);
  return base::DictValue()
      .Set("id", item->GetGuid())
      .Set("url", item->GetOriginalUrl().spec())
      .Set("repeatable", item->IsRepeatableGet())
      // What the server called the file. When the saved name differs, a person chose it; Tidy Downloads leaves it alone.
      .Set("suggestedFilename", item->GetSuggestedFilename())
      .Set("filename", name.AsUTF8Unsafe())
      .Set("path", path.AsUTF8Unsafe())
      // The page that started the download, for a readable name in the app. Private downloads keep no page URLs,
      // as their quarantine reference does.
      .Set("referrer", off_the_record ? "" : item->GetReferrerUrl().spec())
      .Set("tabUrl", off_the_record ? "" : item->GetTabUrl().spec())
      .Set("state", StateName(*item))
      .Set("paused", item->IsPaused())
      .Set("received", static_cast<double>(item->GetReceivedBytes()))
      .Set("total", total > 0 ? static_cast<double>(total) : -1.0)
      .Set("speed", static_cast<double>(item->CurrentSpeed()))
      .Set("mimeType", item->GetMimeType())
      .Set("dangerous", item->IsDangerous() || item->IsInsecure())
      .Set("error", item->GetLastReason() ==
                            download::DOWNLOAD_INTERRUPT_REASON_NONE
                        ? base::Value()
                        : base::Value(download::DownloadInterruptReasonToString(
                              item->GetLastReason())))
      .Set("offTheRecord", IsOffTheRecord(item))
      .Set("sourceTabId",
           source ? sessions::SessionTabHelper::IdForTab(source).id() : 0)
      .Set("startTime", item->GetStartTime().InMillisecondsFSinceUnixEpoch());
}

class DownloadsState;

// One download manager: the original profile's or a private profile's.
class Watch : public download::AllDownloadItemNotifier::Observer,
              public ProfileObserver {
 public:
  Watch(DownloadsState* owner, Profile* profile);
  ~Watch() override = default;

  Profile* profile() const { return profile_; }
  content::DownloadManager* manager() const { return notifier_.GetManager(); }

 private:
  // download::AllDownloadItemNotifier::Observer
  void OnManagerInitialized(content::DownloadManager*) override;
  void OnDownloadCreated(content::DownloadManager*, DownloadItem* item) override;
  void OnDownloadUpdated(content::DownloadManager*, DownloadItem* item) override;
  void OnDownloadRemoved(content::DownloadManager*, DownloadItem* item) override;

  // ProfileObserver
  void OnProfileWillBeDestroyed(Profile* profile) override;

  raw_ptr<DownloadsState> owner_;
  raw_ptr<Profile> profile_;
  download::AllDownloadItemNotifier notifier_;
  base::ScopedObservation<Profile, ProfileObserver> observation_{this};
};

// The profile's downloads and its private profiles', with what this session
// has seen of each.
class DownloadsState : public ProfileState {
 public:
  explicit DownloadsState(Profile* profile) : ProfileState(profile) {
    // As CEF's engine: straight to the folder, never a save panel. The
    // ungoogled patches default "Ask where to save each file" to on; only
    // that default changes (nn_prefs_set can turn it back on).
    PrefService* prefs = profile->GetPrefs();
    if (const PrefService::Preference* prompt =
            prefs->FindPreference(prefs::kPromptForDownload);
        prompt && prompt->IsDefaultValue() && prompt->IsUserModifiable()) {
      prefs->SetBoolean(prefs::kPromptForDownload, false);
    }
    if (const char* dir = getenv("BAY_DOWNLOADS_DIR"); dir && *dir) {
      DownloadPrefs::FromBrowserContext(profile)->SetDownloadPath(
          base::FilePath::FromUTF8Unsafe(dir));
    }
    watches_.push_back(std::make_unique<Watch>(this, profile));
    for (Profile* off_the_record : profile->GetAllOffTheRecordProfiles()) {
      OnOffTheRecordProfileCreated(off_the_record);
    }
  }

  // Runs |call| once the profile's download history has loaded. Before that
  // earlier sessions' downloads are missing, and no event reports them later.
  void WhenLoaded(base::OnceClosure call) {
    content::DownloadManager* manager =
        watches_.empty() ? nullptr : watches_.front()->manager();
    if (manager && !manager->IsManagerInitialized()) {
      waiting_.push_back(std::move(call));
    } else {
      std::move(call).Run();
    }
  }

  void Loaded() {
    for (base::OnceClosure& call : std::exchange(waiting_, {})) {
      std::move(call).Run();
    }
  }

  void List(Reply reply) const {
    base::ListValue downloads;
    for (DownloadItem* item : All()) {
      downloads.Append(Describe(item));
    }
    reply.Send(base::DictValue().Set("downloads", std::move(downloads)));
  }

  void Remove(base::ListValue ids, Reply reply) {
    base::ListValue missing;
    for (const base::Value& id : ids) {
      if (!id.is_string()) {
        continue;
      }
      DownloadItem* item = Find(id.GetString());
      if (!item) {
        missing.Append(id.GetString());
      } else if (item->GetState() != DownloadItem::IN_PROGRESS) {
        item->Remove();
      }
    }
    reply.Send(base::DictValue().Set("missing", std::move(missing)));
  }

  std::vector<DownloadItem*> All() const {
    std::vector<DownloadItem*> items;
    for (const auto& watch : watches_) {
      if (content::DownloadManager* manager = watch->manager()) {
        content::DownloadManager::DownloadVector some;
        manager->GetAllDownloads(&some);
        for (DownloadItem* item : some) {
          if (Listed(item)) {
            items.push_back(item);
          }
        }
      }
    }
    std::sort(items.begin(), items.end(), [](DownloadItem* a, DownloadItem* b) {
      return a->GetStartTime() > b->GetStartTime();
    });
    return items;
  }

  DownloadItem* Find(const std::string& id) const {
    if (id.empty()) {
      return nullptr;
    }
    for (const auto& watch : watches_) {
      if (content::DownloadManager* manager = watch->manager()) {
        if (DownloadItem* item = manager->GetDownloadByGuid(id)) {
          return item;
        }
      }
    }
    return nullptr;
  }

  // Pause a potential duplicate before it can complete. The host knows which
  // downloads are still listed and where Tidy Downloads may have moved a file.
  void Created(content::DownloadManager* manager, DownloadItem* item) {
    if (item->GetState() == DownloadItem::IN_PROGRESS &&
        item->IsRepeatableGet() && Listed(item) && !item->IsPaused()) {
      content::DownloadManager::DownloadVector previous;
      manager->GetAllDownloads(&previous);
      for (DownloadItem* other : previous) {
        if (other == item || !other->IsRepeatableGet() ||
            (other->GetState() != DownloadItem::IN_PROGRESS &&
             other->GetState() != DownloadItem::COMPLETE) ||
            !other->GetOriginalUrl().EqualsIgnoringRef(item->GetOriginalUrl()) ||
            !Listed(other)) {
          continue;
        }
        Entry& entry = entries_[item->GetGuid()];
        entry.pending = true;
        item->Pause();
        if (item->IsPaused()) {
          Post("downloads.changed",
               base::DictValue().Set("download",
                   Describe(item).Set("checkDuplicate", true)));
          return;
        }
        entry.pending = false;
        break;
      }
    }
    Changed(item);
  }

  void Changed(DownloadItem* item) {
    if (!Listed(item)) {
      // Known only once its response came (the .crx's type) or the installer tagged it.
      if (auto it = entries_.find(item->GetGuid()); it != entries_.end()) {
        const bool emitted = it->second.emitted;
        entries_.erase(it);
        if (emitted) {
          Post("downloads.removed", base::DictValue().Set("id", item->GetGuid()));
        }
      }
      return;
    }
    Entry& entry = entries_[item->GetGuid()];
    const DownloadItem::DownloadState state = item->GetState();
    if (entry.pending) {
      if (state == DownloadItem::CANCELLED || item->IsPaused()) {
        return;
      }
      entry.pending = false;
    }
    if (state == DownloadItem::IN_PROGRESS) {
      entry.live = true;
    }
    // History loaded from an earlier session: listed, never announced.
    if (!entry.live) {
      return;
    }
    if (state == DownloadItem::COMPLETE && !entry.quarantined) {
      if (!entry.quarantining) {
        entry.quarantining = true;
        // A private download's record keeps no URLs.
        const bool off_the_record = IsOffTheRecord(item);
        const GURL& tab = item->GetTabUrl();
        base::ThreadPool::PostTaskAndReply(
            FROM_HERE,
            {base::MayBlock(), base::TaskPriority::USER_VISIBLE,
             base::TaskShutdownBehavior::CONTINUE_ON_SHUTDOWN},
            base::BindOnce(&QuarantineDownload, item->GetTargetFilePath(),
                           off_the_record ? GURL() : item->GetURL(),
                           off_the_record
                               ? GURL()
                               : (item->GetReferrerUrl().is_valid()
                                      ? item->GetReferrerUrl()
                                      : tab)),
            base::BindOnce(&DownloadsState::Quarantined,
                           weak_factory_.GetWeakPtr(), item->GetGuid()));
      }
      return;  // "finished" once the file is quarantined
    }
    const base::TimeTicks now = base::TimeTicks::Now();
    const bool dangerous = item->IsDangerous() || item->IsInsecure();
    if (state == DownloadItem::IN_PROGRESS && entry.emitted &&
        entry.paused == item->IsPaused() && entry.dangerous == dangerous &&
        now - entry.last_emit < kProgressInterval) {
      return;
    }
    entry.emitted = true;
    entry.paused = item->IsPaused();
    entry.dangerous = dangerous;
    entry.last_emit = now;
    Post("downloads.changed",
         base::DictValue().Set("download", Describe(item)));
  }

  void Removed(DownloadItem* item) {
    if (!Listed(item)) {
      return;
    }
    entries_.erase(item->GetGuid());
    Post("downloads.removed", base::DictValue().Set("id", item->GetGuid()));
  }

  // A private profile is going: its downloads go with it.
  void Drop(Profile* profile) {
    auto it = std::find_if(
        watches_.begin(), watches_.end(),
        [profile](const auto& watch) { return watch->profile() == profile; });
    if (it == watches_.end()) {
      return;
    }
    std::unique_ptr<Watch> watch = std::move(*it);
    watches_.erase(it);
    if (content::DownloadManager* manager = watch->manager()) {
      content::DownloadManager::DownloadVector items;
      manager->GetAllDownloads(&items);
      for (DownloadItem* item : items) {
        Removed(item);
      }
    }
  }

 private:
  struct Entry {
    bool pending = false;  // held for the host, not a second row
    bool live = false;  // seen in progress this session
    bool emitted = false;
    bool paused = false;
    bool dangerous = false;
    bool quarantining = false;
    bool quarantined = false;
    base::TimeTicks last_emit;
  };

  // ProfileObserver (ProfileState observes the original profile).
  void OnOffTheRecordProfileCreated(Profile* off_the_record) override {
    for (const auto& watch : watches_) {
      if (watch->profile() == off_the_record) {
        return;
      }
    }
    watches_.push_back(std::make_unique<Watch>(this, off_the_record));
  }

  void Release() override {
    weak_factory_.InvalidateWeakPtrs();
    waiting_.clear();  // each replies with an error
    watches_.clear();
    entries_.clear();
  }

  // Events leave after the download's own notification has unwound: an app
  // that pauses, cancels or removes from its event handler never re-enters
  // DownloadItem::UpdateObservers.
  void Post(const char* topic, base::DictValue payload) {
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(
            [](base::WeakPtr<DownloadsState> state, const char* topic,
               base::DictValue payload) {
              if (state) {
                Emit(topic, state->profile(), std::move(payload));
              }
            },
            weak_factory_.GetWeakPtr(), topic, std::move(payload)));
  }

  void Quarantined(const std::string& id) {
    auto it = entries_.find(id);
    if (it == entries_.end()) {
      return;
    }
    it->second.quarantined = true;
    if (DownloadItem* item = Find(id)) {
      Changed(item);
    }
  }

  std::vector<base::OnceClosure> waiting_;
  std::vector<std::unique_ptr<Watch>> watches_;
  std::map<std::string, Entry> entries_;
  base::WeakPtrFactory<DownloadsState> weak_factory_{this};
};

Watch::Watch(DownloadsState* owner, Profile* profile)
    : owner_(owner),
      profile_(profile),
      notifier_(profile->GetDownloadManager(), this) {
  if (profile->IsOffTheRecord()) {
    observation_.Observe(profile);
    // Chrome's desktop download UI turns "Ask where to save" on for every
    // private profile when its download manager starts (DownloadUIController's
    // bubble delegate; notifier_ has started it by now). A private window
    // follows the profile's own choice instead, as in CEF's engine.
    profile->GetPrefs()->SetBoolean(
        prefs::kPromptForDownload,
        profile->GetOriginalProfile()->GetPrefs()->GetBoolean(
            prefs::kPromptForDownload));
  }
}

void Watch::OnManagerInitialized(content::DownloadManager*) {
  if (!profile_->IsOffTheRecord()) {
    owner_->Loaded();
  }
}

void Watch::OnDownloadCreated(content::DownloadManager* manager, DownloadItem* item) {
  owner_->Created(manager, item);
}

void Watch::OnDownloadUpdated(content::DownloadManager*, DownloadItem* item) {
  owner_->Changed(item);
}

void Watch::OnDownloadRemoved(content::DownloadManager*, DownloadItem* item) {
  owner_->Removed(item);
}

void Watch::OnProfileWillBeDestroyed(Profile* profile) {
  observation_.Reset();
  owner_->Drop(profile);  // deletes this
}

// The call's download, or replies with an error.
DownloadItem* DownloadFor(Call& call) {
  DownloadItem* item =
      StateFor<DownloadsState>(call.profile()).Find(call.String("id"));
  if (!item) {
    call.TakeReply().Error("no such download");
  }
  return item;
}

}  // namespace
}  // namespace bay

NN_ENGINE_CALL(nn_downloads_list) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  auto& state = bay::StateFor<bay::DownloadsState>(call.profile());
  state.WhenLoaded(base::BindOnce(&bay::DownloadsState::List,
                                  base::Unretained(&state), call.TakeReply()));
}

NN_ENGINE_CALL(nn_downloads_cancel) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  if (download::DownloadItem* item = bay::DownloadFor(call)) {
    item->Cancel(/*user_cancel=*/true);
    call.TakeReply().Ok();
  }
}

NN_ENGINE_CALL(nn_downloads_pause) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  if (download::DownloadItem* item = bay::DownloadFor(call)) {
    item->Pause();
    call.TakeReply().Ok();
  }
}

NN_ENGINE_CALL(nn_downloads_resume) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  if (download::DownloadItem* item = bay::DownloadFor(call)) {
    if (!item->CanResume()) {
      return call.TakeReply().Error("can't resume");
    }
    item->Resume(/*user_resume=*/true);
    call.TakeReply().Ok();
  }
}

NN_ENGINE_CALL(nn_downloads_remove) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  const base::ListValue* ids = call.args().FindList("ids");
  if (!ids) {
    return call.TakeReply().Error("no ids");
  }
  auto& state = bay::StateFor<bay::DownloadsState>(call.profile());
  state.WhenLoaded(base::BindOnce(&bay::DownloadsState::Remove,
                                  base::Unretained(&state), ids->Clone(),
                                  call.TakeReply()));
}
