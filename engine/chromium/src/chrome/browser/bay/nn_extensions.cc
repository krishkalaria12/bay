// Copyright 2026 Bay. Apache-2.0.

#include "chrome/browser/bay/nn_extensions.h"
#include "build/build_config.h"
#include "chrome/browser/bay/nn_scripts_policy.h"

#include <map>
#include <set>
#include <memory>
#include <string>
#include <utility>

#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/extensions/api/developer_private/extension_info_generator.h"
#include "chrome/browser/extensions/extension_install_prompt.h"
#include "chrome/browser/extensions/extension_management.h"
#include "chrome/browser/extensions/extension_util.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface_iterator.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/toolbar/toolbar_actions_model.h"
#include "chrome/common/extensions/api/developer_private.h"
#include "content/public/browser/web_contents.h"
#include "extensions/browser/install_prompt_data.h"
#include "extensions/browser/api/management/management_api.h"
#include "extensions/browser/api/management/management_api_delegate.h"
#include "extensions/browser/install/crx_install_error.h"
#include "extensions/browser/crx_installer.h"
#include "extensions/browser/extension_prefs.h"
#include "extensions/browser/extension_registrar.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_system.h"
#include "extensions/browser/extension_util.h"
#include "extensions/browser/management_policy.h"
#include "extensions/browser/permissions_manager.h"
#include "extensions/browser/permissions/scripting_permissions_modifier.h"
#include "extensions/browser/requirements_checker.h"
#include "extensions/browser/uninstall_reason.h"
#include "extensions/browser/unpacked_installer.h"
#include "extensions/browser/disable_reason.h"
#include "extensions/common/extension.h"

namespace bay {
namespace {

namespace developer = extensions::api::developer_private;
using extensions::Extension;
using extensions::ExtensionRegistry;

const Extension* Find(Profile* profile, const std::string& id) {
  return ExtensionRegistry::Get(profile)->GetExtensionById(
      id, ExtensionRegistry::EVERYTHING);
}

const extensions::ManagementAPIDelegate* ManagementDelegate(Profile* profile) {
  return extensions::ManagementAPI::GetFactoryInstance()
      ->Get(profile)
      ->GetDelegate();
}

calls::InstalledExtension Entry(const developer::ExtensionInfo& info) {
  calls::InstalledExtension entry;
  entry.id = info.id;
  entry.name = info.name;
  entry.version = info.version;
  entry.description = info.description;
  entry.enabled = info.state == developer::ExtensionState::kEnabled;
  entry.blocked_by_policy = info.disable_reasons.blocked_by_policy;
  entry.state = developer::ToString(info.state);
  entry.icon = info.icon_url;
  for (const auto& permission : info.permissions.simple_permissions) {
    entry.permissions.push_back(permission.message);
  }
  if (const auto& hosts = info.permissions.runtime_host_permissions) {
    entry.site_access = developer::ToString(hosts->host_access);
    for (const auto& host : hosts->hosts) {
      if (host.granted) {
        entry.sites.push_back(host.host);
      }
    }
  }
  if (info.options_page) {
    entry.options_url = info.options_page->url;
  }
  entry.location = developer::ToString(info.location);
  entry.path = info.path;
  if (!info.home_page.url.empty()) {
    entry.homepage_url = info.home_page.url;
  }
  entry.incognito = info.incognito_access.is_active;
  entry.incognito_allowed = info.incognito_access.is_enabled;
  entry.file_access = info.file_access.is_active;
  entry.pinned = info.pinned_to_toolbar.value_or(false);
  entry.may_modify = info.user_may_modify;
  for (const auto& error : info.manifest_errors) {
    entry.errors.push_back(error.message);
  }
  for (const auto& error : info.runtime_errors) {
    entry.errors.push_back(error.message);
  }
  return entry;
}

// The tab Chrome's prompts for this profile hang from: the active tab of its
// most recently active window.
content::WebContents* PromptTab(Profile* profile) {
  content::WebContents* tab = nullptr;
  ForEachCurrentBrowserWindowInterfaceOrderedByActivation(
      [&](BrowserWindowInterface* window) {
        if (window->GetProfile() != profile || !window->GetTabStripModel()) {
          return true;
        }
        tab = window->GetTabStripModel()->GetActiveWebContents();
        return !tab;
      });
  return tab;
}

// Keeps the profile's in-flight work (info generators, requirement checks,
// re-enable prompts) until it reports back.
class ExtensionsState : public ProfileState {
 public:
  explicit ExtensionsState(Profile* profile) : ProfileState(profile) {}

