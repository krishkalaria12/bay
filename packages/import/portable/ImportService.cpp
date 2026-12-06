#include "BrowserDiscovery.h"
#include "ImportCore.h"
#include <algorithm>
#include <chrono>
#include <map>
#include <mutex>
#include <set>
#include <sstream>
#ifdef _WIN32
#include <windows.h>

#include <shobjidl.h>
#include <wrl/client.h>
#endif
namespace bay::importer {
namespace fs = std::filesystem;
namespace {
std::mutex stateMutex;
EventSink eventSink;
ImportWriter importWriter;
ExtensionWriter extensionWriter;
std::uint64_t vaultGeneration = 0;
std::map<std::string, Bytes> browserKeys;
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
struct UnlockedLinuxBrowser {
  Path root;
  std::string product;
  std::shared_ptr<ChromiumSecretContext> secrets;
};
std::map<std::string, UnlockedLinuxBrowser> linuxBrowserKeys;
std::map<std::string, Path> linuxFirefoxRoots;
std::uint64_t unlockGeneration = 0;
#endif
std::map<std::string, std::string> firefoxPasswords;
std::map<std::string, std::shared_ptr<std::atomic_bool>> jobs;
std::set<std::string> cancelledJobs;
struct Entry {
  SensitiveImport data;
  std::chrono::steady_clock::time_point time;
};
std::map<std::string, Entry> vault;
#if defined(BAY_IMPORT_LINUX_TEST)
std::atomic_int testClockOffset{0};
#endif
std::chrono::steady_clock::time_point now() {
  auto time = std::chrono::steady_clock::now();
#if defined(BAY_IMPORT_LINUX_TEST)
  time += std::chrono::seconds(testClockOffset.load());
#endif
  return time;
}
#if !defined(__linux__) && !defined(BAY_IMPORT_LINUX_TEST)
Path environment(const wchar_t *name) {
#ifdef _WIN32
  wchar_t value[32768]{};
  auto n = GetEnvironmentVariableW(name, value, 32768);
  return n && n < 32768 ? Path(value) : Path{};
#else
  (void)name;
  return {};
#endif
}
#endif
using Browser = discovery::Browser;
std::vector<Browser> browsers() {
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
  return discovery::linuxBrowsers(discovery::linuxEnvironment());
#else
  auto local = environment(L"LOCALAPPDATA"), roaming = environment(L"APPDATA");
  std::vector<Browser> definitions;
  if (!local.empty())
    definitions = {
        {"chrome", "Google Chrome", local / "Google/Chrome/User Data"},
        {"edge", "Microsoft Edge", local / "Microsoft/Edge/User Data"},
        {"brave", "Brave", local / "BraveSoftware/Brave-Browser/User Data"},
        {"vivaldi", "Vivaldi", local / "Vivaldi/User Data"},
        {"chromium", "Chromium", local / "Chromium/User Data"},
        {"chromeBeta", "Google Chrome Beta",
         local / "Google/Chrome Beta/User Data"},
        {"chromeDev", "Google Chrome Dev",
         local / "Google/Chrome Dev/User Data"},
        {"chromeCanary", "Google Chrome Canary",
         local / "Google/Chrome SxS/User Data"}};
  if (!roaming.empty()) {
    definitions.push_back({"opera", "Opera",
                           roaming / "Opera Software/Opera Stable", false,
                           true});
    definitions.push_back({"operaGX", "Opera GX",
                           roaming / "Opera Software/Opera GX Stable", false,
                           true});
    definitions.push_back(
        {"firefox", "Firefox", roaming / "Mozilla/Firefox", true});
    // Zen keeps its profiles.ini beside Firefox's, in its own folder.
    definitions.push_back({"zen", "Zen", roaming / "zen", true, false, "zen"});
  }
  if (!local.empty()) {
    std::error_code error;
    for (fs::directory_iterator it(local / "Packages", error), end;
         !error && it != end; it.increment(error)) {
      auto name = it->path().filename().u8string();
      if (name.rfind("TheBrowserCompany.Arc_", 0) == 0)
        definitions.push_back(
            {"arc", "Arc", it->path() / "LocalCache/Local/Arc/User Data"});
    }
  }
  std::vector<Browser> out;
  for (auto &browser : definitions)
    if (fs::is_directory(browser.root))
      out.push_back(browser);
  return out;
#endif
}
// bay-import's discovery, shared with macOS. On Windows a data folder that is
// itself a profile (Opera) is "Default", and Arc's sidebar sits beside its
// user data.
Json profiles(const Browser &browser) {
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
  return discovery::linuxProfiles(browser);
#else
  return discovery::profiles(browser, "Default",
                             browser.id == "arc" ? browser.root.parent_path() /
                                                       "StorableSidebar.json"
                                                 : Path{});
#endif
}
std::pair<Browser, Json> resolve(const std::string &id,
                                 const std::string &profile) {
  for (auto &browser : browsers())
    if (browser.id == id)
      for (auto &p : profiles(browser))
        if (p.value("id", "") == profile)
          return {browser, p};
  throw Failure("notFound", "The browser profile is no longer available");
}
void purge() {
  auto current = now();
  for (auto it = vault.begin(); it != vault.end();)
    if (current - it->second.time > std::chrono::minutes(10))
      it = vault.erase(it);
    else
      ++it;
}
std::string keep(SensitiveImport data, std::uint64_t generation,
                 std::chrono::steady_clock::time_point time = now()) {
  if (data.cookies.empty() && data.addresses.empty() && data.cards.empty())
    return "";
  std::lock_guard<std::mutex> lock(stateMutex);
  purge();
  if (generation != vaultGeneration)
    throw Failure("cancelled", "The import was cancelled");
  if (now() - time > std::chrono::minutes(10))
    throw Failure("notFound",
                  "The imported secrets expired. Run the import again");
  auto token = bay::sync::base32(bay::sync::randomBytes(16));
  vault.emplace(token, Entry{std::move(data), time});
  return token;
}
Json import(const Json &args) {
  auto job = args.at(0).get<std::string>(), id = args.at(1).get<std::string>(),
       profileId = args.at(2).get<std::string>();
  auto resolved = resolve(id, profileId);
  auto browser = resolved.first;
  auto p = resolved.second;
  auto path = fs::u8path(p.at("path").get<std::string>());
  auto kinds = args.at(3).get<std::vector<std::string>>();
  auto settings = args.size() > 4 ? args[4] : Json::object();
  Options options;
  if (settings.contains("historyLimit") && !settings["historyLimit"].is_null())
    options.historyLimit = std::max(0, settings["historyLimit"].get<int>());
  if (settings.contains("historySince") && !settings["historySince"].is_null())
    options.historySince = settings["historySince"].get<double>();
  if (settings.contains("chunkSize") && !settings["chunkSize"].is_null())
    options.chunkSize = std::clamp(settings["chunkSize"].get<int>(), 1, 10000);
  options.streamHistory = settings.value("streamHistory", false);
  auto cancelled = std::make_shared<std::atomic_bool>(false);
  Bytes key;
  std::uint64_t generation;
  std::string primary;
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
  std::shared_ptr<ChromiumSecretContext> linuxSecrets;
#endif
  {
    std::lock_guard<std::mutex> lock(stateMutex);
    generation = vaultGeneration;
    jobs[job] = cancelled;
    if (cancelledJobs.erase(job))
      cancelled->store(true);
    if (browserKeys.count(id))
      key = browserKeys[id];
    if (firefoxPasswords.count(id)
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
        && linuxFirefoxRoots.count(id) && linuxFirefoxRoots[id] == browser.root
#endif
    )
      primary = firefoxPasswords[id];
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
    auto unlocked = linuxBrowserKeys.find(id);
    if (unlocked != linuxBrowserKeys.end() &&
        unlocked->second.root == browser.root &&
        unlocked->second.product == browser.productId)
      linuxSecrets = unlocked->second.secrets;
#endif
  }
  struct Cleanup {
    std::string job;
    Bytes &key;
    std::string &password;
    ~Cleanup() {
      bay::sync::erase(key);
      volatile char *p = password.data();
      for (std::size_t i = 0; i < password.size(); ++i)
        p[i] = 0;
      std::lock_guard<std::mutex> lock(stateMutex);
      jobs.erase(job);
      cancelledJobs.erase(job);
    }
  } cleanup{job, key, primary};
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
  if (!browser.firefox && !linuxSecrets)
    linuxSecrets = std::make_shared<ChromiumSecretContext>(
        linuxChromiumSecrets(linuxChromiumBrowser(browser.productId)));
#endif
  auto observer = [&](Json event) {
    event["jobId"] = job;
    EventSink sink;
    {
      std::lock_guard<std::mutex> lock(stateMutex);
      sink = eventSink;
    }
    if (sink)
      sink("BayImport", "onImportEvent", event.dump());
  };
  Json result = {{"browserId", id},
                 {"profileId", profileId},
                 {"profile", {{"name", p["name"]}}},
                 {"history", Json::array()},
                 {"historyCount", 0},
                 {"tabs", Json::array()},
                 {"tabGroups", Json::array()},
                 {"credentials", Json::array()},
                 {"spaces", Json::array()},
                 {"favorites", Json::array()},
                 {"failed", Json::array()},
                 {"warnings", Json::array()},
                 {"cookieCount", 0},
                 {"addressCount", 0},
                 {"cardCount", 0}};
  SensitiveImport sensitive;
  for (auto &kind : kinds) {
    checkCancelled(*cancelled);
    if (kind != "history")
      observer({{"type", "progress"},
                {"kind", kind},
                {"phase", "start"},
                {"processed", 0}});
    try {
      if (kind == "bookmarks")
        result["bookmarks"] = browser.firefox
                                  ? firefoxBookmarks(path, *cancelled)
                                  : chromiumBookmarks(path);
      else if (kind == "history") {
        int count = 0;
        result["history"] = history(path, browser.firefox, options, observer,
                                    *cancelled, count);
        result["historyCount"] = count;
      } else if (browser.id == "arc" &&
                 (kind == "spaces" || kind == "pinnedTabs" || kind == "tabs" ||
                  kind == "favorites")) {
        auto sidebar =
            arcSidebar(browser.root.parent_path() / "StorableSidebar.json");
        if (kind == "favorites")
          result["favorites"] =
              sidebar["favorites"].value(profileId, Json::array());
        else {
          Json spaces = Json::array();
          for (auto space : sidebar["spaces"]) {
            if (space["profileId"] != profileId)
              continue;
            if (settings.contains("spaceIds") &&
                settings["spaceIds"].is_array() &&
                std::find(settings["spaceIds"].begin(),
                          settings["spaceIds"].end(),
                          space["id"]) == settings["spaceIds"].end())
              continue;
            if (std::find(kinds.begin(), kinds.end(), "pinnedTabs") ==
                kinds.end())
              space["pinned"] = Json::array();
            if (std::find(kinds.begin(), kinds.end(), "tabs") == kinds.end())
              space["tabs"] = Json::array();
            spaces.push_back(space);
          }
          result["spaces"] = spaces;
          if (kind == "tabs") {
            result["tabs"] = Json::array();
            for (auto &space : spaces)
              for (auto &tab : space["tabs"])
                result["tabs"].push_back(tab);
          }
        }
      } else if (kind == "tabs") {
        // Zen's spaces come as spaces, each with its pins, folders, tabs and
        // essentials, as Arc's do.
        auto spaces = browser.productId == "zen" ? zenSpaces(path, profileId)
                                                 : Json::array();
        if (!spaces.empty()) {
          result["spaces"] = spaces;
          result["tabs"] = Json::array();
          for (auto &space : spaces)
            for (auto &tab : space["tabs"])
              result["tabs"].push_back(tab);
        } else {
          auto tabs = browser.firefox ? firefoxTabs(path, *cancelled)
                                      : chromiumTabs(path, *cancelled);
          result["tabs"] = tabs["tabs"];
          result["tabGroups"] = tabs["groups"];
        }
      } else if (kind == "passwords") {
        if (browser.firefox) {
          try {
            result["credentials"] = firefoxLogins(path, primary, *cancelled);
          } catch (const Failure &error) {
            // The primary password is one profile's: the others, without
            // one, still open.
            if (error.code != "locked" || primary.empty())
              throw;
            result["credentials"] = firefoxLogins(path, "", *cancelled);
          }
        } else {
          int blocked = 0;
          result["credentials"] = chromiumLogins(path,
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
                                                 *linuxSecrets,
#else
                                                 key,
#endif
                                                 *cancelled, blocked);
          if (blocked && result["credentials"].empty())
            result["failed"].push_back(kind);
          if (blocked)
            result["warnings"].push_back(
                {{"kind", kind},
                 {"code", "passwordExportRequired"},
                 {"message",
                  std::to_string(blocked) +
                      " passwords are protected by the source browser. Export "
                      "its password CSV and import that file"}});
        }
      } else if (kind == "extensions" && !browser.firefox) {
        result["extensions"] = extensions(path);
      } else if (kind == "autofill" && !browser.firefox) {
        int blocked = 0;
        auto loaded = chromiumAutofill(path,
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
                                       *linuxSecrets,
#else
                                       key,
#endif
                                       *cancelled, blocked);
        sensitive.addresses = std::move(loaded.addresses);
        sensitive.cards = std::move(loaded.cards);
        if (blocked)
          result["warnings"].push_back(
              {{"kind", kind},
               {"code", "appBound"},
               {"message", "Protected payment cards were skipped. Their source "
                           "browser must export them"}});
      } else if (kind == "cookies" && browser.firefox) {
        auto loaded = firefoxCookies(path, *cancelled);
        sensitive.cookies = std::move(loaded.cookies);
      } else
        throw Failure(
            "unsupported",
            kind == "cookies"
                ? "Chromium cookies stay protected by their source browser. "
                  "Sign in again in Bay"
                : "This import kind is unavailable for this Windows browser");
    } catch (const Failure &error) {
      if (error.code == "cancelled")
        throw;
      result["failed"].push_back(kind);
      result["warnings"].push_back(
          {{"kind", kind}, {"code", error.code}, {"message", error.what()}});
    } catch (const std::exception &) {
      result["failed"].push_back(kind);
      result["warnings"].push_back(
          {{"kind", kind},
           {"code", "unreadable"},
           {"message", "The source browser data could not be read"}});
    }
    if (kind != "history")
      observer({{"type", "progress"},
                {"kind", kind},
                {"phase", "end"},
                {"processed", 0}});
  }
  checkCancelled(*cancelled);
  result["cookieCount"] = sensitive.cookies.size();
  result["addressCount"] = sensitive.addresses.size();
  result["cardCount"] = sensitive.cards.size();
  checkCancelled(*cancelled);
  auto token = keep(std::move(sensitive), generation);
  if (!token.empty())
    result["vaultToken"] = token;
  return result;
}
Json chooseFile(const std::string &kind) {
#ifdef _WIN32
  Microsoft::WRL::ComPtr<IFileOpenDialog> dialog;
  if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr,
                              CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&dialog))))
    throw Failure("dialog", "Could not open the file chooser");
  COMDLG_FILTERSPEC filter{kind == "passwordsCSV" ? L"Password CSV"
                                                  : L"Bookmarks HTML",
                           kind == "passwordsCSV" ? L"*.csv" : L"*.html;*.htm"};
  dialog->SetFileTypes(1, &filter);
  dialog->SetOptions(FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST |
                     FOS_FORCEFILESYSTEM);
  auto response = dialog->Show(GetActiveWindow());
  if (response == HRESULT_FROM_WIN32(ERROR_CANCELLED))
    return nullptr;
  if (FAILED(response))
    throw Failure("dialog", "File chooser failed");
  Microsoft::WRL::ComPtr<IShellItem> item;
  dialog->GetResult(&item);
  PWSTR value = nullptr;
  if (FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &value)))
    throw Failure("dialog", "Selected file has no local path");
  auto path = Path(value).u8string();
  CoTaskMemFree(value);
  return path;
