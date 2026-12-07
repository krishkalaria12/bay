# Platform services inventory

Every native operation the shared app uses, by `crate::platform` capability module, with its macOS source and the
Windows/Linux backend it is routed to. macOS adapters retain `bay_engine::macos` operations. Pickers, clipboard writes, external links and native dialogs use callback wrappers on every desktop.
Windows/Linux items call the Chromium host's service bus (`bay_engine::chromium::services::{call, ask, subscribe}`),
whose module/method names and positional arguments are the WebUI contracts in
`engine/chromium/src/chrome/browser/bay/webui/native_contracts.g.h`.

Status:

- **wired**: the Rust adapter calls a host method whose dispatch `HostSession::Invoke` already serves (shared
  engine/browser services, `LibraryFiles`, window methods).
- **parent**: `HostSession` dispatches the native operation, but the GPUI caller must supply its originating window.
  Callers capture the exact registered native window before async work; closed or unregistered parents cancel without a coordinator/last-active fallback. Settings and Import use the same registered native utility backend; logical Settings requests resolve its typed GPUI window rather than an active-window fallback.
- **extract**: the Rust adapter calls the right contract method, but only the WebUI `NativeHost` dispatches it
  (plugins and the remaining document adapters). Move that dispatch into `HostSession` (or a native
  session adapter) so a GPUI session reaches it without a WebUI document. No Rust change is needed afterwards.
- **page**: needs a per-page host operation keyed by the hosted page's lease. The host worker exposes `PageView::call` for lease-bound operations. Rows marked **page** still need an additional page command or event adapter; failure is logged and value-returning adapters return None/false.
- **unsupported**: no Windows/Linux equivalent. The adapter answers failure (null, false, None or `{error}`), never
  success, and `platform::capabilities::CURRENT` turns the control off.

Transport contract (`bay_engine::chromium::services`): `args` is the JSON positional array,
`Ok` carries the unwrapped `value` of the host's `{value}` envelope, `Err` the `{error}` message, and
`subscribe(module, handler)` hears the host session's `Emit(module, event, payload)` with multiple handlers per module. The host snapshots the handler list before dispatch so service consumers cannot overwrite window/page listeners.

## Service bus verbs (`platform::services`, Swift `MacServices.on` on macOS)

Routed by `platform/services/routes.rs` (unit-tested by `cargo test -p bay-app --test service_routes`). A verb not
listed as routed answers null on Windows/Linux. `ask` answers only when the host replies before returning; callers of
routed verbs use `call`/`services::answer`.

