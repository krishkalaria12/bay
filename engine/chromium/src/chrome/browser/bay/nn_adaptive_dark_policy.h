// Copyright 2026 Bay. Apache-2.0.
//
// Adaptive Dark Mode's choice for a page, with no Chromium types so its unit
// tests build alone: whether a page at |scheme|://|host| is darkened.

#ifndef CHROME_BROWSER_BAY_NN_ADAPTIVE_DARK_POLICY_H_
#define CHROME_BROWSER_BAY_NN_ADAPTIVE_DARK_POLICY_H_

#include <cstddef>
#include <functional>
#include <map>
#include <string>
#include <string_view>

namespace bay::adaptive_dark {

// The app keeps the same caps (bay-state's adaptive_dark.rs).
inline constexpr size_t kMaxSites = 4096;
inline constexpr size_t kMaxHostBytes = 253;

struct Policy {
  // Bay is dark: nothing adapts otherwise.
  bool dark = false;
  // The setting: the choice of every site without its own.
  bool everywhere = false;
  // Each site's own choice, by its exact host.
  std::map<std::string, bool, std::less<>> sites;
};

// Web pages and local files; never the browser's, an extension's or DevTools.
inline bool CoversScheme(std::string_view scheme) {
  return scheme == "http" || scheme == "https" || scheme == "file";
}

// Whether |host| may join the policy's sites.
inline bool TakesSite(const Policy& policy, std::string_view host) {
  return !host.empty() && host.size() <= kMaxHostBytes &&
         policy.sites.size() < kMaxSites;
}

inline bool Adapts(const Policy& policy,
                   std::string_view scheme,
                   std::string_view host) {
  if (!policy.dark || !CoversScheme(scheme)) {
    return false;
  }
  const auto site = policy.sites.find(host);
  return site == policy.sites.end() ? policy.everywhere : site->second;
}

}  // namespace bay::adaptive_dark

#endif  // CHROME_BROWSER_BAY_NN_ADAPTIVE_DARK_POLICY_H_