#else
  (void)kind;
  return nullptr;
#endif
}
} // namespace
void SetEventSink(EventSink sink) {
  std::lock_guard<std::mutex> lock(stateMutex);
  eventSink = std::move(sink);
}
void SetImportWriter(ImportWriter writer) {
  std::lock_guard<std::mutex> lock(stateMutex);
  importWriter = std::move(writer);
}
#if defined(BAY_IMPORT_LINUX_TEST)
void AdvanceImportClockForTesting(int seconds) {
  testClockOffset.fetch_add(seconds);
}
#endif
void SetExtensionWriter(ExtensionWriter writer) {
  std::lock_guard<std::mutex> lock(stateMutex);
  extensionWriter = std::move(writer);
}
std::string Invoke(const std::string &, const std::string &method,
                   const std::string &argsJson) {
  auto args = Json::parse(argsJson);
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
  struct PrivateArguments {
    Json &args;
    ~PrivateArguments() { wipeJson(args); }
  } privateArguments{args};
#endif
  Json result;
  if (method == "listBrowsers") {
    Json sources = Json::array();
    for (auto &browser : browsers()) {
      auto found = profiles(browser);
      if (found.empty())
        continue;
      if (!browser.firefox) {
        for (auto &profile : found) {
          try {
            if (!extensions(fs::u8path(profile.at("path").get<std::string>()))
                     .empty())
              profile["available"].push_back("extensions");
          } catch (const std::exception &) {
            // A bad preferences file must not hide the profile's other data.
          }
        }
      }
      sources.push_back({{"id", browser.id},
                         {"name", browser.name},
                         {"family", browser.firefox       ? "firefox"
                                    : browser.id == "arc" ? "arc"
                                                          : "chromium"},
                         {"requiresExport", false},
                         {"needsKeychain", !browser.firefox},
                         {"profiles", found}});
    }
    result = sources.dump();
  } else if (method == "importData")
    result = import(args).dump();
  else if (method == "cancelImport") {
    std::lock_guard<std::mutex> lock(stateMutex);
    auto it = jobs.find(args.at(0).get<std::string>());
    if (it != jobs.end())
      it->second->store(true);
    else if (cancelledJobs.size() < 1024)
      cancelledJobs.insert(args.at(0).get<std::string>());
  } else if (method == "unlockBrowser") {
    auto id = args.at(0).get<std::string>();
    bool found = false;
    for (auto &browser : browsers())
      if (browser.id == id) {
        found = true;
        if (browser.firefox) {
          std::lock_guard<std::mutex> lock(stateMutex);
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
          auto &old = firefoxPasswords[id];
          volatile char *bytes = old.data();
          for (std::size_t i = 0; i < old.size(); ++i)
            bytes[i] = 0;
          linuxFirefoxRoots[id] = browser.root;
#endif
          firefoxPasswords[id] = args.size() > 1 && !args[1].is_null()
                                     ? args[1].get<std::string>()
                                     : "";
        } else {
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
          std::uint64_t generation;
          {
            std::lock_guard<std::mutex> lock(stateMutex);
            generation = unlockGeneration;
          }
          auto secrets = std::make_shared<ChromiumSecretContext>(
              unlockLinuxChromiumSecrets(
                  linuxChromiumBrowser(browser.productId), true));
          std::lock_guard<std::mutex> lock(stateMutex);
          if (generation != unlockGeneration)
            throw Failure("cancelled", "The browser unlock was cancelled");
          linuxBrowserKeys[id] = {browser.root, browser.productId,
                                  std::move(secrets)};
#else
          auto key = chromiumKey(browser.root);
          std::lock_guard<std::mutex> lock(stateMutex);
          if (browserKeys.count(id))
            bay::sync::erase(browserKeys[id]);
          browserKeys[id] = std::move(key);
#endif
        }
        break;
      }
    if (!found)
      throw Failure("notFound", "Browser is unavailable");
  } else if (method == "isBrowserUnlocked") {
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
    const auto id = args.at(0).get<std::string>();
    result = false;
    for (const auto &browser : browsers()) {
      if (browser.id != id)
        continue;
      std::lock_guard<std::mutex> lock(stateMutex);
      auto unlocked = linuxBrowserKeys.find(id);
      result = browser.firefox
                   ? firefoxPasswords.count(id) &&
                         linuxFirefoxRoots.count(id) &&
                         linuxFirefoxRoots[id] == browser.root
                   : unlocked != linuxBrowserKeys.end() &&
                         unlocked->second.root == browser.root &&
                         unlocked->second.product == browser.productId;
      break;
    }
#else
    std::lock_guard<std::mutex> lock(stateMutex);
    auto id = args.at(0).get<std::string>();
    result = browserKeys.count(id) != 0 || firefoxPasswords.count(id) != 0;
#endif
  } else if (method == "forgetUnlockedKeys") {
    std::lock_guard<std::mutex> lock(stateMutex);
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST)
    ++unlockGeneration;
    linuxBrowserKeys.clear();
    linuxFirefoxRoots.clear();
#endif
    for (auto &key : browserKeys)
      bay::sync::erase(key.second);
    browserKeys.clear();
    for (auto &password : firefoxPasswords) {
      volatile char *p = password.second.data();
      for (std::size_t i = 0; i < password.second.size(); ++i)
        p[i] = 0;
    }
    firefoxPasswords.clear();
    ++vaultGeneration;
    vault.clear();
  } else if (method == "discardImported") {
    std::lock_guard<std::mutex> lock(stateMutex);
    vault.erase(args.at(0).get<std::string>());
  } else if (method == "writeImported") {
    SensitiveImport data;
    ImportWriter writer;
    const auto token = args.at(0).get<std::string>();
    auto cancelled = std::make_shared<std::atomic_bool>(false);
    std::uint64_t generation;
    std::chrono::steady_clock::time_point time;
    {
      std::lock_guard<std::mutex> lock(stateMutex);
      purge();
      auto it = vault.find(token);
      if (it == vault.end())
        throw Failure("notFound",
                      "The imported secrets expired. Run the import again");
      generation = vaultGeneration;
      time = it->second.time;
      data = std::move(it->second.data);
      vault.erase(it);
      writer = importWriter;
      jobs[token] = cancelled;
      if (cancelledJobs.erase(token))
        cancelled->store(true);
    }
    struct Cleanup {
      std::string token;
      ~Cleanup() {
        std::lock_guard<std::mutex> lock(stateMutex);
        jobs.erase(token);
        cancelledJobs.erase(token);
      }
    } cleanup{token};
    checkCancelled(*cancelled);
    if (!writer)
      throw Failure(
          "unavailable",
          "The browser engine is not ready to accept imported secrets");
    auto written =
        writer(args.at(1).get<std::string>(),
               args.at(2).get<std::vector<std::string>>(), data, *cancelled);
    checkCancelled(*cancelled);
    if (!written.is_object())
      throw Failure("invalid_result", "Invalid engine import reply");
    // The old token remains single-use. A successor carries the same staged
    // snapshot to another Space and retains the original expiry deadline.
    auto successor = keep(std::move(data), generation, time);
    if (!successor.empty())
      written["token"] = successor;
    result = written.dump();
  } else if (method == "writeExtension") {
    auto found = resolve(args.at(0), args.at(1));
    if (found.first.firefox)
      throw Failure("unsupported",
                    "Firefox extension import is unavailable on this desktop");
    const auto id = args.at(2).get<std::string>();
    auto source = fs::u8path(found.second.at("path").get<std::string>());
    auto selections = extensions(source);
    auto selected = std::find_if(
        selections.begin(), selections.end(),
        [&](const Json &entry) { return entry.value("id", "") == id; });
    if (selected == selections.end() ||
        selected->value("webStoreUrl", "") !=
            "https://chromewebstore.google.com/detail/" + id)
      throw Failure("notFound", "The source extension is no longer installed");
    ExtensionWriter writer;
    {
      std::lock_guard<std::mutex> lock(stateMutex);
      writer = extensionWriter;
    }
    if (!writer)
      throw Failure("unavailable",
                    "The browser engine is not ready to import extensions");
    auto reply = writer(args.at(3).get<std::string>(),
                        {{"id", id},
                         {"sourceId", id},
                         {"sourceProfilePath", source.u8string()},
                         {"source", "chromium"},
                         {"store", true},
                         {"enabled", true},
                         {"pinned", false}});
    if (!reply.is_object())
      throw Failure("invalid_result", "Invalid engine extension import reply");
    if (!reply.contains("error") &&
        (reply.value("id", "") != id || !reply.contains("installed") ||
         !reply["installed"].is_boolean() ||
         (reply.value("updateMode", "") != "store" &&
          reply.value("updateMode", "") != "local")))
      throw Failure("invalid_result", "Invalid engine extension import reply");
    result = reply.dump();
  } else if (method == "listExtensions") {
    auto found = resolve(args.at(0), args.at(1));
    result = (found.first.firefox
                  ? Json::array()
                  : extensions(
                        fs::u8path(found.second.at("path").get<std::string>())))
                 .dump();
  } else if (method == "importBookmarksHTML")
    result = parseNetscapeBookmarks(
                 readText(fs::u8path(args.at(0).get<std::string>())))
                 .dump();
  else if (method == "importPasswordsCSV")
    result =
        parsePasswordsCSV(readText(fs::u8path(args.at(0).get<std::string>())))
            .dump();
  else if (method == "chooseImportFile") {
    auto kind = args.at(0).get<std::string>();
    if (kind == "safariExport")
      throw Failure("unsupported", "Safari import is available on macOS");
    result = chooseFile(kind);
  } else if (method == "safariHasFullDiskAccess")
    result = false;
  else if (method == "diaAutomationStatus" || method == "requestDiaAutomation")
    result = Json("notInstalled").dump();
  else
    throw Failure("unsupported",
                  "This import method is unavailable on Windows");
  return result.dump();
}
const std::vector<std::string> &MethodNames() {
  static const std::vector<std::string> methods = {
      "listBrowsers",    "importData",          "cancelImport",
      "unlockBrowser",   "isBrowserUnlocked",   "forgetUnlockedKeys",
      "writeImported",   "discardImported",     "listExtensions",
      "writeExtension",  "importBookmarksHTML", "importPasswordsCSV",
      "chooseImportFile"};
  return methods;
}
bool RequiresUIThread(const std::string &method) {
  static const std::vector<std::string> methods = {"chooseImportFile"};
  return std::find(methods.begin(), methods.end(), method) != methods.end();
}
std::string InvokeEnvelope(const std::string &method,
                           const std::string &argsJson) {
  try {
    auto &methods = MethodNames();
    if (std::find(methods.begin(), methods.end(), method) == methods.end())
      throw Failure("unsupported",
                    "This native method is unavailable on Windows");
    if (!Json::parse(argsJson).is_array())
      throw Failure("invalid_arguments",
                    "Native method arguments must be a JSON array");
    return Json{{"value", Json::parse(Invoke(kModuleName, method, argsJson))}}
        .dump();
  } catch (const Failure &error) {
    return Json{{"error", {{"code", error.code}, {"message", error.what()}}}}
        .dump();
  } catch (const Json::exception &) {
    return Json{{"error",
                 {{"code", "invalid_arguments"},
                  {"message", "Invalid native method arguments"}}}}
        .dump();
  } catch (const std::exception &error) {
    return Json{
        {"error", {{"code", "native_failure"}, {"message", error.what()}}}}
        .dump();
  }
}
} // namespace bay::importer