| Verb | Windows | Linux | Status / UI |
| --- | --- | --- | --- |
| notifications.start | implicit HostSession startup | same | native owner connects after app-table installation; this legacy verb still returns null |
| notifications.permission / request | BayApp.notificationPermission / requestNotificationPermission | same (Linux: post/remove only, permission answers unavailable) | wired |
| notifications.post / remove | BayApp.postNotification [options] / removeNotifications [ids] | same | wired |
| notifications.openSettings | BayApp.openNotificationSettings → `true` | same | wired |
| notifications.response (event) | BayApp onNotificationResponse | same | wired through coordinator sessions |
| notifications.standIn | none | none | unsupported (macOS test stand-in only) |
| updater.state / start | BayApp.updaterState (updater_service_win) | BayApp.updaterState (app_services_linux: package-manager policy, `available: false`) | wired |
| updater.action check / installPending / automaticChecks / automaticDownloads / channel | BayApp.checkForUpdates / installPendingUpdate / setAutomaticUpdateChecks / setAutomaticUpdateDownloads / setUpdateChannel, then updaterState | Linux answers failure → null | wired except setUpdateChannel, which still has no Windows handler; Linux actions remain unavailable |
| updater.changed (event) | BayApp onUpdatePending → refetch updaterState | same | wired |
| updater.lastCheck / fixture / actions, updater.openUrls | none | none | unsupported; Settings shows "Not checked yet."; URL opens arrive as host app events |
| localFiles.inspect / list / open | BayLocalFiles.inspect / list / open [root, relative] | same | wired |
| localFiles.reconnect | BayLocalFiles.reconnect [root, kind] | same | wired with captured ServiceParent; native descriptor/cancel/error replies are adapted without changing the saved root alias |
| localFiles.drag | BayLocalFiles.startDrag [root, relativePathOrNull] | same | unsupported in native sessions; outgoing OS drag still requires the WebUI document and held gesture |
| localFiles.devDrop | BayLocalFiles.devDrop [window, paths] | same | unsupported in native sessions; macOS test harness only |
| localFiles.grant / watch / changed | none | none | unsupported: no security-scoped grants are needed; folder watching needs a host watch service, so pinned folders refresh on reopen |
| sharing.saveText / openText | BayShell.saveTextFile [name, text] / openTextFile [extensions] | same | parent |
| sharing.watch / folderChanged | BaySharedFolders.watch [path, on] per changed path, serialized until all replies settle / onChange {path} | same | wired; session-owned watchers and events |
| sharing.file / folder | none | none | unsupported (`share_sheet`): Share hidden |
| sync.readPasswords | BaySync.readPasswords [profile] | same | wired through shared native data dispatch |
| syncKit.pdf / preview | none (BaySync.recoveryKitPreview / saveRecoveryKit have other shapes) | same | unsupported (`recovery_kit_pdf`) |
| plugins.start / stop / post, plugins.message / exit | none (plugins.cc serves list/install/remove/reveal/fetch only) | same | unsupported (`plugin_processes`) |
| translate.* | none (BayTranslate is in the contracts, not implemented) | same | unsupported (`on_device_translation`): `translate::available()` is false |
| tidyTabs.*, tidyNames.*, askPage.* | none | none | unsupported (`on_device_model`): status parses as unavailable |
| import.safariAccess / safari / openDia / diaStatus / diaTabs | none | none | unsupported (`safari_and_dia_import`) |
| import.chooseFile | BayImport.chooseImportFile [bookmarksHTML / passwordsCSV] → native path or null on cancel | same | parent; shared import::choose_file helper feeds bookmarks and Settings password CSV reads |
| import.list / begin / read / write / unlock / forget / extensions / extension / debug | import/backend.rs owns jobs; BayImport.listBrowsers / importData / writeImported / unlockBrowser + isBrowserUnlocked / cancelImport + discardImported + forgetUnlockedKeys / listExtensions / writeExtension | same | adapted; native-session data dispatch is supplied by DesktopServices |
| import.progress (event) | BayImport.onImportEvent → import.progress, with native read jobId | same | adapted; native event fanout is supplied by DesktopServices |
| import.settings | none | none | unsupported; Safari/Dia privacy settings are capability-disabled |
| integration.* (Handoff, Dock, Spotlight, scripting, feedback draft) | none | none | unsupported (`mac_integration`) |
| accessibility.start / changed | none | none | unsupported (`accessibility_state`): app assumes no screen reader running |
| telemetry.id / info | none (BayApp.systemInfo differs) | same | unsupported: no telemetry id, nothing is sent |
| settings.watch / grouped / focusRing / icon, settings.colorsChanged / blockerChanged | none | none | unsupported: system colour/blocker change events and AppKit-drawn previews; Settings falls back to its own drawing |
| pinnedTile.render, switcher.capture / fixture / input | none | none | unsupported (AppKit renderers / dev harness) |
| onboarding.intro / introFrame / introStop / introSkip / mute / system / reduceMotion | none (BayApp.playIntroMusic family lives in the WebUI host) | same | unsupported (`mac_integration`): native intro is skipped; GPUI reduce-motion remains active |
| calendar.shortDate, pages.dateText | none | none | unsupported: callers fall back to their Rust formatting |
| engine.tabStrips / tabStripCommand / tabStrip | BayCEF.tabStrips [] / tabStripCommand [id, command] / onTabStrip | same | wired; subscriptions fan out alongside the engine host |
| profiles.deleteData | BayCEF.deleteProfileData [profile] | same | wired; preserves `{remaining}` and queued retry on failure |
| webkit.* | none | none | unsupported (`webkit_pages`) |

The portable import adapter preserves discovered browser and source-profile IDs, including sandbox roots, and parses
BayImport's JSON-string results. Reads get unique native job IDs. Job cancellation immediately cancels the active
reader or staged write, rejects queued operations and disposes any late vault token. Native writes check cancellation
before each engine batch. Writes consume an owned token and retain its native successor for the next destination. Successors keep the original ten-minute expiry. Job cleanup discards
unconsumed tokens; unlocked keys are forgotten after the last job ends. The native backend never sends cookies or
card values through the GPUI service bus. Extensions offered by the existing portable reader are enabled Chrome Web
Store extensions; writing them uses the verified engine import operation and its storage hydration. Firefox/local
extension discovery and preparation remain unavailable in this backend. macOS keeps its existing Swift services.

