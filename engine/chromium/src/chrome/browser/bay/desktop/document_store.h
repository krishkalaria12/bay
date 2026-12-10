// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_DOCUMENT_STORE_H_
#define CHROME_BROWSER_BAY_DESKTOP_DOCUMENT_STORE_H_

#include "base/files/file_path.h"

namespace bay {

// Where the app keeps its documents, which it reads and writes itself.
class DocumentStore {
 public:
  // <user data>/BayDocuments.
  static base::FilePath DefaultDirectory();
};

}  // namespace bay
#endif  // CHROME_BROWSER_BAY_DESKTOP_DOCUMENT_STORE_H_
