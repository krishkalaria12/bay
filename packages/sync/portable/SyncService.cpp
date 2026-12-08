#include "SyncService.h"
#include "../../import/portable/ImportCore.h"
#include <mutex>
#include <nlohmann/json.hpp>
namespace bay::sync {
using Json = nlohmann::json;
namespace {
std::mutex stateMutex;
ProfileResolver profileResolver;
PasswordDecryptor passwordDecryptor;
Json readPasswords(const Json &args) {
  auto profile = args.at(0).get<std::string>();
  if (profile.find_first_of("/\\:") != std::string::npos || profile == ".." ||
      profile == ".")
    throw Failure("format", "Invalid profile id");
  // Resolve through Chrome rather than guessing user-data/profile paths.
  ProfileResolver resolve;
  PasswordDecryptor decryptor;
  {
    std::lock_guard<std::mutex> lock(stateMutex);
    resolve = profileResolver;
    decryptor = passwordDecryptor;
  }
  if (!resolve)
    throw Failure("profile_unavailable", "This browser profile is not loaded");
  // The host may marshal profile resolution to the browser UI sequence, so no
  // lock is held while waiting for it or for the disk.
  auto paths = resolve(profile);
  if (paths.first.empty() || paths.second.empty())
    throw Failure("profile_unavailable", "This browser profile is not loaded");
  try {
#if defined(__linux__) || defined(BAY_IMPORT_LINUX_TEST) ||                    \
    defined(BAY_SYNC_LINUX_TEST)
    return bay::importer::readEnginePasswords(paths.second, decryptor);
#else
    return bay::importer::readEnginePasswords(paths.first, paths.second);
#endif
  } catch (const std::exception &) {
    return nullptr;
  }
}
} // namespace
void SetProfileResolver(ProfileResolver resolver) {
  std::lock_guard<std::mutex> lock(stateMutex);
  profileResolver = std::move(resolver);
}
void SetPasswordDecryptor(PasswordDecryptor decryptor) {
  std::lock_guard<std::mutex> lock(stateMutex);
  passwordDecryptor = std::move(decryptor);
}
const std::vector<std::string> &MethodNames() {
  static const std::vector<std::string> methods = {"readPasswords"};
  return methods;
}
std::string InvokeEnvelope(const std::string &method,
                           const std::string &argsJson) {
  try {
    if (method != "readPasswords")
      throw Failure("unsupported", "This native sync method is unavailable");
    auto args = Json::parse(argsJson);
    if (!args.is_array())
      throw Failure("invalid_arguments",
                    "Native method arguments must be a JSON array");
    return Json{{"value", readPasswords(args)}}.dump();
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
} // namespace bay::sync
