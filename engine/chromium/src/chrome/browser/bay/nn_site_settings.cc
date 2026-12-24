// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_site_settings.h"

#include <algorithm>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/barrier_callback.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/scoped_observation.h"
#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/content_settings/host_content_settings_map_factory.h"
#include "components/content_settings/core/browser/content_settings_info.h"
#include "components/content_settings/core/browser/content_settings_observer.h"
#include "components/content_settings/core/browser/content_settings_registry.h"
#include "components/content_settings/core/browser/content_settings_type_set.h"
#include "components/content_settings/core/browser/host_content_settings_map.h"
#include "components/content_settings/core/common/content_settings.h"
#include "components/content_settings/core/common/content_settings_pattern.h"
#include "components/content_settings/core/common/content_settings_types.h"
#include "content/public/browser/storage_partition.h"
#include "net/base/schemeful_site.h"
#include "net/cookies/canonical_cookie.h"
#include "net/cookies/cookie_partition_key.h"
#include "services/network/public/mojom/cookie_manager.mojom.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace bay {
namespace {

struct SettingType {
  const char* name;
  ContentSettingsType type;
};

// The JS names, as CEF maps them (NNSiteSettings.mm kTypes).
constexpr SettingType kTypes[] = {
    {"popups", ContentSettingsType::POPUPS},
    {"camera", ContentSettingsType::MEDIASTREAM_CAMERA},
    {"microphone", ContentSettingsType::MEDIASTREAM_MIC},
    {"location", ContentSettingsType::GEOLOCATION},
    {"notifications", ContentSettingsType::NOTIFICATIONS},
    {"sound", ContentSettingsType::SOUND},
    {"autoplay", ContentSettingsType::AUTOPLAY},
    {"javascript", ContentSettingsType::JAVASCRIPT},
    {"images", ContentSettingsType::IMAGES},
    {"clipboard", ContentSettingsType::CLIPBOARD_READ_WRITE},
    {"automaticDownloads", ContentSettingsType::AUTOMATIC_DOWNLOADS},
    {"cookies", ContentSettingsType::COOKIES},
    {"midi", ContentSettingsType::MIDI_SYSEX},
    {"sensors", ContentSettingsType::SENSORS},
    {"windowManagement", ContentSettingsType::WINDOW_MANAGEMENT},
    {"localFonts", ContentSettingsType::LOCAL_FONTS},
    {"idleDetection", ContentSettingsType::IDLE_DETECTION},
    {"storageAccess", ContentSettingsType::STORAGE_ACCESS},
    {"fileSystem", ContentSettingsType::FILE_SYSTEM_WRITE_GUARD},
    {"keyboardLock", ContentSettingsType::KEYBOARD_LOCK},
    {"pointerLock", ContentSettingsType::POINTER_LOCK},
    {"cameraPanTiltZoom", ContentSettingsType::CAMERA_PAN_TILT_ZOOM},
};

const SettingType* TypeNamed(std::string_view name) {
  for (const SettingType& type : kTypes) {
    if (name == type.name) {
      return &type;
    }
  }
  return nullptr;
}

const char* NameOf(ContentSettingsType type) {
  for (const SettingType& entry : kTypes) {
    if (entry.type == type) {
      return entry.name;
    }
  }
  return nullptr;
}

const char* ValueName(ContentSetting value) {
  switch (value) {
    case CONTENT_SETTING_ALLOW:
    case CONTENT_SETTING_SESSION_ONLY:
      return "allow";
    case CONTENT_SETTING_BLOCK:
      return "block";
    case CONTENT_SETTING_ASK:
      return "ask";
    default:
      return "default";
  }
}

std::optional<ContentSetting> ValueNamed(std::string_view name) {
  if (name == "allow") {
    return CONTENT_SETTING_ALLOW;
  }
  if (name == "block") {
    return CONTENT_SETTING_BLOCK;
  }
  if (name == "ask") {
    return CONTENT_SETTING_ASK;
  }
  if (name == "default") {
    return CONTENT_SETTING_DEFAULT;
  }
  return std::nullopt;
}

// The site's http(s) origin ("https://a.com", "http://b.com:8080"), or an
// invalid GURL.
GURL SiteOf(std::string_view spec) {
  GURL url(spec);
  if (!url.is_valid() || !url.SchemeIsHTTPOrHTTPS() || url.host().empty()) {
    return GURL();
  }
  return url::Origin::Create(url).GetURL();
}

std::string Serialize(const GURL& site) {
  return url::Origin::Create(site).Serialize();
}

// The one origin a user exception's primary pattern names, as CEF reads the
// exceptions pref (OriginOfPattern); "" for a wider pattern.
std::string OriginOfPattern(const ContentSettingsPattern& pattern) {
  const std::string spec = pattern.ToString();
  if (spec.find('*') != std::string::npos) {
    return std::string();
  }
  const GURL site = SiteOf(spec);
  return site.is_valid() ? Serialize(site) : std::string();
}

bool Registered(ContentSettingsType type) {
  return content_settings::ContentSettingsRegistry::GetInstance()->Get(type) !=
         nullptr;
}

HostContentSettingsMap* MapFor(Profile* profile) {
  return HostContentSettingsMapFactory::GetForProfile(profile);
}

// The origins with a user exception for |type|.
std::set<std::string> ExceptionOrigins(HostContentSettingsMap* map,
                                       ContentSettingsType type) {
  std::set<std::string> origins;
  if (!Registered(type)) {
    return origins;
  }
  for (const ContentSettingPatternSource& rule :
       map->GetSettingsForOneType(type)) {
    if (rule.source != content_settings::mojom::ProviderType::kPrefProvider ||
        rule.incognito) {
      continue;
    }
    std::string origin = OriginOfPattern(rule.primary_pattern);
    if (!origin.empty()) {
      origins.insert(std::move(origin));
    }
  }
  return origins;
}

bool HasExceptionOrigin(HostContentSettingsMap* map,
                        ContentSettingsType type,
                        std::string_view origin) {
  if (!Registered(type)) {
    return false;
  }
  for (const ContentSettingPatternSource& rule :
       map->GetSettingsForOneType(type)) {
    if (rule.source != content_settings::mojom::ProviderType::kPrefProvider ||
        rule.incognito) {
      continue;
    }
    if (OriginOfPattern(rule.primary_pattern) == origin) {
      return true;
    }
  }
  return false;
}

// Tells the app about content setting changes in the profile.
class SiteSettingsState : public ProfileState,
                          public content_settings::Observer {
 public:
  explicit SiteSettingsState(Profile* profile) : ProfileState(profile) {
    observation_.Observe(MapFor(profile));
  }

 private:
  void Release() override {
    weak_factory_.InvalidateWeakPtrs();
    observation_.Reset();
  }

  void OnContentSettingChanged(
      const ContentSettingsPattern& primary_pattern,
      const ContentSettingsPattern& secondary_pattern,
      ContentSettingsTypeSet content_type_set) override {
    base::Value type;
    if (!content_type_set.ContainsAllTypes()) {
      const char* name = NameOf(content_type_set.GetType());
      if (!name) {
        return;
      }
      type = base::Value(name);
    }
    const std::string origin = OriginOfPattern(primary_pattern);
    // After Chrome's notification unwinds, so the app's handler can't
    // re-enter HostContentSettingsMap mid-notification.
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(
            [](base::WeakPtr<SiteSettingsState> state,
               base::DictValue payload) {
              if (state) {
                Emit("siteSettings.changed", state->profile(),
                     std::move(payload));
              }
            },
            weak_factory_.GetWeakPtr(),
            base::DictValue()
                .Set("origin",
                     origin.empty() ? base::Value() : base::Value(origin))
                .Set("type", std::move(type))));
  }

