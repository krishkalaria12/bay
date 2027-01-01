// Bay's content blocker as the engine asks it about each request (nncore's request filter hooks), on any thread: the
// engine and settings in force, replaced whole when a list or a setting changes, and the hooks that read them. One
// copy for the macOS host (packages/chromium/macos/NNCoreContentBlocker.mm) and Windows and Linux
// (desktop/content_blocker.cc). It uses the C ABI, the shared loader hook table and the standard library, so each build
// compiles it as it is.
//
// Every string a hook hands the engine is malloc'd (the engine frees it with free()); the library's own strings go
// back to the library.

#ifndef BAY_BLOCKER_HOOKS_H_
#define BAY_BLOCKER_HOOKS_H_

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

#include "bay_adblock.h"
#if __has_include("bay/filter/nn_filter_hooks.h")
#include "bay/filter/nn_filter_hooks.h"
#else
#include "../../../../engine/shared/src/bay/filter/nn_filter_hooks.h"
#endif

namespace bay_blocker {

// A compiled engine, shared by every request reading it and freed with the last.
class Engine {
 public:
  explicit Engine(BayBlocker* blocker) : blocker_(blocker) {}
  BayBlocker* blocker() const { return blocker_.get(); }

 private:
  struct Free {
    void operator()(BayBlocker* blocker) const { bay_blocker_free(blocker); }
  };
  std::unique_ptr<BayBlocker, Free> blocker_;
};

// What the hooks read: replaced whole, never changed in place.
struct Live {
  std::shared_ptr<Engine> engine;
  bool enabled = true;
  // Sites blocking is paused on (each covers its subdomains).
  std::vector<std::string> allowed;
  // Sites visited despite a block on the page itself; their requests are still filtered.
  std::vector<std::string> pages;
};

// Never destroyed: a request may still be reading at exit.
inline std::mutex& LiveLock() {
  static std::mutex* lock = new std::mutex;
  return *lock;
}
inline std::atomic<uint64_t>& LiveGeneration() {
  static auto* generation = new std::atomic<uint64_t>(1);
  return *generation;
}
inline std::shared_ptr<const Live>& LiveSlot() {
  static auto* live = new std::shared_ptr<const Live>(std::make_shared<Live>());
  return *live;
}
inline std::shared_ptr<const Live> Current() {
  // Thread-local generation cache avoids locking LiveLock() 6-10x per HTTP request.
  thread_local uint64_t cached_generation = 0;
  thread_local std::shared_ptr<const Live> cached_live;
  const uint64_t gen = LiveGeneration().load(std::memory_order_acquire);
  if (cached_generation == gen && cached_live) {
    return cached_live;
  }
  std::lock_guard<std::mutex> lock(LiveLock());
  cached_live = LiveSlot();
  cached_generation = LiveGeneration().load(std::memory_order_acquire);
  return cached_live;
}
inline void Publish(std::shared_ptr<const Live> live) {
  std::lock_guard<std::mutex> lock(LiveLock());
  LiveSlot() = std::move(live);
  LiveGeneration().fetch_add(1, std::memory_order_release);
}

// How long the request filter's lookups take, for the blocker's stats.
struct Timings {
  std::atomic<uint64_t> lookups{0};
  std::atomic<uint64_t> nanos{0};
  std::atomic<uint64_t> max_nanos{0};
};
inline Timings& Timing() {
  static auto* timings = new Timings;
  return *timings;
}

// The host slice of a URL or origin ("" when it has none), zero allocations.
inline std::string_view HostViewOf(std::string_view url) {
  const size_t scheme = url.find("://");
  const size_t start = scheme == std::string_view::npos ? 0 : scheme + 3;
  const size_t end = url.find_first_of("/?#", start);
  std::string_view authority =
      url.substr(std::min(start, url.size()), end == std::string_view::npos ? std::string_view::npos : end - start);
  const size_t at = authority.rfind('@');
  if (at != std::string_view::npos) authority.remove_prefix(at + 1);
  if (!authority.empty() && authority.front() == '[') {
    const size_t close = authority.find(']');
    if (close != std::string_view::npos) authority = authority.substr(0, close + 1);
  } else {
    authority = authority.substr(0, authority.find(':'));
  }
  return authority;
}
inline std::string_view HostViewOf(const char* url) { return url ? HostViewOf(std::string_view(url)) : std::string_view(); }

// The lowercased host of a URL or origin ("" when it has none).
inline std::string HostOf(std::string_view url) {
  std::string host(HostViewOf(url));
  for (char& c : host) {
    if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
  }
  return host;
}
inline std::string HostOf(const char* url) { return url ? HostOf(std::string_view(url)) : std::string(); }

inline bool EqualsAsciiIgnoreCase(std::string_view a, std::string_view b) {
  if (a.size() != b.size()) return false;
  for (size_t i = 0; i < a.size(); ++i) {
    char ca = a[i];
    char cb = b[i];
    if (ca >= 'A' && ca <= 'Z') ca = static_cast<char>(ca - 'A' + 'a');
    if (cb >= 'A' && cb <= 'Z') cb = static_cast<char>(cb - 'A' + 'a');
    if (ca != cb) return false;
  }
  return true;
}

// A paused site covers its subdomains: "example.com" covers "www.example.com".
inline bool Covers(std::string_view allowed, std::string_view host) {
  if (allowed.empty() || host.empty()) return false;
  if (EqualsAsciiIgnoreCase(host, allowed)) return true;
  return host.size() > allowed.size() && host[host.size() - allowed.size() - 1] == '.' &&
         EqualsAsciiIgnoreCase(host.substr(host.size() - allowed.size()), allowed);
}

inline bool PausedOn(const Live& live, std::string_view host) {
  if (live.allowed.empty() || host.empty()) return false;
  return std::any_of(live.allowed.begin(), live.allowed.end(),
                     [&](const std::string& allowed) { return Covers(allowed, host); });
}

inline const char* Or(const char* text, const char* fallback) { return text ? text : fallback; }

inline bool OrdinaryFiltering(const Live& live, const char* top, const char* fallback) {
  return live.enabled && (live.allowed.empty() || !PausedOn(live, HostViewOf(top && *top ? top : fallback)));
}

// Modifiers, cosmetic rules and scriptlets follow ordinary blocking.
inline std::shared_ptr<const Live> Filtering(const char* top, const char* fallback) {
  auto live = Current();
  return live->engine && OrdinaryFiltering(*live, top, fallback) ? live : nullptr;
}

// Look up current rules for every frame and every subsequent batch, including after a list or pause change.
inline std::shared_ptr<const Live> ForFrame(const char* frame, const char* page) {
  std::string_view url = Or(frame, "");
  if (!url.starts_with("http://") && !url.starts_with("https://")) return nullptr;
  return Filtering(page, nullptr);
}

// A library string as the engine's to free.
inline char* CopyOf(char* text) {
  char* copy = text ? strdup(text) : nullptr;
  bay_string_free(text);
  return copy;
}

// The request filter: whether to fail the request, and in `redirect` a blocked request's stand-in or an allowed
// one's URL without its tracking parameters ($removeparam; `any_origin` when the rewrite may cross origins).
inline bool Match(const BayFilterRequest* hop, const char* url, const char* source, const char* top, const char* type,
                  const char* method, char** redirect, bool* any_origin) {
  if (redirect) *redirect = nullptr;
  if (any_origin) *any_origin = false;
  auto live = Current();
  if (!live->engine) return false;
  const auto start = std::chrono::steady_clock::now();
  BayBlocker* blocker = live->engine->blocker();
  BayBlockerMatch match{};
  // A prepared hop with a null top is a temporary tab pause. The standalone
  // hook can also have a missing top, in which case its source still applies.
  if ((hop && !top) || !OrdinaryFiltering(*live, top, source)) {
    if (type && !strcmp(type, "popup")) return false;  // The document check shows the warning.
    const auto* temporary = hop ? nullptr : bay_filter_new(url, Or(source, ""), Or(type, "other"), Or(method, "GET"), 0);
    match.blocked = bay_filter_security_blocked(blocker, hop ? hop : temporary);
    if (temporary) bay_filter_free(temporary);
  } else {
    match = hop ? bay_filter_match(blocker, hop)
                : bay_blocker_match(blocker, url, Or(source, ""), Or(type, "other"), Or(method, "GET"));
  }
  const char* answer = match.blocked ? match.redirect : match.rewrite;
  if (redirect && answer) *redirect = strdup(answer);
  if (any_origin && !match.blocked && match.rewrite_any_origin) *any_origin = true;
  bay_string_free(match.redirect);
  bay_string_free(match.rewrite);
  if (match.blocked && type && !strcmp(type, "document")) {
    const std::string host = HostOf(url);
    for (const std::string& page : live->pages) {
      if (Covers(page, host)) {
        // Visit Anyway lifts the block whole: no stand-in either.
        if (redirect) {
          free(*redirect);
          *redirect = nullptr;
        }
        return false;
      }
    }
  }
  const uint64_t nanos = static_cast<uint64_t>(
      std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - start).count());
  Timings& timing = Timing();
  timing.lookups.fetch_add(1, std::memory_order_relaxed);
  timing.nanos.fetch_add(nanos, std::memory_order_relaxed);
  uint64_t max = timing.max_nanos.load(std::memory_order_relaxed);
  while (nanos > max && !timing.max_nanos.compare_exchange_weak(max, nanos, std::memory_order_relaxed)) {
  }
  return match.blocked;
}

