#include "../portable/SyncCrypto.h"
#include <limits>
#include <memory>
#include <openssl/evp.h>
#include <openssl/rand.h>

namespace bay::sync {
namespace {
void check(int result) {
  if (result != 1)
    throw Failure("crypto", "Linux cryptography operation failed");
}
int length(std::size_t n) {
  if (n > static_cast<std::size_t>(std::numeric_limits<int>::max()))
    throw Failure("format", "Input is too large");
  return static_cast<int>(n);
}
Bytes crypt(bool seal, const Bytes &key, const Bytes &nonce, const Bytes &input,
            const Bytes &aad) {
  if (key.size() != 32 || nonce.size() != 12 || (!seal && input.size() < 16))
    throw Failure("format", "Invalid AES-GCM input");
  const auto bodyLength = seal ? input.size() : input.size() - 16;
  const auto bodySize = length(bodyLength);
  const auto aadSize = length(aad.size());
  std::unique_ptr<EVP_CIPHER_CTX, decltype(&EVP_CIPHER_CTX_free)> ctx(
      EVP_CIPHER_CTX_new(), EVP_CIPHER_CTX_free);
  if (!ctx)
    throw Failure("crypto", "Could not allocate AES-GCM context");
  Bytes output(bodyLength + 16);
  try {
    check(EVP_CipherInit_ex(ctx.get(), EVP_aes_256_gcm(), nullptr, key.data(),
                            nonce.data(), seal ? 1 : 0));
    int count = 0, written = 0;
    check(EVP_CipherUpdate(ctx.get(), nullptr, &count, aad.data(), aadSize));
    check(EVP_CipherUpdate(ctx.get(), output.data(), &written, input.data(),
                           bodySize));
    if (!seal)
      check(EVP_CIPHER_CTX_ctrl(
          ctx.get(), EVP_CTRL_GCM_SET_TAG, 16,
          const_cast<std::uint8_t *>(input.data() + bodyLength)));
    if (EVP_CipherFinal_ex(ctx.get(), output.data() + written, &count) != 1)
      throw Failure(seal ? "crypto" : "authentication",
                    "AES-GCM authentication failed");
    if (seal)
      check(EVP_CIPHER_CTX_ctrl(ctx.get(), EVP_CTRL_GCM_GET_TAG, 16,
                                output.data() + bodyLength));
    output.resize(bodyLength + (seal ? 16 : 0));
    return output;
  } catch (...) {
    erase(output);
    throw;
  }
}
} // namespace
Bytes randomBytes(std::size_t count) {
  Bytes out(count);
  check(RAND_bytes(out.data(), length(count)));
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
} // namespace bay::sync