  void List(ReplyOf<calls::Extensions> reply) {
    auto generator =
        std::make_unique<extensions::ExtensionInfoGenerator>(profile());
    extensions::ExtensionInfoGenerator* raw = generator.get();
    const int key = Keep(std::move(generator));
    raw->CreateExtensionsInfo(
        /*include_disabled=*/true, /*include_terminated=*/true,
        base::BindOnce(&ExtensionsState::Listed, weak_factory_.GetWeakPtr(),
                       key, std::move(reply)));
  }

  // The management API's enable steps after its policy checks.
  void Enable(const Extension* extension, ReplyOf<calls::Done> reply) {
    const std::string id = extension->id();
    if (extensions::ExtensionPrefs::Get(profile())->HasDisableReason(
            id, extensions::disable_reason::DISABLE_UNSUPPORTED_REQUIREMENT)) {
      auto checker = std::make_unique<extensions::RequirementsChecker>(
          base::WrapRefCounted(extension));
      extensions::RequirementsChecker* raw = checker.get();
      const int key = Keep(std::move(checker));
      raw->Start(base::BindOnce(&ExtensionsState::RequirementsChecked,
                                weak_factory_.GetWeakPtr(), key, id,
                                std::move(reply)));
      return;
    }
    CheckPermissionsIncrease(id, std::move(reply));
  }

 private:
  void Release() override {
    weak_factory_.InvalidateWeakPtrs();
    kept_.clear();
  }

  int Keep(std::unique_ptr<void, void (*)(void*)> owned) {
    kept_.emplace(++next_key_, std::move(owned));
    return next_key_;
  }
  template <typename T>
  int Keep(std::unique_ptr<T> owned) {
    return Keep(std::unique_ptr<void, void (*)(void*)>(
        owned.release(), [](void* p) { delete static_cast<T*>(p); }));
  }
  // Not inside the callback of what it deletes.
  void Drop(int key) {
    auto it = kept_.find(key);
    if (it == kept_.end()) {
      return;
    }
    base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce([](std::unique_ptr<void, void (*)(void*)>) {},
                       std::move(it->second)));
    kept_.erase(it);
  }

  void Listed(int key,
              ReplyOf<calls::Extensions> reply,
              extensions::ExtensionInfoGenerator::ExtensionInfoList infos) {
    Drop(key);
    calls::Extensions answer;
    for (const auto& info : infos) {
      if (info.type == developer::ExtensionType::kExtension) {
        calls::InstalledExtension entry = Entry(info);
        const Extension* extension = Find(profile(), info.id);
        if (extension && !info.disable_reasons.blocked_by_policy &&
            info.state != developer::ExtensionState::kEnabled &&
            extensions::ExtensionSystem::Get(profile())
                ->management_policy()
                ->MustRemainDisabled(extension, nullptr)) {
          entry.blocked_by_policy = true;
        }
        answer.extensions.push_back(std::move(entry));
      }
    }
    reply.Send(std::move(answer));
  }

  void RequirementsChecked(int key,
                           std::string id,
                           ReplyOf<calls::Done> reply,
                           const extensions::PreloadCheck::Errors& errors) {
    if (!errors.empty()) {
      Drop(key);
      return reply.Error("The extension’s requirements aren’t met");
    }
    Drop(key);
    CheckPermissionsIncrease(id, std::move(reply));
  }

