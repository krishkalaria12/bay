// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_SYNC_PASSWORDS_H_
#define CHROME_BROWSER_BAY_DESKTOP_SYNC_PASSWORDS_H_

#include "base/functional/callback.h"
#include "base/values.h"

class Profile;
namespace bay {
// Linux: asks for the engine's OSCrypt encryptor once; until it comes, reads
// answer null. Call on the UI thread.
void PrepareSyncPasswords();
// BaySync.readPasswords: `profile`'s saved passwords for phone sync, read off
// the UI thread by Bay's Rust import readers: [{origin, url, username,
// password, created}], or null when one won't open, so sync never reads a
// locked store as deleted. Call on the UI thread; `done` hears it there.
void ReadSyncPasswords(Profile* profile,
                       base::OnceCallback<void(base::Value)> done);
}  // namespace bay
#endif  // CHROME_BROWSER_BAY_DESKTOP_SYNC_PASSWORDS_H_
