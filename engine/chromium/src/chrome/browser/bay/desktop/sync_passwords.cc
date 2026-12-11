// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/sync_passwords.h"

#include <optional>
#include <string>
#include <utility>

#include "base/compiler_specific.h"
#include "base/containers/span.h"
#include "base/files/file_path.h"
#include "base/json/json_reader.h"
#include "base/memory/scoped_refptr.h"
#include "base/no_destructor.h"
#include "base/task/thread_pool.h"
#include "build/build_config.h"
#include "chrome/browser/bay/desktop/bay_import.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/profiles/profile.h"
#include "content/public/browser/browser_thread.h"
#if BUILDFLAG(IS_LINUX)
#include "components/os_crypt/async/browser/os_crypt_async.h"
#include "components/os_crypt/async/common/encryptor.h"
#endif

namespace bay {
namespace {
#if BUILDFLAG(IS_LINUX)
// Bay's providers decrypt v10, desktop-backed v11 and portal v12; the
// refcounted encryptor is safe on workers.
scoped_refptr<os_crypt_async::Encryptor>& Encryptor() {
  static base::NoDestructor<scoped_refptr<os_crypt_async::Encryptor>> encryptor;
  return *encryptor;
}
bool Open(void* context,
          const uint8_t* sealed,
          size_t length,
          void* sink,
          BayImportPut put) {
  auto plain = static_cast<const os_crypt_async::Encryptor*>(context)
                   ->DecryptData(UNSAFE_BUFFERS(base::span(sealed, length)));
  if (!plain)
    return false;
  put(sink, reinterpret_cast<const uint8_t*>(plain->data()), plain->size());
  volatile char* bytes = plain->data();
  for (size_t i = 0; i < plain->size(); ++i)
    UNSAFE_BUFFERS(bytes[i]) = 0;
  return true;
}
#endif
struct Request {
  base::FilePath user_data;
  base::FilePath profile;
#if BUILDFLAG(IS_LINUX)
  scoped_refptr<os_crypt_async::Encryptor> encryptor;
#endif
};
base::Value Read(Request request) {
  const std::string profile = request.profile.AsUTF8Unsafe();
  const std::string root = request.user_data.AsUTF8Unsafe();
#if BUILDFLAG(IS_LINUX)
  if (!request.encryptor)
    return base::Value();
  char* answer = bay_import_engine_passwords(profile.c_str(), root.c_str(),
                                             &Open, request.encryptor.get());
#else
  char* answer = bay_import_engine_passwords(profile.c_str(), root.c_str(),
                                             nullptr, nullptr);
#endif
  auto parsed = base::JSONReader::Read(answer ? answer : "", base::JSON_PARSE_RFC);
  // Wipes the answer's passwords as it frees it.
  bay_import_string_free(answer);
  return parsed && parsed->is_list() ? std::move(*parsed) : base::Value();
}
}  // namespace

void PrepareSyncPasswords() {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
#if BUILDFLAG(IS_LINUX)
  static bool asked = false;
  if (std::exchange(asked, true))
    return;
  g_browser_process->os_crypt_async()->GetInstance(
      base::BindOnce([](scoped_refptr<os_crypt_async::Encryptor> encryptor) {
        Encryptor() = std::move(encryptor);
      }));
#endif
}
void ReadSyncPasswords(Profile* profile,
                       base::OnceCallback<void(base::Value)> done) {
  DCHECK_CURRENTLY_ON(content::BrowserThread::UI);
  Request request{profile->GetPath().DirName(), profile->GetPath()};
#if BUILDFLAG(IS_LINUX)
  request.encryptor = Encryptor();
#endif
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&Read, std::move(request)), std::move(done));
}
}  // namespace bay