  void CheckPermissionsIncrease(const std::string& id,
                                ReplyOf<calls::Done> reply) {
    const Extension* extension = Find(profile(), id);
    if (!extension) {
      return reply.Error("No such extension");
    }
    if (!extensions::ExtensionPrefs::Get(profile())
             ->DidExtensionEscalatePermissions(id)) {
      return Finish(id, std::move(reply), /*allowed=*/true);
    }
    content::WebContents* tab = PromptTab(profile());
    if (!tab) {
      return reply.Error("Open a window to re-enable this extension");
    }
    // A key now: the prompt may answer before SetEnabledFunctionDelegate
    // returns.
    const int key = ++next_key_;
    std::unique_ptr<extensions::InstallPromptDelegate> prompt =
        ManagementDelegate(profile())->SetEnabledFunctionDelegate(
            tab, profile(), extension,
            base::BindOnce(&ExtensionsState::Prompted,
                           weak_factory_.GetWeakPtr(), key, id,
                           std::move(reply)));
    if (!answered_.erase(key)) {
      kept_.emplace(key, std::unique_ptr<void, void (*)(void*)>(
                             prompt.release(), [](void* p) {
                               delete static_cast<
                                   extensions::InstallPromptDelegate*>(p);
                             }));
    }
  }

  void Prompted(int key,
                std::string id,
                ReplyOf<calls::Done> reply,
                bool allowed) {
    if (kept_.count(key)) {
      Drop(key);
    } else {
      answered_.insert(key);
    }
    Finish(id, std::move(reply), allowed);
  }

  void Finish(const std::string& id,
              ReplyOf<calls::Done> reply,
              bool allowed) {
    if (!allowed) {
      return reply.Error("The user didn’t re-enable the extension");
    }
    if (!Find(profile(), id)) {
      return reply.Error("No such extension");
    }
    ManagementDelegate(profile())->EnableExtension(profile(), id);
    reply.Ok();
  }

  std::map<int, std::unique_ptr<void, void (*)(void*)>> kept_;
  std::set<int> answered_;
  int next_key_ = 0;
  base::WeakPtrFactory<ExtensionsState> weak_factory_{this};
};

// Whether the user may change the extension's settings or remove it (no
// policy holds it), as chrome://extensions' calls check.
bool UserMayModify(Profile* profile, const Extension* extension) {
  return extensions::ExtensionSystem::Get(profile)
      ->management_policy()
      ->UserMayModifySettings(extension, nullptr);
}


void LiftPolicyBlockIfAllowed(Profile* profile, const std::string& id) {
  const Extension* extension = Find(profile, id);
  extensions::ExtensionPrefs* prefs = extensions::ExtensionPrefs::Get(profile);
  if (!extension ||
      !prefs->HasDisableReason(
          id, extensions::disable_reason::DISABLE_BLOCKED_BY_POLICY) ||
      extensions::ExtensionSystem::Get(profile)
          ->management_policy()
          ->MustRemainDisabled(extension, nullptr)) {
    return;
  }
  if (prefs->GetDisableReasons(id) ==
      extensions::DisableReasonSet(
          {extensions::disable_reason::DISABLE_BLOCKED_BY_POLICY})) {
    extensions::ExtensionRegistrar::Get(profile)->EnableExtension(id);
    return;
  }
  prefs->RemoveDisableReason(
      id, extensions::disable_reason::DISABLE_BLOCKED_BY_POLICY);
}
}  // namespace
}  // namespace bay

NN_ENGINE_SERVICE(nn_extensions_list, ExtensionsList) {
  bay::StateFor<bay::ExtensionsState>(call.profile())
      .List(call.TakeReply());
}

