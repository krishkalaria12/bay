// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/document_store.h"

#include "base/path_service.h"
#include "chrome/common/chrome_paths.h"

namespace bay {

// static
base::FilePath DocumentStore::DefaultDirectory() {
  base::FilePath root;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &root))
    return {};
  return root.AppendASCII("BayDocuments");
}

}  // namespace bay