  base::ScopedObservation<HostContentSettingsMap, content_settings::Observer>
      observation_{this};
  base::WeakPtrFactory<SiteSettingsState> weak_factory_{this};
};

// The call's site, or replies with an error.
GURL SiteFor(Call& call) {
  GURL site = SiteOf(call.String("origin"));
  if (!site.is_valid()) {
    call.TakeReply().Error("origin must be an http(s) origin");
  }
  return site;
}

// What the partition keeps per origin, as DevTools' Storage.clearDataForOrigin
// "all", less the cookies (gone by then) and what it only clears whole: the GPU
// shader cache and keepalive retries.
constexpr uint32_t kSiteStorage =
    content::StoragePartition::REMOVE_DATA_MASK_ALL &
    ~(content::StoragePartition::REMOVE_DATA_MASK_COOKIES |
      content::StoragePartition::REMOVE_DATA_MASK_SHADER_CACHE |
      content::StoragePartition::REMOVE_KEEPALIVE_LOADS_ATTEMPTING_RETRY);

// A cookie of the site: one its host receives (its own or a parent domain's),
// or one kept under it for a page it embeds.
bool OfSite(const net::CanonicalCookie& cookie, const GURL& site) {
  if (cookie.IsDomainMatch(std::string(site.host()))) {
    return true;
  }
  const std::optional<net::CookiePartitionKey>& key = cookie.PartitionKey();
  return key && key->site() == net::SchemefulSite(site);
}

