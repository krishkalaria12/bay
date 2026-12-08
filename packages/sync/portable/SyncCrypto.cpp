#include "SyncCrypto.h"

namespace bay::sync {
void erase(Bytes &data) noexcept {
  volatile std::uint8_t *p = data.data();
  for (std::size_t i = 0; i < data.size(); ++i)
    p[i] = 0;
  data.clear();
}
std::string base32(const Bytes &input) {
  static constexpr char alphabet[] = "abcdefghijklmnopqrstuvwxyz234567";
  std::string result;
  unsigned buffer = 0, bits = 0;
  for (auto byte : input) {
    buffer = (buffer << 8) | byte;
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      result += alphabet[(buffer >> bits) & 31];
    }
    buffer &= (1u << bits) - 1;
  }
  if (bits)
    result += alphabet[(buffer << (5 - bits)) & 31];
  return result;
}
} // namespace bay::sync