## Window and page hosting (`platform::shell`)

`ChromeWindow`, `PageView`, `LightsMode`, `on_window_event`, `on_page_event`, `prepare_transfer`,
`release_transfer`, `simulate_mouse_in_view`: macOS `bay_engine::macos::shell`; Windows/Linux
`bay_engine::chromium::shell` (hosting worker, same names and signatures). Host worker owns this contract. These imports are the only window/page backend dependency of the shared UI.

Shared-folder actions and local-file inspect/list/open/reconnect/acceptDrop dispatch through `DesktopServices`,
which owns their native picker callbacks, watcher lifetime, events and pending reply cancellation. Existing
`SharedFolders` and `LocalFileGrants` backends retain persistent grants and path/symlink checks. Native picker
calls use the exact captured `ServiceParent`; a closed parent never borrows another window.

`HostSession::RecordFileDrop` is a browser-only ingress for trusted OS file paths. `BayLocalFiles.acceptDrop []`
consumes only that live window session's latest record, once within two minutes, before the canonical backend
creates grants. WebUI forwards its browser-recorded document drag. **GPUI incoming native drop events remain
unwired** until a real window adapter calls this ingress; backend extraction alone does not enable drag/drop.
Native outgoing `startDrag` and macOS `devDrop`/`devUpload` hooks answer `unsupported_method`. WebUI retains its
explicit document/gesture adapter.

## Files (`platform::files`)

| Item | macOS | Windows / Linux | Status |
| --- | --- | --- | --- |
| choose_files(done) | shell::choose_files (sync, wrapped) | BayShell.pickFiles → file:// list | parent |
| choose_folder(done) | shell::choose_folder | BaySharedFolders.pick → granted folder | parent |
| choose_folder_titled(prompt, message, done) | system::choose_folder | BayExtensions.chooseFolder (host title) | wired |
| file_action(Exists) | shell::file_action | `Path::exists` in Rust | wired |
| perform(Open / Reveal / Trash / Copy, done), file_action | shell::file_action | BaySystem.openFile / revealFile / moveToTrash / copyFile | wired; result-dependent UI uses completion callbacks; fire-and-forget calls log failure and never report pending as success |
| file_icon(path, size) | shell::file_icon | BaySystem.fileIcon via `call`, cached by path/size; queued redraw on completion | wired; generic icon until native pixels arrive |

## Dialogs (`platform::dialogs`)

| Item | macOS | Windows / Linux | Status |
| --- | --- | --- | --- |
| confirm(title, message, confirm, suppression, done) | shell::confirm | BayShell.confirm [{title, message, confirmTitle, suppression}] → {confirmed, suppressed} | parent |
| confirm_destructive(..., done) | shell::confirm_destructive | BayShell.confirm with `destructive: true` | parent |
| prompt(..., done) | shell::prompt | BayShell.prompt [{title, message, placeholder, confirmTitle}] | parent |
| about_panel | shell::about_panel | none: the version is in Settings | unsupported; About command opens General Settings instead |

## HTTP (`platform::net`)

| Item | macOS | Windows / Linux | Status |
| --- | --- | --- | --- |
| request / request_cancellable / cancel_request | shell::request* (NSURLSession, binary bodies, real cancel) | HostSession-owned BayHttp.request [id, spec] / cancel [id], binary bodies, cookie-less requests and native cancellation | wired; 5 MiB bodies, 8 MiB wire, 128 headers / 64 KiB, 64 pending requests and 30 s timeout |
| fetch(url, done) | shell::fetch | BayHttp GET; 2xx body | wired |

Disabled redirects return the original 3xx status, headers and URL with an empty body. GET/HEAD uploads are rejected.
4xx/5xx response bodies are retained. Plugins reuse the native helper with their existing 5 MiB / 60 s limits.
Native Windows/Linux execution remains unverified.

## About (`platform::about`)

| Item | macOS | Windows / Linux | Status |
| --- | --- | --- | --- |
| version() | Info.plist CFBundleShortVersionString | cached BayApp.systemInfo `appVersion` via `call`, else build-time `BAY_APP_VERSION` | wired |
| release_notes_url() | Info.plist NNReleaseNotesURL | cached BayApp.systemInfo `releaseNotesURL`, validated HTTP(S); None if absent, matching the WebUI | wired; Changelog hidden until the host provides its page |
| engine_info(done) | shell::engine_info | BayCEF.engineInfo via `call` | wired |
| components(done) | shell::components | BayCEF.components | wired |