// The origin's storage, through an origin filter: with a storage key alone the
// partition filters only some kinds, and ends every device-bound session in the
// profile (Google's sign-in among them) whatever the site.
void ClearSiteStorage(Reply reply,
                      base::WeakPtr<Profile> profile,
                      const GURL& site,
                      int cookies) {
  if (!profile) {
    return reply.Send(
        base::DictValue().Set("cookies", cookies).Set("storage", false));
  }
  profile->GetDefaultStoragePartition()->ClearDataForOrigin(
      kSiteStorage, site,
      base::BindOnce(
          [](Reply reply, int cookies) {
            reply.Send(
                base::DictValue().Set("cookies", cookies).Set("storage", true));
          },
          std::move(reply), cookies));
}

// Deletes the site's cookies one by one: Chrome's deletion filters take a
// host's own cookies only (host_name) or those of one path (url).
void ClearSiteCookies(Reply reply,
                      base::WeakPtr<Profile> profile,
                      const GURL& site,
                      const std::vector<net::CanonicalCookie>& cookies) {
  if (!profile) {
    return reply.Send(
        base::DictValue().Set("cookies", false).Set("storage", false));
  }
  std::vector<const net::CanonicalCookie*> doomed;
  for (const net::CanonicalCookie& cookie : cookies) {
    if (OfSite(cookie, site)) {
      doomed.push_back(&cookie);
    }
  }
  if (doomed.empty()) {
    return ClearSiteStorage(std::move(reply), profile, site, 0);
  }
  base::RepeatingCallback<void(bool)> barrier = base::BarrierCallback<bool>(
      doomed.size(),
      base::BindOnce(
          [](Reply reply, base::WeakPtr<Profile> profile, const GURL& site,
             std::vector<bool> deleted) {
            const auto count = std::ranges::count(deleted, true);
            ClearSiteStorage(std::move(reply), profile, site,
                             static_cast<int>(count));
          },
          std::move(reply), profile, site));
  network::mojom::CookieManager* manager =
      profile->GetDefaultStoragePartition()
          ->GetCookieManagerForBrowserProcess();
  for (const net::CanonicalCookie* cookie : doomed) {
    manager->DeleteCanonicalCookie(*cookie, barrier);
  }
}

}  // namespace
}  // namespace bay