inline bool Filter(const char* url, const char* source, const char* top, const char* type, const char* method,
                   char** redirect, bool* any_origin) {
  return Match(nullptr, url, source, top, type, method, redirect, any_origin);
}

// The trusted header client uses the factory's top page (or its source when opaque).
inline bool DiscardsResponseCookies(const char* host, const char* top) {
  auto live = Filtering(top, nullptr);
  return live && bay_blocker_discards_response_cookies(live->engine->blocker(), host);
}

// $header, $ipaddress, $permissions and ##^responseheader: the response's verdict as JSON, or null.
inline char* Response(const char* url, const char* source, const char* top, const char* type, const char* method,
                      const char* ip, const char* headers) {
  std::shared_ptr<const Live> live = Filtering(top, source);
  if (!live) return nullptr;
  return CopyOf(bay_blocker_response(live->engine->blocker(), url, Or(source, ""), Or(type, "other"),
                                     Or(method, "GET"), ip, Or(headers, "[]")));
}

// Every response's question: whether $replace or an HTML ##^ rule wants its body.
inline bool BodyFilterApplies(const char* url, const char* source, const char* top, const char* type,
                              const char* method, int status, const char* content_type,
                              const char* content_disposition) {
  std::shared_ptr<const Live> live = Filtering(top, url);
  return live && bay_blocker_body_filter_applies(live->engine->blocker(), url, Or(source, ""), Or(type, "other"),
                                                 Or(method, "GET"), status, Or(content_type, ""),
                                                 Or(content_disposition, ""));
}

