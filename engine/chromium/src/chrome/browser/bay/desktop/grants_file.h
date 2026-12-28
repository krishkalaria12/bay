// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_GRANTS_FILE_H_
#define CHROME_BROWSER_BAY_DESKTOP_GRANTS_FILE_H_

#include <optional>
#include <string>

#include "base/files/file.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/json/json_reader.h"
#include "base/values.h"

namespace bay {
// What a file of the person's grants holds: empty when there's no file yet, and
// nothing when there's one that can't be read now, which must not be saved
// over. A file that isn't a grants file at all is kept beside it as
// "<name>.unreadable". Blocks on the disk.
inline std::optional<base::DictValue> ReadGrantsFile(
    const base::FilePath& path) {
  const base::File file(path, base::File::FLAG_OPEN | base::File::FLAG_READ);
  if (!file.IsValid()) {
    return file.error_details() == base::File::FILE_ERROR_NOT_FOUND
               ? std::make_optional<base::DictValue>()
               : std::nullopt;
  }
  std::string text;
  if (!base::ReadFileToString(path, &text)) {
    return std::nullopt;
  }
  auto grants = base::JSONReader::ReadDict(text, base::JSON_PARSE_RFC);
  if (!grants &&
      base::ReplaceFile(path, path.AddExtensionASCII("unreadable"), nullptr)) {
    grants.emplace();
  }
  return grants;
}
}  // namespace bay

#endif  // CHROME_BROWSER_BAY_DESKTOP_GRANTS_FILE_H_