NN_ENGINE_SERVICE(nn_extensions_install, ExtensionsInstall) {
  const std::string& path = call->path;
  if (!base::FilePath::FromUTF8Unsafe(path).IsAbsolute()) {
    return call.TakeReply().Error("an absolute path required");
  }
  Profile* profile = call.profile();
  if (extensions::ExtensionManagementFactory::GetForBrowserContext(profile)
          ->BlocklistedByDefault()) {
    return call.TakeReply().Error(
        "Extension installation is blocked by policy.");
  }
  base::FilePath load_path = base::FilePath::FromUTF8Unsafe(path);
  const bool scripts = bay::NamesScriptsFolder(load_path);
  base::ScopedClosureRunner scripts_install;
  if (scripts) {
    if (std::optional<std::string> problem =
            bay::ScriptsFolderInstallProblem(load_path)) {
      return call.TakeReply().Error(*problem);
    }
    load_path = bay::ScriptsFolder();
    scripts_install = bay::BeginScriptsInstall();
  }
  extensions::util::SetDeveloperModeForProfile(profile, true);
  scoped_refptr<extensions::UnpackedInstaller> installer =
      extensions::UnpackedInstaller::Create(profile);
  installer->set_be_noisy_on_failure(false);
  installer->set_completion_callback(base::BindOnce(
      [](base::WeakPtr<Profile> profile,
         bool scripts, base::ScopedClosureRunner scripts_install,
         bay::ReplyOf<bay::calls::ExtensionInstalled> reply,
         const extensions::Extension* extension, const base::FilePath&,
         const std::u16string& error) {
        scripts_install.RunAndReset();
        if (!extension) {
          return reply.Error(error.empty()
                                 ? std::string("Couldn’t load the extension")
                                 : base::UTF16ToUTF8(error));
        }
        const std::string id = extension->id();
        if (!profile) {
          return reply.Error("The profile closed");
        }
        if (scripts &&
            bay::ScriptsFolderInstallProblem(extension->path()).has_value()) {
          std::u16string ignored;
          bay::ManagementDelegate(profile.get())
              ->UninstallExtension(profile.get(), id,
                                   extensions::UNINSTALL_REASON_INTERNAL_MANAGEMENT,
                                   &ignored);
          return reply.Error(
              "Bay Scripts: Scripts/extension changed while it was "
              "installing");
        }
        bay::LiftPolicyBlockIfAllowed(profile.get(), id);
        bay::calls::ExtensionInstalled answer;
        answer.id = id;
        reply.Send(std::move(answer));
      },
      profile->GetWeakPtr(),
      scripts, std::move(scripts_install),
      call.TakeReply()));
  installer->Load(load_path);
}

NN_ENGINE_SERVICE(nn_extensions_set_enabled, ExtensionsSetEnabled) {
  Profile* profile = call.profile();
  const std::string& id = call->id;
  const bool enable = call->enabled;
  const extensions::Extension* extension = bay::Find(profile, id);
  if (!extension) {
    return call.TakeReply().Error("No such extension");
  }
  if (!bay::UserMayModify(profile, extension)) {
    return call.TakeReply().Error("The extension can’t be changed");
  }
  extensions::ExtensionRegistry* registry =
      extensions::ExtensionRegistry::Get(profile);
  const bool enabled = registry->enabled_extensions().Contains(id) ||
                       registry->terminated_extensions().Contains(id);
  if (enable == enabled) {
    return call.TakeReply().Ok();
  }
  if (!enable) {
    bay::ManagementDelegate(profile)->DisableExtension(
        profile, nullptr, id,
        extensions::disable_reason::DISABLE_USER_ACTION);
    return call.TakeReply().Ok();
  }
  if (extensions::ExtensionSystem::Get(profile)
          ->management_policy()
          ->MustRemainDisabled(extension, nullptr)) {
    return call.TakeReply().Error("The extension can’t be changed");
  }
  bay::StateFor<bay::ExtensionsState>(profile).Enable(
      extension, call.TakeReply());
}

