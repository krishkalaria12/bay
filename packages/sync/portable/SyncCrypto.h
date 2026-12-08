#pragma once
#include <cstdint>
#include <stdexcept>
#include <string>
#include <vector>

// The byte helpers and platform cryptography the Windows and Linux importers share. Bay's sync format itself is
// bay-sync's (packages/rust/bay-sync), in the app.
namespace bay::sync {
using Bytes = std::vector<std::uint8_t>;
struct Failure : std::runtime_error {
  std::string code;
  Failure(std::string code, std::string message)
      : std::runtime_error(std::move(message)), code(std::move(code)) {}
};
Bytes randomBytes(std::size_t count);
// AES-256-GCM: the sealed bytes end with their 16-byte tag.
Bytes aesGcmSeal(const Bytes &key, const Bytes &nonce, const Bytes &plain,
                 const Bytes &aad);
Bytes aesGcmOpen(const Bytes &key, const Bytes &nonce,
                 const Bytes &cipherAndTag, const Bytes &aad);
// Lowercase RFC 4648 base32 without padding.
std::string base32(const Bytes &bytes);
void erase(Bytes &bytes) noexcept;
#ifdef _WIN32
// DPAPI, bound to this Windows user.
Bytes unprotect(const Bytes &sealed);
#endif
} // namespace bay::sync