inline uint8_t* CopyBody(uint8_t* filtered, size_t filtered_length, size_t* out_length) {
  if (!filtered) return nullptr;
  auto* copy = static_cast<uint8_t*>(malloc(std::max<size_t>(filtered_length, 1)));
  if (copy) {
    memcpy(copy, filtered, filtered_length);
    *out_length = filtered_length;
  }
  bay_bytes_free(filtered, filtered_length);
  return copy;
}

// A whole body the gate asked for. Holds the engine, which a list update may replace while this runs.
inline uint8_t* BodyFiltered(const char* url, const char* source, const char* top, const char* type,
                             const char* method, const char* content_type, const uint8_t* body, size_t length,
                             size_t* out_length) {
  *out_length = 0;
  std::shared_ptr<const Live> live = Filtering(top, url);
  if (!live) return nullptr;
  size_t filtered_length = 0;
  uint8_t* filtered = bay_blocker_body_filter(live->engine->blocker(), url, Or(source, ""), Or(type, "other"),
                                              Or(method, "GET"), Or(content_type, ""), body, length, &filtered_length);
  return CopyBody(filtered, filtered_length, out_length);
}

// What $requestheader rules read for this request, nearly always nothing.
inline char* RequestHeaderNames(const char* url, const char* source, const char* top, const char* type,
                                const char* method) {
  std::shared_ptr<const Live> live = Filtering(top, url);
  if (!live) return nullptr;
  return CopyOf(bay_blocker_request_header_names(live->engine->blocker(), url, Or(source, ""), Or(type, "other"),
                                                 Or(method, "GET")));
}