## Desktop integration (`platform::desktop`)

| Item | macOS | Windows | Linux | Status / UI |
| --- | --- | --- | --- | --- |
| is_default_browser / set_default_browser | shell | BaySystem.isDefaultBrowser / setAsDefaultBrowser (default_browser) | same (xdg) | wired; cached status updates request a queued redraw |
| login_item / set_login_item | shell (SMAppService) | BaySystem.launchAtLoginStatus / setLaunchAtLogin (platform_services_win) | autostart_linux | wired; set answers false until the host confirms |
| set_appearance | shell | BayShell.setAppearance (shell_appearance) | same | wired |
| haptic | shell | none | none | unsupported (`haptics`): no-op |
| set_app_icon, default_string, set_default_string | system | none | none | unsupported (`app_icon`): pane hidden |
| open_url | system (NSWorkspace) | BayApp.openExternalURL | same | wired; completion callback reports the native result; feedback falls back to copying its draft on failure |
| key_code, set_little_bay_hot_key, set_little_bay_menu_bar | engine (Carbon hot key, status item) | none (LittleBayAccess is macOS-only) | none | unsupported (`little_bay_global`): controls hidden, status Off |

## Privacy (`platform::privacy`)

| Item | macOS | Windows / Linux | Status |
| --- | --- | --- | --- |
| content_blocker(command, args, done) | shell (NNCoreContentBlocker) | BayCEF getContentBlocker / setContentBlockerEnabled / setFilterListEnabled / setContentBlockerAllowed / isContentBlockerAllowed / setBlockedPageAllowed / addFilterList / removeFilterList / getUserFilters / setUserFilters, answers reshaped to the bridge's | wired |
| clear_browsing_data | shell (Chromium + WebKit) | BayCEF.clearBrowsingData [profile, types, since] | wired |
| export_passwords | shell (save panel, Touch ID) | BayCEF.exportPasswords [profile] (needs a browser window) | wired |
| allow_blocked_page | shell | BayCEF.setBlockedPageAllowed [host, true, remember] | wired |

## Calendar (`platform::calendar`)

EventKit only. Windows/Linux: access `Restricted`, no calendars, requests refused. unsupported (`system_calendar`):
the sidebar calendar and its Settings pane are hidden.

## WebKit (`platform::webkit`)

All of `bay_engine::macos::webkit` (downloads, permissions, external apps, site settings, cookies, passkeys, private
sessions, zoom, fraud warnings). Windows/Linux: no id is WebKit's, nothing is reported, requests answer null.
unsupported (`webkit_pages`): the page-engine choice and passkey access are hidden.

## Prompts (`platform::prompts`)

| Item | Windows / Linux | Status |
| --- | --- | --- |
| resolve_permission / resolve_external_app | BayCEF.resolvePermission / resolveExternalApp | wired |
| chooser_select / chooser_action | BayChromeUI.selectDevice / cancelDeviceChooser / refreshDeviceChooser / openBluetoothSettings | wired |
| show_autofill_suggestions | BayChromeUI.showAutofillSuggestions via `ask` | wired (false unless answered at once) |
| on_host_event | prompt events come with page events | page |
| resolve_password / resolve_autofill | PageView.call resolvePasswordPrompt [action, username, null] / resolveAutofillPrompt [id, action] | wired through shared page_services, pending host integration |
| open_blocked_popup / make_active | openBlockedPopup command / no active-page adapter yet | page; unsupported calls log failure; activation returns false |
| dev_bluetooth_chooser / dev_records | none | unsupported (macOS test hooks) |

## Capture (`platform::capture`)

| Item | Windows / Linux | Status |
| --- | --- | --- |
| copy_image / copy_png / copy_quote | BayShell.copyImage [base64, url?] (shell_clipboard), completion callback | wired; copy toasts follow the actual native result |
| page_image / page_screenshot | PageView.call captureImage [options] / captureScreenshot [] | wired through shared page_services, pending host integration |
| backing_scale | fallback 1 | page; host scale snapshot still needed |
| portrait / markup / quote_card / MarkupPreview | none (Core Graphics renderers) | unsupported (`capture_rendering`): portrait command disabled, quote and markup buttons hidden |

## Extensions (`platform::extensions`)

