// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_FILTER_NN_SCRIPTLET_FILTER_H_
#define BAY_FILTER_NN_SCRIPTLET_FILTER_H_

#include <stdint.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <string_view>

namespace nncore {

// The browser owns the only writable mapping. Bits never change after
// publication. Even a renderer with an older Mojo update queued sees its
// snapshot revoked before the browser starts using a different engine.
struct ScriptletFilter {
  std::atomic<uint32_t> valid{0};
  std::array<uint8_t, 32768> bits{};

  // adblock::utils::fast_hash (SeaHash 4). The renderer doesn't link the
  // Rust blocker. Consume little-endian words, zero-padding the final word.
  static uint64_t Hash(std::string_view label) {
    auto mix = [](uint64_t x) {
      constexpr uint64_t kMultiplier = 0x6eed0e9da4d94a4fULL;
      x *= kMultiplier;
      return (x ^ ((x >> 32) >> (x >> 60))) * kMultiplier;
    };
    std::array<uint64_t, 4> state{0x16f11fe89b0d677cULL, 0xb480a793d8e6c86cULL,
                                  0x6fe2e5aaf078ebc9ULL, 0x14f994a4c5259381ULL};
    for (size_t offset = 0; offset < label.size(); offset += 8) {
      uint64_t word = 0;
      size_t shift = 0;
      for (unsigned char byte : label.substr(offset, 8)) {
        word |= uint64_t{byte} << shift;
        shift += 8;
      }
      auto& lane = state[(offset / 8) % 4];
      lane = mix(lane ^ word);
    }
    return mix(state[0] ^ state[1] ^ state[2] ^ state[3] ^ label.size());
  }

  bool Contains(uint64_t hash) const {
    for (size_t i = 0; i < 4; ++i, hash >>= 16) {
      const size_t bit = hash & 0xffff;
      if (!(bits[i * 8192 + bit / 8] & (1 << (bit % 8)))) {
        return false;
      }
    }
    return true;
  }

  // Host suffixes, entities (including multi-label entities) and public
  // suffixes are all contiguous runs of labels. Probing this superset avoids
  // depending on Blink and adblock having identical public suffix lists.
  bool MayInject(std::string_view host) const {
    if (host.empty() || host.size() > 253 || host.front() == '.' ||
        host.back() == '.' || host.find("..") != std::string_view::npos ||
        !std::ranges::all_of(host, [](char c) {
          return (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
                 c == '-' || c == '.';
        }) ||
        std::ranges::count(host, '.') >= 8) {
      return true;
    }
    for (;;) {
      for (size_t end = host.find('.'); end != std::string_view::npos;
           end = host.find('.', end + 1)) {
        if (Contains(Hash(host.substr(0, end)))) {
          return true;
        }
      }
      if (Contains(Hash(host))) {
        return true;
      }
      const size_t dot = host.find('.');
      if (dot == std::string_view::npos) {
        return !valid.load(std::memory_order_acquire);
      }
      host.remove_prefix(dot + 1);
    }
  }
};

}  // namespace nncore

#endif  // BAY_FILTER_NN_SCRIPTLET_FILTER_H_
