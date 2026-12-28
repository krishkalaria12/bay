import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";

const UBO_ID = "fajbdaomknpkicfjcpipdmcpoamdmilh";

export const uboStoreDir = (dataDir) => join(dataDir, "Chromium", "Default", "Local Extension Settings", UBO_ID);
export const uboBlobDir = (dataDir) => join(dataDir, "Chromium", "Default", "IndexedDB", `chrome-extension_${UBO_ID}_0.indexeddb.blob`);

function files(dir, recursive) {
  try {
    return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
      const path = join(dir, e.name);
      if (e.isDirectory()) return recursive ? files(path, true) : [];
      return [{ path, size: statSync(path).size }];
    });
  } catch {
    return [];
  }
}

export const storeBytes = (dir, recursive = false) => files(dir, recursive).reduce((sum, f) => sum + f.size, 0);

export const uboLogBytes = (dataDir) =>
  files(uboStoreDir(dataDir), false)
    .filter((f) => f.path.endsWith(".log"))
    .reduce((sum, f) => sum + f.size, 0);
