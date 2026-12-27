# Signing and checking Bay widgets

Enable App Groups for **both** the app and its `.widgets` extension in the Apple developer account. Associate the matching group with both identifiers and regenerate their provisioning profiles. The Share extension needs no access.

| Build | App identifier | Shared group |
| --- | --- | --- |
| Release | `in.krishkalaria.bay.mobile` | `group.in.krishkalaria.bay.mobile.widgets` |
| Debug | `in.krishkalaria.bay.mobile.native` | `group.in.krishkalaria.bay.mobile.native.widgets` |
| Debug lab | `in.krishkalaria.bay.mobile.native.lab` | `group.in.krishkalaria.bay.mobile.native.lab.widgets` |

Regenerate the project with `scripts/generate.sh`. On a signed archive, set `app` to the path of `Products/Applications/Bay.app` and inspect the signed entitlements.

```sh
codesign -d --entitlements - "$app"
codesign -d --entitlements - "$app/PlugIns/BayWidgets.appex"
plutil -extract NSSupportsLiveActivities raw "$app/Info.plist"
```

Both signatures should list the same group from the table under `com.apple.security.application-groups`. The plist value should be true. If a profile lacks the group, update it before signing. An unsigned simulator run cannot verify device provisioning.

Check on a signed device that both targets can open the same group. Without access, the widget shows a generic shortcut. The snapshot uses complete file protection and excludes backups. WidgetKit controls timeline refresh and privacy redaction.

- On iOS 17 or later, add Synced tabs and edit its Device and Space selection. Test pinning two different pairs, going offline, closing a remote tab, disabling tab sync, removing a device, and signing out. A stale tap must show Sync settings. Lock the phone and check redaction. Existing search widgets retain their kind on iOS 18 and later.
- With VoiceOver and large text enabled, check the source and freshness, then each title and reading percentage. Check that a redacted or dimmed widget exposes no title, device or Space to VoiceOver. Unlock and check that the chosen source returns.
- On iOS 16.2 or later, try a long transfer with and without a total, switch away, and tap the activity to open Downloads. Deny Live Activities and repeat. Cancel, fail, or force quit during a download and relaunch. Stale progress should direct the user to Downloads. ActivityKit provides no guarantee of background execution. Private transfers use ordinary background time and skip both continued-processing banners and completion notifications. They may pause sooner after leaving Bay. Files of at least 10 MB qualify immediately. Other transfers qualify after three seconds in progress. Updates are spaced at least five seconds apart and expire after one minute without fresh progress.
- On iOS 16 or later, run Look up text from Shortcuts with a URL, a long phrase and no phrase. Check that the draft appears once after launch or welcome, sends no suggestion requests, and leaves private input untouched.
