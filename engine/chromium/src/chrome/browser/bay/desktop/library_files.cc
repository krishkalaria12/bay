// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/library_files.h"

#include <algorithm>
#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include "base/base64.h"
#include "base/containers/span.h"
#include "base/files/file_enumerator.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/path_service.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/uuid.h"
#include "chrome/common/chrome_paths.h"

namespace bay {
namespace {

constexpr char kCacheFolder[] = "cache";
constexpr base::TimeDelta kCacheAge = base::Days(1);
constexpr std::array<uint8_t, 8> kPngSignature = {0x89, 'P',  'N',  'G',
                                                  0x0D, 0x0A, 0x1A, 0x0A};

base::FilePath MediaDirectory() {
  base::FilePath root;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &root))
    return {};
  return root.AppendASCII("Library Media");
}

bool IsPng(std::string_view bytes) {
  return bytes.size() > 24 &&
         std::ranges::equal(base::as_byte_span(bytes).first(kPngSignature.size()),
                            base::as_byte_span(kPngSignature));
}

// Big-endian, from the IHDR chunk right after the signature.
int PngDimension(std::string_view bytes, size_t offset) {
  const auto byte = [&](size_t i) {
    return static_cast<uint32_t>(static_cast<uint8_t>(bytes[offset + i]));
  };
  const uint32_t value =
      byte(0) << 24 | byte(1) << 16 | byte(2) << 8 | byte(3);
  return value > 1'000'000 ? 0 : static_cast<int>(value);
}

void RemoveOldCaptures(const base::FilePath& cache) {
  const base::Time oldest = base::Time::Now() - kCacheAge;
  base::FileEnumerator files(cache, false, base::FileEnumerator::FILES,
                             FILE_PATH_LITERAL("*.png"));
  for (auto file = files.Next(); !file.empty(); file = files.Next()) {
    if (files.GetInfo().GetLastModifiedTime() < oldest)
      base::DeleteFile(file);
  }
}

// Writes a new PNG in the cache, named here so a caller can't choose where it
// lands.
std::optional<base::FilePath> WriteCapture(std::string_view bytes) {
  auto directory = MediaDirectory();
  if (directory.empty() || !IsPng(bytes))
    return std::nullopt;
  directory = directory.AppendASCII(kCacheFolder);
  if (!base::CreateDirectory(directory))
    return std::nullopt;
  RemoveOldCaptures(directory);
  const auto file = directory.AppendASCII(
      base::Uuid::GenerateRandomV4().AsLowercaseString() + ".png");
  if (!base::WriteFile(file, bytes)) {
    base::DeleteFile(file);
    return std::nullopt;
  }
  return file;
}

std::optional<base::DictValue> StoreCaptureOnWorker(std::string base64) {
  std::string bytes;
  if (!base::Base64Decode(base64, &bytes))
    return std::nullopt;
  const auto file = WriteCapture(bytes);
  if (!file)
    return std::nullopt;
  return base::DictValue()
      .Set("path", file->AsUTF8Unsafe())
      .Set("width", PngDimension(bytes, 16))
      .Set("height", PngDimension(bytes, 20));
}

}  // namespace

// static
void LibraryFiles::StoreCapture(std::string base64, StoredImage done) {
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_BLOCKING},
      base::BindOnce(&StoreCaptureOnWorker, std::move(base64)),
      std::move(done));
}

// static
void LibraryFiles::DiscardCapture(const base::DictValue& image) {
  const auto* text = image.FindString("path");
  const auto media = MediaDirectory();
  if (!text || media.empty())
    return;
  const auto path = base::FilePath::FromUTF8Unsafe(*text);
  const auto cache = media.AppendASCII(kCacheFolder);
  if (!path.IsAbsolute() || path.ReferencesParent() || path.DirName() != cache ||
      path.Extension() != FILE_PATH_LITERAL(".png") ||
      !base::Uuid::ParseLowercase(
           path.BaseName().RemoveExtension().AsUTF8Unsafe()).is_valid())
    return;
  base::ThreadPool::PostTask(
      FROM_HERE,
      {base::MayBlock(), base::TaskPriority::USER_VISIBLE,
       base::TaskShutdownBehavior::BLOCK_SHUTDOWN},
      base::BindOnce([](base::FilePath path) { base::DeleteFile(path); }, path));
}

}  // namespace bay
