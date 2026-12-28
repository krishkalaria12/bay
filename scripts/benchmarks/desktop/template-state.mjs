import { uboBlobDir, uboLogBytes, uboStoreDir, storeBytes } from "./ubo-cache.mjs";

const MB = 1048576;

export function templateSizes(dataDir) {
  return {
    uboStoreMB: storeBytes(uboStoreDir(dataDir)) / MB,
    uboBlobsMB: storeBytes(uboBlobDir(dataDir), true) / MB,
    uboLogMB: uboLogBytes(dataDir) / MB,
  };
}
