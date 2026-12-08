#pragma once
#include <filesystem>
#include <functional>
#include <optional>
#include <string>
#include <utility>
#include <vector>
// BaySync on Windows and Linux: the engine's saved passwords for a loaded profile (sync.readPasswords). Bay's sync
// itself runs in the app (bay-sync-engine).
namespace bay::sync {
// The host resolves only loaded, non-private profiles. Empty paths are refused.
using ProfileResolver =
    std::function<std::pair<std::filesystem::path, std::filesystem::path>(
        const std::string &)>;
void SetProfileResolver(ProfileResolver resolver);
using PasswordDecryptor =
    std::function<std::optional<std::string>(const std::string &)>;
void SetPasswordDecryptor(PasswordDecryptor decryptor);
inline constexpr char kModuleName[] = "BaySync";
const std::vector<std::string> &MethodNames();
// A contract envelope ({"value"} or {"error"}); catches every exception before Chromium.
std::string InvokeEnvelope(const std::string &method,
                           const std::string &argsJson);
} // namespace bay::sync