| Item | Windows / Linux | Status |
| --- | --- | --- |
| call(list / searchEngineList / install / setEnabled / uninstall / reload / configure) | BayExtensions.* with the profile where the host reads it | wired |
| choose_folder(done) | BayExtensions.chooseFolder | wired |
| inspect(path, done) | BayExtensions.inspectUnpacked via `call` | wired; manifest I/O completes asynchronously |
| resolve_prompt | BayExtensions.resolveInstallPrompt | wired |
| action_states / side_panel_url | BayChromeUI.actionStates / sidePanelURL via `ask` | wired (None unless answered at once) |
| on_event | subscribe BayExtensions (onChanged; onInstallPrompt is NativeHost's) | wired / extract |
| set_host / execute_action | none | page |

## Media (`platform::media`)

| Item | Windows / Linux | Status |
| --- | --- | --- |
| set_display_media_picker / set_auto_pip_enabled | BayCEF.setDisplayMediaPicker / setAutoPictureInPicture | wired |
| display_sources | BayCEF.displayMediaSources via `ask` | wired (None unless answered at once) |
| cast_show / cast_start / cast_stop / cast_close / cast_watch_routes / terminate_cast_route, on_cast_event | BayChromeUI showCastDialog / startCasting / stopCasting / closeCastDialog / watchCastRoutes / terminateCastRoute, onCastRoutes | wired |
| share_tab_instead / stop_capture | BayChromeUI.changeCaptureSource / stopCapture via `ask` | wired |
| command / request_pip / exit_pip / download_image | PageView.call mediaCommand / requestPictureInPicture / exitPictureInPicture / downloadImage | wired through shared page_services, pending host integration |
| run_script | PageView.evaluate | wired through hosted page |
| resolve_display_media | PageView.call resolveDisplayMedia | host extraction from NativeHost into shared page dispatch still required |
| set_auto_pip / capture_source_id | per-page setAutoPictureInPicture command / no synchronous source-id getter | page; command failures logged, source id None |
| app_path | none | unsupported: no app icon in the share bar |

## Boosts, site, notifications, live clips

| Item | Windows / Linux | Status |
| --- | --- | --- |
| boosts::set_boosts | BayCEF.setBoosts | wired |
| boosts::set_boost_style | PageView.call setBoostStyle [css] | wired through shared page_services, pending host integration |
| site::set_search_engine_name | BayCEF.setSearchEngineName | wired |
| site::share | none | unsupported (`share_sheet`) |
| notifications::notification_action | no page notification reply adapter yet | page; logs missing delivery rather than reporting success |
| easel_live::LiveClip | none | unsupported: easel shows the clip's still image |

## Host lifecycle (`platform` root)

`run`, `terminate`, `reply_terminate`, `on_app_event`, `system_state`, `service_engine`, `application`,
`window_options`, `attach_page`, `route_window`, `simulate_mouse`, `data_dir`, `integration`: macOS adapter in
`platform/macos.rs`; the Windows/Linux adapter belongs to the hosting worker (`platform/chromium/host*.rs`).

## Integration and unresolved work

This commit removes app module gates and implements the Rust capability boundary. It does **not** complete Phase 0 or Phase 2 and does not establish a Windows/Linux UI build or native run.

The host worker must supply `bay_engine::chromium::shell`, the unchanged `services::{call, ask, subscribe}` transport, `PageView::call(&self, command: &str, params: &Value, done: impl FnOnce(Result<Value, String>) + 'static)`, and the Chromium `platform` root adapter. Its `open_window<V: 'static + gpui::Render>(cx: &mut App, chrome: &shell::ChromeWindow, options: WindowOptions, build: impl FnOnce(&mut Window, &mut App) -> Entity<V>) -> gpui::Result<WindowHandle<V>>` uses `App::open_platform_window`. The Mac equivalent delegates to `App::open_window`. The app exposes `app::launch()` and `app::stop()` for host-owned startup/shutdown. Linux sync-key identity must use Chromium's user-data root, independently of the document root.

Remaining native-host work, grouped by app caller:

| App caller / adapter | Remaining host work | Visible behavior until supplied |
| --- | --- | --- |
| commands::openFile; library::import_media; easel add images; platform::files/dialogs | Finish Settings/Import utility hosting and native picker acceptance; shared dispatch and captured-parent routing are integrated | Unregistered/closed parents cancel; generic file icons; failed open/copy operations show existing toasts |
| sharing::folders; desktop::files; platform::services routes | Native acceptance for extracted grants/actions/watchers and captured reconnect; wire trusted OS drop ingress and document-free outgoing drag | Shared-folder/reconnect pickers use captured parents; incoming native drops and outgoing native drags remain unavailable |
| settings/panes/general; onboarding/steps; command_bar; platform::desktop | Extract default_browser, platform_services_win/autostart_linux, external URL opening | Status cache begins off; native failure leaves state unchanged; external-link callers receive false |
| updates; platform::services | Extract updater_service_win/app_services_linux and events; implement Windows channel selection if offered | Default unavailable update state; no update success on null/error |
| desktop::notifications; prompts notification permission | Extract notification sink/events, preserve page notification identifiers and page click/close delivery | No permission/post success on unavailable service; unresolved page action logs failure |
| import/flow and import/flow/run | Dispatch BayImport data services from DesktopServices, forwarding onImportEvent to coordinator sessions | Rust job adapter and shared native fixtures cover reads, staging, cancellation and store extension writes; native Windows/Linux execution remains unverified |
| sync/mod, sync/kit, settings/panes/sync | Extract BaySync.readPasswords and save-file service; adapt recovery-kit PDF if required | Password handoff unavailable; PDF renderer off; text kit/copy remains available; no iCloud-only blocker on Windows/Linux |
| platform::net; live/http; sync; plugins/calls; kill_switches | Native acceptance for the shared BayHttp owner, binary bodies and real cancellation | Shared Rust fixtures and Chromium source checks pass; Windows/Linux network execution remains unverified |
| settings::ask_engine; platform::about | Extract engineInfo/systemInfo into native session | Version stamp or unavailable engine facts; components backend is already shared |
| prompts; extensions; media | Route host-only chooser/install events; add active-page, blocked-popup, extension host/action, per-page auto-PiP and capture-source operations | Value-returning missing operations fail; absent events produce no prompt; these controls still require host integration before native acceptance |
| platform::capture/backing_scale; easel/live | Supply real page scale and live-clip placement | Scale 1 fallback; live easels use still images |
| a11y; settings/focus_ring; sidebar/tiles; overlay_probe | Supply accessibility snapshot/events and optional native preview renderers if desired | Screen-reader snapshot absent; existing Rust/vector/generic drawing fallbacks; native development probes unavailable |

Apple-only WebKit, EventKit, Translation, Foundation Models, plugin WebKit processes, Handoff/Dock/Spotlight/scripting, app icons, global Little Bay controls and native share sheets remain capability-disabled. Apple Passwords export controls and Dock onboarding controls are also hidden. Their saved preferences remain intact. Image portrait/quote/markup rendering and recovery-kit PDF need portable renderers before their controls can be enabled.

## Literal service and event call sites

Paths below are relative to `bay-app/src`. The backend column applies to both Windows and Linux unless the service matrix above names a platform difference. Dynamic import job verbs and the typed capability functions are listed in the preceding tables.

| Verb or event | App call sites | Windows / Linux backend and status |
| --- | --- | --- |
| `accessibility.start` | `a11y.rs:34`, `a11y.rs:57` | unsupported; see capability/UI policy above |
| `askPage.ask` | `ask.rs:171` | unsupported; see capability/UI policy above |
| `askPage.status` | `ask.rs:62` | unsupported; see capability/UI policy above |
| `calendar.shortDate` | `calendar/mod.rs:125` | unsupported; see capability/UI policy above |
| `engine.tabStrip` | `chrome_tabs.rs:17` | BayCEF.onTabStrip, wired event |
| `engine.tabStripCommand` | `chrome_tabs.rs:33` | BayCEF.tabStripCommand, wired |
| `engine.tabStrips` | `chrome_tabs.rs:22` | BayCEF.tabStrips, wired |
| `import.begin` | `import/flow.rs:427` | adapted by import/backend.rs to the existing BayImport contract |
| `import.diaStatus` | `import/flow/run.rs:448`, `import/flow/run.rs:481` | unsupported; see capability/UI policy above |
| `import.diaTabs` | `import/flow/run.rs:494` | unsupported; see capability/UI policy above |
| `import.extension` | `import/flow/run.rs:108` | adapted by import/backend.rs to the existing BayImport contract |
| `import.forget` | `import/flow.rs:417`, `import/flow/run.rs:134`, `import/flow/run.rs:329`, `import/flow/run.rs:386`, `import/flow/run.rs:410`, `import/flow/run.rs:579` | adapted by import/backend.rs to the existing BayImport contract |
| `import.openDia` | `import/flow.rs:291` | unsupported; see capability/UI policy above |
| `import.read` | `import/flow/run.rs:302`, `import/flow/run.rs:69` | adapted by import/backend.rs to the existing BayImport contract |
| `import.safari` | `import/flow/run.rs:367` | unsupported; see capability/UI policy above |
| `import.safariAccess` | `import/flow.rs:136`, `import/flow.rs:255`, `import/flow/run.rs:350` | unsupported; see capability/UI policy above |
| `import.settings` | `import/window.rs:1507` | unsupported; Safari/Dia privacy controls are capability-disabled |
| `import.unlock` | `import/flow.rs:215`, `import/flow/run.rs:292`, `import/flow/run.rs:63` | adapted by import/backend.rs to the existing BayImport contract |
| `import.write` | `import/flow/run.rs:394`, `import/flow/run.rs:88` | adapted by import/backend.rs to the existing BayImport contract |
| `integration.command` | `mac/integration.rs:24` | unsupported; see capability/UI policy above |
| `integration.feedbackDraft` | `feedback.rs:18` | unsupported; see capability/UI policy above |
| `integration.iconChanged` | `settings/panes/app_icon.rs:132` | unsupported; see capability/UI policy above |
| `integration.inspect` | `mac/integration.rs:161` | unsupported; see capability/UI policy above |
| `integration.publish` | `mac/integration.rs:57` | unsupported; see capability/UI policy above |
| `integration.reply` | `mac/integration.rs:82` | unsupported; see capability/UI policy above |
| `integration.start` | `mac/integration.rs:20` | unsupported; see capability/UI policy above |
| `localFiles.devDrop` | `desktop/files.rs:640` | BayLocalFiles.devDrop, unsupported native hook |
| `localFiles.drag` | `desktop/files.rs:422` | BayLocalFiles.startDrag, unsupported native document adapter |
| `localFiles.grant` | `desktop/files.rs:388`, `desktop/files.rs:658` | unsupported; see capability/UI policy above |
| `localFiles.inspect` | `desktop/files.rs:173`, `desktop/files.rs:196`, `desktop/files.rs:85` | BayLocalFiles.inspect, wired |
| `localFiles.list` | `desktop/files.rs:90` | BayLocalFiles.list, wired |
| `localFiles.open` | `desktop/files.rs:153` | BayLocalFiles.open, wired |
| `localFiles.reconnect` | `desktop/files.rs:214` | BayLocalFiles.reconnect, captured parent dispatch and descriptor/cancel/error adaptation integrated |
| `localFiles.watch` | `desktop/files.rs:68` | unsupported; see capability/UI policy above |
| `notifications.openSettings` | `desktop/notifications.rs:121` | BayApp.openNotificationSettings, extract |
| `notifications.permission` | `desktop/notifications.rs:105` | BayApp.notificationPermission, extract |
| `notifications.post` | `desktop/notifications.rs:187`, `desktop/notifications.rs:86`, `plugins/calls.rs:241` | BayApp.postNotification, extract |
| `notifications.remove` | `desktop/notifications.rs:200`, `desktop/notifications.rs:96` | BayApp.removeNotifications, extract |
| `notifications.request` | `desktop/notifications.rs:111` | BayApp.requestNotificationPermission, extract |
| `notifications.response` | `desktop/notifications.rs:37` | BayApp.onNotificationResponse, extract event |
| `notifications.standIn` | `desktop/notifications.rs:232` | unsupported; see capability/UI policy above |
| `notifications.start` | `desktop/notifications.rs:34` | native notification sink registration, extract; null until implemented |
| `onboarding.intro` | `onboarding/intro.rs:82` | unsupported; see capability/UI policy above |
| `onboarding.introFrame` | `onboarding/intro.rs:95` | unsupported; see capability/UI policy above |
| `onboarding.introSkip` | `onboarding/intro.rs:60` | unsupported; see capability/UI policy above |
| `onboarding.introStop` | `onboarding/intro.rs:47` | unsupported; see capability/UI policy above |
| `onboarding.mute` | `onboarding/intro.rs:194` | unsupported; see capability/UI policy above |
| `onboarding.reduceMotion` | `onboarding/mod.rs:281` | unsupported; see capability/UI policy above |
| `onboarding.system` | `onboarding/steps.rs:166`, `onboarding/steps.rs:50` | unsupported; see capability/UI policy above |
| `pages.dateText` | `library/sections.rs:35` | unsupported; see capability/UI policy above |
| `pinnedTile.render` | `sidebar/tiles.rs:71` | unsupported; see capability/UI policy above |
| `plugins.exit` | `plugins/mod.rs:300` | event adapter missing; no event delivered |
| `plugins.message` | `plugins/mod.rs:312` | event adapter missing; no event delivered |
| `plugins.post` | `plugins/mod.rs:109` | unsupported; see capability/UI policy above |
| `plugins.start` | `plugins/mod.rs:184` | unsupported; see capability/UI policy above |
| `plugins.stop` | `plugins/mod.rs:140` | unsupported; see capability/UI policy above |
| `profiles.deleteData` | `profile_cleanup.rs:48` | BayCEF.deleteProfileData, wired |
| `settings.blockerChanged` | `settings/mod.rs:227` | event adapter missing; no event delivered |
| `settings.colorsChanged` | `settings/mod.rs:229` | event adapter missing; no event delivered |
| `settings.focusRing` | `settings/focus_ring.rs:32` | unsupported; see capability/UI policy above |
| `settings.grouped` | `settings/mod.rs:261` | unsupported; see capability/UI policy above |
| `settings.icon` | `settings/panes/engine_icons.rs:68` | unsupported; see capability/UI policy above |
| `settings.watch` | `settings/mod.rs:234` | unsupported; see capability/UI policy above |
| `sharing.file` | `sharing/sheet.rs:10` | unsupported; see capability/UI policy above |
| `sharing.folder` | `sharing/sheet.rs:18` | unsupported; see capability/UI policy above |
| `sharing.folderChanged` | `sharing/folders.rs:75` | BaySharedFolders.onChange, wired session event |
| `sharing.openText` | `boosts.rs:341` | BayShell.openTextFile, extract |
| `sharing.saveText` | `boosts.rs:311`, `library/mod.rs:781` | BayShell.saveTextFile, extract |
| `sharing.watch` | `sharing/folders.rs:103` | BaySharedFolders.watch, wired |
| `switcher.capture` | `tab_switcher.rs:19` | unsupported; see capability/UI policy above |
| `switcher.fixture` | `overlay_probe.rs:73` | unsupported; see capability/UI policy above |
| `sync.readPasswords` | `sync/mod.rs:124` | BaySync.readPasswords, extract |
| `syncKit.pdf` | `sync/kit.rs:63` | unsupported; see capability/UI policy above |
| `syncKit.preview` | `sync/kit.rs:73` | unsupported; see capability/UI policy above |
| `telemetry.id` | `telemetry.rs:38` | unsupported; see capability/UI policy above |
| `telemetry.info` | `telemetry.rs:104` | unsupported; see capability/UI policy above |
| `tidyNames.available` | `app.rs:1993` | unsupported; see capability/UI policy above |
| `tidyNames.suggest` | `tidy/downloads.rs:68` | unsupported; see capability/UI policy above |
| `tidyTabs.group` | `tidy/mod.rs:85` | unsupported; see capability/UI policy above |
| `tidyTabs.status` | `tidy/mod.rs:52` | unsupported; see capability/UI policy above |
| `translate.available` | `translate/mod.rs:35` | unsupported; see capability/UI policy above |
| `translate.blocks` | `translate/mod.rs:358` | unsupported; see capability/UI policy above |
| `translate.detect` | `translate/mod.rs:108` | unsupported; see capability/UI policy above |
| `translate.languageName` | `translate/mod.rs:43` | unsupported; see capability/UI policy above |
| `translate.prepare` | `translate/mod.rs:511` | unsupported; see capability/UI policy above |
| `translate.status` | `translate/mod.rs:208` | unsupported; see capability/UI policy above |
| `translate.supportedLanguages` | `translate/view.rs:103` | unsupported; see capability/UI policy above |
| `translate.texts` | `translate/mod.rs:368` | unsupported; see capability/UI policy above |
| `translate.userLanguages` | `translate/mod.rs:50` | unsupported; see capability/UI policy above |
| `updater.action` | `updates.rs:107`, `updates.rs:53` | BayApp updater action then updaterState, extract |
| `updater.actions` | `updates.rs:111` | unsupported; see capability/UI policy above |
| `updater.changed` | `updates.rs:71` | BayApp.onUpdatePending, extract event |
| `updater.fixture` | `updates.rs:102` | unsupported; see capability/UI policy above |
| `updater.lastCheck` | `updates.rs:87` | unsupported; see capability/UI policy above |
| `updater.openUrls` | `updates.rs:60` | event adapter missing; no event delivered |
| `updater.start` | `updates.rs:75` | BayApp.updaterState, extract |
| `updater.state` | `updates.rs:42` | BayApp.updaterState, extract |