// $requestheader, with the headers it asked for.
inline bool RequestHeadersBlocked(const char* url, const char* source, const char* top, const char* type,
                                  const char* method, const char* headers) {
  std::shared_ptr<const Live> live = Filtering(top, url);
  return live && bay_blocker_request_headers_blocked(live->engine->blocker(), url, Or(source, ""), Or(type, "other"),
                                                     Or(method, "GET"), Or(headers, "[]"));
}

// Whether a response's hostname is an alias of a blocked one.
inline bool CnameBlocked(const char* url, const char* alias, const char* source, const char* top, const char* type,
                         const char* method) {
  std::shared_ptr<const Live> live = Filtering(top, url);
  return live && bay_blocker_cname_blocked(live->engine->blocker(), url, alias, Or(source, ""), Or(type, "other"),
                                           Or(method, "GET"));
}

// $csp rules, while the navigation waits.
inline char* ContentSecurityPolicy(const char* url, const char* source, const char* top, const char* type) {
  std::shared_ptr<const Live> live = Filtering(top, url);
  if (!live) return nullptr;
  return CopyOf(
      bay_blocker_content_security_policy(live->engine->blocker(), url, Or(source, ""), Or(type, "document")));
}

// A document's scriptlets, while its renderer waits.
inline char* Scriptlets(const char* frame_url, const char* top_origin) {
  std::shared_ptr<const Live> live = Filtering(top_origin, frame_url);
  if (!live) return nullptr;
  return CopyOf(bay_blocker_scriptlets(live->engine->blocker(), frame_url));
}

// A hop caches only URL parsing. Re-read the live policy for every stage, just
// like the standalone hooks above (also used by older NNCore frameworks).
inline constexpr NNFilterHooks kFilterHooks{
    .prepare = bay_filter_new,
    .release = bay_filter_free,
    .match = [](const BayFilterRequest* hop, const char* url, const char* top, const char* type, char** redirect,
                bool* any_origin) { return Match(hop, url, nullptr, top, type, nullptr, redirect, any_origin); },
    .names =
        [](const BayFilterRequest* hop, const char* top) {
          auto live = Filtering(top, nullptr);
          return live ? CopyOf(bay_filter_request_header_names(live->engine->blocker(), hop)) : nullptr;
        },
    .blocked =
        [](const BayFilterRequest* hop, const char* top, const char* headers) {
          auto live = Filtering(top, nullptr);
          return live && bay_filter_request_headers_blocked(live->engine->blocker(), hop, headers);
        },
    .cname =
        [](const BayFilterRequest* hop, const char* top, const char* alias) {
          auto live = Filtering(top, nullptr);
          return live && bay_filter_cname_blocked(live->engine->blocker(), hop, alias);
        },
    .csp =
        [](const BayFilterRequest* hop, const char* top) {
          auto live = Filtering(top, nullptr);
          return live ? CopyOf(bay_filter_csp(live->engine->blocker(), hop)) : nullptr;
        },
    .response =
        [](const BayFilterRequest* hop, const char* top, const char* ip, void* context, const char* (*headers)(void*)) {
          auto live = Filtering(top, nullptr);
          return live ? CopyOf(bay_filter_response(live->engine->blocker(), hop, ip, context, headers)) : nullptr;
        },
    .discards_cookies =
        [](const char* url, const char* top) {
          auto live = Filtering(top, nullptr);
          return live && bay_blocker_discards_cookies(live->engine->blocker(), url);
        },
    .wants_body =
        [](const BayFilterRequest* hop, const char* top, int status, const char* type, const char* disposition) {
          auto live = Filtering(top, nullptr);
          return live && bay_filter_wants_body(live->engine->blocker(), hop, status, type, disposition);
        },
    .body = [](const BayFilterRequest* hop, const char* top, const char* type, const uint8_t* body, size_t length,
               size_t* out_length) -> uint8_t* {
      *out_length = 0;
      auto live = Filtering(top, nullptr);
      if (!live) return nullptr;
      size_t size = 0;
      auto* filtered = bay_filter_body(live->engine->blocker(), hop, type, body, length, &size);
      return CopyBody(filtered, size, out_length);
    }};

}  // namespace bay_blocker

#endif  // BAY_BLOCKER_HOOKS_H_