NN_ENGINE_SERVICE(nn_extensions_uninstall, ExtensionsUninstall) {
  Profile* profile = call.profile();
  const std::string& id = call->id;
  const extensions::Extension* extension = bay::Find(profile, id);
  if (!extension) {
    return call.TakeReply().Error("No such extension");
  }
  if (!bay::UserMayModify(profile, extension) ||
      extensions::ExtensionSystem::Get(profile)
          ->management_policy()
          ->MustRemainInstalled(extension, nullptr)) {
    return call.TakeReply().Error("The extension can’t be removed");
  }
  // The app asked the user already (chrome.management.uninstall with
  // showConfirmDialog: false, as chrome://extensions called it).
  std::u16string error;
  if (!bay::ManagementDelegate(profile)->UninstallExtension(
          profile, id, extensions::UNINSTALL_REASON_MANAGEMENT_API, &error)) {
    return call.TakeReply().Error(error.empty() ? std::string("Not removed")
                                                : base::UTF16ToUTF8(error));
  }
  call.TakeReply().Ok();
}

NN_ENGINE_SERVICE(nn_extensions_reload, ExtensionsReload) {
  const std::string& id = call->id;
  if (!bay::Find(call.profile(), id)) {
    return call.TakeReply().Error("No such extension");
  }
  extensions::ExtensionRegistrar::Get(call.profile())
      ->ReloadExtensionWithQuietFailure(id);
  call.TakeReply().Ok();
}

NN_ENGINE_SERVICE(nn_extensions_configure, ExtensionsConfigure) {
  Profile* profile = call.profile();
  const std::string& id = call->id;
  const extensions::Extension* extension = bay::Find(profile, id);
  if (!extension) {
    return call.TakeReply().Error("No such extension");
  }
  if (call->incognito) {
    if (!bay::UserMayModify(profile, extension)) {
      return call.TakeReply().Error("The extension can’t be changed");
    }
    if (!extensions::util::CanBeIncognitoEnabled(extension)) {
      return call.TakeReply().Error(
          "This extension doesn’t support private windows");
    }
  }
  // Pinning first: it needs the extension loaded, and file access and
  // incognito below may reload it (pinning is kept by id across a reload).
  // The rest in developerPrivate.updateExtensionConfiguration's order.
  if (call->pinned) {
    ToolbarActionsModel* model = ToolbarActionsModel::Get(profile);
    if (!model->HasAction(id)) {
      return call.TakeReply().Error(
          "Can’t pin an extension without an action");
    }
    if (model->IsActionPinned(id) != *call->pinned) {
      model->SetActionVisibility(id, *call->pinned);
    }
  }
  if (call->file_access) {
    extensions::util::SetAllowFileAccess(id, profile, *call->file_access);
  }
  if (call->incognito) {
    extensions::util::SetIsIncognitoEnabled(id, profile, *call->incognito);
  }
  if (call->site_access) {
    // A reload above made it anew.
    extension = bay::Find(profile, id);
    extensions::PermissionsManager* manager =
        extensions::PermissionsManager::Get(profile);
    if (!extension || !manager->CanAffectExtension(*extension)) {
      return call.TakeReply().Error("Can’t change this extension’s site access");
    }
    extensions::ScriptingPermissionsModifier modifier(profile, extension);
    switch (*call->site_access) {
      case bay::calls::SiteAccess::kOnClick:
        modifier.SetWithholdHostPermissions(true);
        modifier.RemoveAllGrantedHostPermissions();
        break;
      case bay::calls::SiteAccess::kSpecificSites:
        if (manager->HasBroadGrantedHostPermissions(*extension)) {
          modifier.RemoveBroadGrantedHostPermissions();
        }
        modifier.SetWithholdHostPermissions(true);
        break;
      case bay::calls::SiteAccess::kAllSites:
        modifier.SetWithholdHostPermissions(false);
        break;
    }
  }
  call.TakeReply().Ok();
}
