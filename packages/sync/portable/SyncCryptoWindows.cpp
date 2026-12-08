#include "SyncCrypto.h"
#include <algorithm>
#include <limits>
// First: bcrypt and wincrypt use its types.
#include <windows.h>

#include <bcrypt.h>
#include <wincrypt.h>
#pragma comment(lib, "bcrypt.lib")
#pragma comment(lib, "crypt32.lib")
#pragma comment(lib, "advapi32.lib")

namespace bay::sync {
namespace {
void check(NTSTATUS status) {
  if (status < 0)
    throw Failure("crypto", "Windows cryptography operation failed");
}
ULONG length(std::size_t n) {
  if (n > std::numeric_limits<ULONG>::max())
    throw Failure("format", "Input is too large");
  return static_cast<ULONG>(n);
}
struct Algorithm {
  BCRYPT_ALG_HANDLE value = nullptr;
  explicit Algorithm(LPCWSTR name, ULONG flags = 0) {
    check(BCryptOpenAlgorithmProvider(&value, name, nullptr, flags));
  }
  ~Algorithm() {
    if (value)
      BCryptCloseAlgorithmProvider(value, 0);
  }
};
Bytes crypt(bool seal, const Bytes &secret, const Bytes &nonce,
            const Bytes &input, const Bytes &aad) {
  if (secret.size() != 32 || nonce.size() != 12 || (!seal && input.size() < 16))
    throw Failure("format", "Invalid AES-GCM input");
  Algorithm algorithm(BCRYPT_AES_ALGORITHM);
  check(BCryptSetProperty(
      algorithm.value, BCRYPT_CHAINING_MODE,
      reinterpret_cast<PUCHAR>(const_cast<wchar_t *>(BCRYPT_CHAIN_MODE_GCM)),
      sizeof(BCRYPT_CHAIN_MODE_GCM), 0));
  BCRYPT_KEY_HANDLE handle = nullptr;
  check(BCryptGenerateSymmetricKey(algorithm.value, &handle, nullptr, 0,
                                   const_cast<PUCHAR>(secret.data()),
                                   length(secret.size()), 0));
  struct KeyCleanup {
    BCRYPT_KEY_HANDLE handle;
    ~KeyCleanup() { BCryptDestroyKey(handle); }
  } cleanup{handle};
  const auto bodyLength = seal ? input.size() : input.size() - 16;
  Bytes output(bodyLength), tag(16);
  if (!seal)
    std::copy(input.end() - 16, input.end(), tag.begin());
  BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO auth;
  BCRYPT_INIT_AUTH_MODE_INFO(auth);
  auth.pbNonce = const_cast<PUCHAR>(nonce.data());
  auth.cbNonce = length(nonce.size());
  auth.pbAuthData = const_cast<PUCHAR>(aad.data());
  auth.cbAuthData = length(aad.size());
  auth.pbTag = tag.data();
  auth.cbTag = length(tag.size());
  ULONG written = 0;
  // CNG treats a null output pointer as a length query, including for an empty
  // message.
  std::uint8_t empty = 0;
  auto status = seal ? BCryptEncrypt(handle, const_cast<PUCHAR>(input.data()),
                                     length(bodyLength), &auth, nullptr, 0,
                                     output.empty() ? &empty : output.data(),
                                     length(output.size()), &written, 0)
                     : BCryptDecrypt(handle, const_cast<PUCHAR>(input.data()),
                                     length(bodyLength), &auth, nullptr, 0,
                                     output.empty() ? &empty : output.data(),
                                     length(output.size()), &written, 0);
  if (status < 0) {
    erase(output);
    throw Failure(seal ? "crypto" : "authentication",
                  "AES-GCM authentication failed");
  }
  output.resize(written);
  if (seal)
    output.insert(output.end(), tag.begin(), tag.end());
  return output;
}
} // namespace
Bytes randomBytes(std::size_t count) {
  Bytes out(count);
  check(BCryptGenRandom(nullptr, out.data(), length(count),
                        BCRYPT_USE_SYSTEM_PREFERRED_RNG));
  return out;
}
Bytes aesGcmSeal(const Bytes &key, const Bytes &nonce, const Bytes &plain,
                 const Bytes &aad) {
  return crypt(true, key, nonce, plain, aad);
}
Bytes aesGcmOpen(const Bytes &key, const Bytes &nonce, const Bytes &cipher,
                 const Bytes &aad) {
  return crypt(false, key, nonce, cipher, aad);
}
Bytes unprotect(const Bytes &sealed) {
  DATA_BLOB input{length(sealed.size()), const_cast<BYTE *>(sealed.data())},
      output{};
  if (!CryptUnprotectData(&input, nullptr, nullptr, nullptr, nullptr,
                          CRYPTPROTECT_UI_FORBIDDEN, &output))
    throw Failure("locked", "Windows could not unlock this secret");
  Bytes value(output.pbData, output.pbData + output.cbData);
  SecureZeroMemory(output.pbData, output.cbData);
  LocalFree(output.pbData);
  return value;
}
} // namespace bay::sync