NN_ENGINE_CALL(nn_site_settings_get) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  bay::StateFor<bay::SiteSettingsState>(call.profile());
  const GURL site = bay::SiteFor(call);
  if (!site.is_valid()) {
    return;
  }
  HostContentSettingsMap* map = bay::MapFor(call.profile());
  const std::string origin = bay::Serialize(site);
  const std::string requested_type = call.String("type");
  base::DictValue settings;
  auto add = [&](const bay::SettingType& type) {
    if (!bay::Registered(type.type)) {
      return;
    }
    settings.Set(
        type.name,
        base::DictValue()
            .Set("value", bay::ValueName(
                              map->GetContentSetting(site, site, type.type)))
            .Set("isDefault",
                 !bay::HasExceptionOrigin(map, type.type, origin)));
  };
  if (!requested_type.empty()) {
    const bay::SettingType* only = bay::TypeNamed(requested_type);
    if (!only) {
      return call.TakeReply().Error("unknown type");
    }
    add(*only);
  } else {
    for (const bay::SettingType& type : bay::kTypes) {
      add(type);
    }
  }
  call.TakeReply().Send(base::DictValue().Set("settings", std::move(settings)));
}

NN_ENGINE_CALL(nn_site_settings_set) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  bay::StateFor<bay::SiteSettingsState>(call.profile());
  const GURL site = bay::SiteFor(call);
  if (!site.is_valid()) {
    return;
  }
  const bay::SettingType* type =
      bay::TypeNamed(call.String("type"));
  if (!type) {
    return call.TakeReply().Error("unknown type");
  }
  const std::optional<ContentSetting> value =
      bay::ValueNamed(call.String("value"));
  if (!value) {
    return call.TakeReply().Error("unknown value");
  }
  const content_settings::ContentSettingsInfo* info =
      content_settings::ContentSettingsRegistry::GetInstance()->Get(
          type->type);
  if (!info) {
    return call.TakeReply().Error("type not available");
  }
  if (*value != CONTENT_SETTING_DEFAULT && !info->IsSettingValid(*value)) {
    return call.TakeReply().Error("value not valid for type");
  }
  bay::MapFor(call.profile())
      ->SetContentSettingDefaultScope(site, site, type->type, *value);
  call.TakeReply().Ok();
}

NN_ENGINE_CALL(nn_site_settings_reset) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  bay::StateFor<bay::SiteSettingsState>(call.profile());
  const GURL site = bay::SiteFor(call);
  if (!site.is_valid()) {
    return;
  }
  HostContentSettingsMap* map = bay::MapFor(call.profile());
  for (const bay::SettingType& type : bay::kTypes) {
    if (bay::Registered(type.type)) {
      map->SetContentSettingDefaultScope(site, site, type.type,
                                         CONTENT_SETTING_DEFAULT);
    }
  }
  call.TakeReply().Ok();
}

NN_ENGINE_CALL(nn_site_settings_origins) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  bay::StateFor<bay::SiteSettingsState>(call.profile());
  HostContentSettingsMap* map = bay::MapFor(call.profile());
  std::set<std::string> origins;
  for (const bay::SettingType& type : bay::kTypes) {
    origins.merge(bay::ExceptionOrigins(map, type.type));
  }
  base::ListValue list;
  for (const std::string& origin : origins) {
    list.Append(origin);
  }
  call.TakeReply().Send(base::DictValue().Set("origins", std::move(list)));
}

NN_ENGINE_CALL(nn_site_data_clear) {
  bay::Call call(profile_dir, args_json, reply, context);
  if (!call) {
    return;
  }
  const GURL site = bay::SiteOf(call.String("origin"));
  if (!site.is_valid()) {
    return call.TakeReply().Send(
        base::DictValue().Set("cookies", false).Set("storage", false));
  }
  // The site's cookies, then the origin's storage; nothing of another site's.
  call.profile()
      ->GetDefaultStoragePartition()
      ->GetCookieManagerForBrowserProcess()
      ->GetAllCookies(base::BindOnce(&bay::ClearSiteCookies, call.TakeReply(),
                                     call.profile()->GetWeakPtr(), site));
}
