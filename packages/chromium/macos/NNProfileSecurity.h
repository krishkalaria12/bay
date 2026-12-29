// macOS decides which launches may open the installed profile with Bay Safe Storage.
#pragma once

#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <sys/stat.h>
#include <cctype>
#include <cstring>
#include <string>
#include <string_view>
#include <vector>

namespace nncore_host {

inline SecRequirementRef BayReleaseRequirement() {
  SecRequirementRef requirement = nullptr;
  // Developer ID Application, with the same signing team and identifier for Stable and Nightly.
  const auto status = SecRequirementCreateWithString(
      CFSTR("anchor apple generic and identifier \"in.krishkalaria.bay\" and "
            "certificate 1[field.1.2.840.113635.100.6.2.6] exists and "
            "certificate leaf[field.1.2.840.113635.100.6.1.13] exists and "
            "certificate leaf[subject.OU] = \"GP328GJT66\""),
      kSecCSDefaultFlags, &requirement);
  return status == errSecSuccess ? requirement : nullptr;
}

inline bool IsBayRelease() {
#if DEBUG || !BAY_DISTRIBUTION
  return false;
#else
  SecCodeRef code = nullptr;
  if (SecCodeCopySelf(kSecCSDefaultFlags, &code) != errSecSuccess) return false;
  SecRequirementRef requirement = BayReleaseRequirement();
  bool valid = requirement && SecCodeCheckValidity(code, kSecCSDefaultFlags, requirement) == errSecSuccess;
  if (requirement) CFRelease(requirement);
  CFRelease(code);
  return valid;
#endif
}

enum class ProfileMode { Denied, Scratch, Installed };

// Presence matters. Other modules treat even an empty override as a test instance.
// Never put a test launch on the installed directory, even with a mock key.
inline ProfileMode SelectProfile(const char *dataDir, bool (*isRelease)() = IsBayRelease) {
  if (dataDir && *dataDir) return ProfileMode::Scratch;
  if (dataDir || getenv("BAY_BACKGROUND") || getenv("BAY_TEST_REAUTH") ||
      getenv("BAY_TEST_TELEMETRY_ENDPOINT") || getenv("BAY_SPIKE_ENGINE_CHECK") ||
      getenv("BAY_DEV_RENDER_HIDDEN") || getenv("CFFIXED_USER_HOME") || !isRelease())
    return ProfileMode::Denied;
  return ProfileMode::Installed;
}

// Check each directory below the account home before creating any missing ones.
// A symlink in Library, Application Support, the bundle folder or Chromium would
// give the release key to a different directory.
inline bool InstalledPathAllowed(NSString *installed) {
  if (!installed.absolutePath) return false;
  NSString *bundle = installed.stringByDeletingLastPathComponent;
  NSString *support = bundle.stringByDeletingLastPathComponent;
  for (NSString *path in @[support.stringByDeletingLastPathComponent, support, bundle, installed]) {
    struct stat info;
    if (lstat(path.fileSystemRepresentation, &info) == 0) {
      if (!S_ISDIR(info.st_mode)) return false;
    } else if (errno != ENOENT) {
      return false;
    }
  }
  return true;
}

// Compare file identities after creating the requested directory. This catches case aliases and
// scratch paths symlinked to the installed profile. Never open installed cookies with a mock key.
inline bool SeparateScratchDirectory(NSString *scratch, NSString *installed) {
  struct stat a, b;
  if (!scratch.length || !installed.length || stat(scratch.fileSystemRepresentation, &a) != 0) return false;
  if (stat(installed.fileSystemRepresentation, &b) != 0) return errno == ENOENT;
  return a.st_dev != b.st_dev || a.st_ino != b.st_ino;
}

// Chromium normalizes DIR_USER_DATA with realpath. Compare the actual browser
// directory and the parsed mock switch with the host decision before selecting v10.
inline bool AllowKeyProvider(ProfileMode mode, NSString *installed, NSString *selected,
                             NSString *effective, bool mock) {
  if (mode == ProfileMode::Denied || (mode == ProfileMode::Scratch) != mock) return false;
  if (mock) {
    if (!SeparateScratchDirectory(selected, installed)) return false;
  } else if (![installed isEqualToString:selected] || !InstalledPathAllowed(installed)) {
    return false;
  }
  char resolved[PATH_MAX];
  return selected.absolutePath && effective.absolutePath &&
         realpath(selected.fileSystemRepresentation, resolved) &&
         strcmp(resolved, effective.fileSystemRepresentation) == 0;
}

// The host owns the data directory even on test launches. Chromium accepts both one and two dashes.
inline bool OverridesDataDirectory(std::string_view arg) {
  constexpr std::string_view space = " \t\r\n\v\f";
  auto start = arg.find_first_not_of(space);
  if (start == std::string_view::npos) return false;
  arg.remove_prefix(start);
  const auto key = arg.substr(0, arg.find('='));
  const auto trimmed = key.substr(0, key.find_last_not_of(space) + 1);
  return trimmed == "--user-data-dir" || trimmed == "-user-data-dir";
}

// Returned pointers borrow both extra and argv until ChromeMain returns.
inline std::vector<const char *> LaunchArguments(ProfileMode mode, std::vector<std::string> &extra,
                                                 int argc, const char *const *argv) {
  if (mode == ProfileMode::Denied) return {};
  const bool mockKeychain = mode == ProfileMode::Scratch;
  if (mockKeychain) extra.push_back("--use-mock-keychain");
  // Chrome's switches that answer capture prompts by themselves pick the fake list's "default" microphone, which is the
  // Mac's real one: a test instance never takes them.
  auto autoAccepts = [](std::string_view sw) {
    return getenv("BAY_BACKGROUND") && (sw.starts_with("--use-fake-ui-for-media-stream") ||
                                         sw.starts_with("--auto-accept-camera-and-microphone-capture"));
  };
  // DevTools, extra switches and argv reach Chrome only on its mock keychain, where the real Safe Storage key can't be
  // read. On the real one they would open the owner's profile to whoever started the app (cookies decrypted over CDP,
  // saved passwords filled into a page) without Touch ID; the engine's browser process also drops every switch that
  // could, however it's spelled (nn_main_delegate.cc).
  if (const char *port = getenv("BAY_REMOTE_DEBUGGING_PORT"); port && mockKeychain) {
    extra.push_back(std::string("--remote-debugging-port=") + port);
    extra.push_back("--remote-allow-origins=*");
  }
  if (const char *switches = getenv("BAY_CHROMIUM_SWITCHES"); switches && mockKeychain) {
    auto mergeFeatureSwitch = [&](const std::string &full, const char *prefix) -> bool {
      const size_t len = strlen(prefix);
      if (full.compare(0, len, prefix) != 0) return false;
      const std::string added = full.substr(len);
      if (added.empty()) return true;
      for (std::string &existing : extra) {
        if (existing.compare(0, len, prefix) == 0) {
          if (existing.size() > len) existing += ",";
          existing += added;
          return true;
        }
      }
      extra.push_back(full);
      return true;
    };
    NSString *all = [@" " stringByAppendingString:[NSString stringWithUTF8String:switches] ?: @""];
    for (NSString *item in [all componentsSeparatedByString:@" --"]) {
      NSString *sw = [item stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
      std::string full = std::string("--") + sw.UTF8String;
      if (!sw.length || OverridesDataDirectory(full) || autoAccepts(full.c_str())) continue;
      if (mergeFeatureSwitch(full, "--enable-features=")) continue;
      if (mergeFeatureSwitch(full, "--disable-features=")) continue;
      extra.push_back(full);
    }
  }
  // Cocoa's argument-domain defaults ("-NSAppSleepDisabled YES", as the perf bench passes) are AppKit's, read from the
  // process's own arguments: Chrome would take the value for a URL to open, so its command line goes without them.
  // The host's switches go first, right after the program: Chrome stops reading switches at a "--", and the data dir
  // must never be lost to one (PreSandboxStartup CHECKs that Chrome has it).
  std::vector<const char *> args = {argc > 0 && argv[0] ? argv[0] : "Bay"};
  for (const std::string &s : extra) args.push_back(s.c_str());
  for (int i = 1; mockKeychain && i < argc; i++) {
    const char *arg = argv[i];
    if (!arg) break;
    const bool cocoaDefault = arg[0] == '-' && arg[1] != '-' && isalpha((unsigned char)arg[1]) &&
                              strncmp(arg, "-psn_", 5) != 0 && i + 1 < argc;
    if (cocoaDefault) {
      i++;
      continue;
    }
    if (OverridesDataDirectory(arg) || autoAccepts(arg)) continue;
    args.push_back(arg);
  }
  return args;
}

}  // namespace nncore_host
