//! Phone hosts supply diagnostic categories, timestamps and HTTP. Raw crash reports, exception
//! messages, stacks and MetricKit payloads never enter this API.
use crate::settings::SettingsPlatform;
use crate::sync::http::{HttpClient, HttpRequest};
use bay_telemetry::{
    Client, DAILY_DOC, MAX_DOC, QUEUE_DOC, STATE_DOC, daily::Daily, ids, keys, local,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// The host can only send a fixed action from a non-private context.
#[derive(Debug, Clone, Copy, uniffi::Enum, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserAction {
    PreferencesImported,
    PreferencesExported,
    FindCase,
    FindWord,
    FindBoth,
    FindDefault,
    ReadingResumed,
    OutlineJump,
    NetworkSignIn,
    RepairReload,
    RepairBlocker,
    RepairBoost,
    RepairPermissions,
    RepairDisplay,
    RepairClear,
    TranslationApplied,
    TranslationWeb,
    DownloadActive,
    DownloadOpen,
    DownloadAgain,
    DownloadCancel,
    SelectionOpen,
    SelectionPreview,
    EditUndone,
    PreviewOpened,
    PreviewPromoted,
    PreviewDismissed,
    PreviewBackground,
    CommandRun,
    SiteSearchUsed,
    RemoteTabOpened,
    RemoteTabSwitched,
    RemoteTabCopied,
    RemoteTabResumed,
    TabJump,
    RecentTabPicked,
    FolderPreview,
    DownloadCue,
    TabGroupEdit,
    TabPaired,
    TabBatchEdit,
    PinDrop,
    PinFolderMissing,
    PinHome,
    SpaceOverview,
    SpaceMove,
    SpaceRoute,
    SpaceExport,
    SpaceImport,
    PreviewParked,
    PreviewResumed,
    TabSleep,
    TabWake,
    TabKeepAwake,
    RendererRecovered,
    RendererStopped,
    BackgroundLoad,
    ScrollCorrected,
    MarkdownOpened,
    ElementHidden,
    ElementLayout,
    WallpaperColor,
    WallpaperGrain,
    AddressEdit,
    NewTabSearch,
    AddressDismissed,
    TabsLift,
    TabsTap,
    SearchPinOpened,
    SpaceTap,
    SpaceSwipe,
    SpaceHold,
    MenuMore,
    CardUndo,
    SettingsFound,
    DataCleared,
    StartRecent,
    EssentialAdded,
    ListUndo,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum PhoneFault {
    IosCrash,
    IosHang,
    AndroidUncaught,
    AndroidAnr,
    AndroidLowMemory,
    AndroidNativeCrash,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PhoneDiagnostic {
    pub fault: PhoneFault,
    /// For a delayed OS report, use the start of the entire diagnostic interval.
    pub since_ms: i64,
    pub at_ms: i64,
    pub duration_ms: Option<u64>,
}

fn random_id(ms: f64) -> String {
    let mut bytes = [0; 16];
    // The client rejects an invalid ID. A missing entropy source must not panic in a crash hook.
    if getrandom::fill(&mut bytes).is_err() {
        return String::new();
    }
    ids::uuid(ms, bytes)
}

struct State {
    client: Client,
    daily: Daily,
}

#[derive(uniffi::Object)]
pub struct PhoneTelemetry {
    dir: PathBuf,
    state: Mutex<State>,
    resource: Value,
    key: &'static str,
    production: bool,
}

fn read(path: &Path) -> Option<String> {
    if path.metadata().ok()?.len() > MAX_DOC as u64 {
        return None;
    }
    fs::read_to_string(path).ok()
}

/// The daily count's file; one that can't be read comes back empty, which means off.
fn read_daily(path: &Path) -> Option<String> {
    let missing = path
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    (!missing).then(|| read(path).unwrap_or_default())
}

fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let pending = path.with_extension("tmp");
    fs::write(&pending, text)?;
    fs::rename(pending, path)
}

impl PhoneTelemetry {
    pub(crate) fn sync_state_bytes(&self, bytes: u64, now_ms: i64) {
        let mut state = self.lock();
        if bytes > 0 && state.client.saved.sharing {
            let now = now_ms as f64;
            state.client.record(
                "usage_counts",
                json!({"sync_state_bytes": bytes}),
                random_id(now),
                now,
            );
        }
    }

    pub(crate) fn sync_records_skipped(&self, kind: &'static str, count: usize, now_ms: i64) {
        let mut state = self.lock();
        if count > 0 && state.client.saved.sharing {
            let now = now_ms as f64;
            state.client.record(
                "sync_records_skipped",
                json!({"kind":kind,"count":count}),
                random_id(now),
                now,
            );
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, client: &mut Client, now: f64) -> bool {
        let (choice, queue) = client.documents();
        let choice_path = self.dir.join(STATE_DOC);
        let saved = replace(&choice_path, &choice).is_ok();
        if !saved && !client.saved.sharing {
            // A failed atomic rename must not restore yesterday's opt-in at the next launch.
            let _ = fs::remove_file(choice_path);
        }
        if client.saved.sharing && saved {
            let _ = replace(&self.dir.join(QUEUE_DOC), &queue);
        } else if !client.saved.sharing {
            let _ = fs::remove_file(self.dir.join(QUEUE_DOC));
        }
        let _ = local::append(
            &self.dir.join("telemetry"),
            &ids::day(now),
            "",
            &client.take_local(),
            local::LIMIT,
        );
        saved
    }

    fn save_daily(&self, daily: &Daily) -> bool {
        let path = self.dir.join(DAILY_DOC);
        let text = daily.document();
        // A refusal that can't be renamed into place is written over the old file: a partial one means off.
        replace(&path, &text).is_ok() || (!daily.on() && fs::write(&path, &text).is_ok())
    }

    async fn post(&self, http: &dyn HttpClient, body: &Value) -> u16 {
        let mut request = HttpRequest::new("POST", "https://baybrowser.in/otel/v1/logs");
        request.follow_redirects = false;
        request.timeout_ms = Some(10_000);
        request.headers.insert("X-Bay-Key".into(), self.key.into());
        request
            .headers
            .insert("Content-Type".into(), "application/json".into());
        request.body = Some(body.to_string().into_bytes());
        http.send(request)
            .await
            .map_or(0, |response| response.status)
    }
}

#[uniffi::export]
impl PhoneTelemetry {
    #[uniffi::constructor]
    pub fn new(
        documents_dir: String,
        platform: SettingsPlatform,
        version: String,
        os_version: String,
        production: bool,
        now_ms: i64,
    ) -> Arc<Self> {
        let now = now_ms as f64;
        let dir = PathBuf::from(documents_dir);
        let mut client = Client::read(
            read(&dir.join(STATE_DOC)).as_deref(),
            read(&dir.join(QUEUE_DOC)).as_deref(),
        );
        let daily = Daily::read(
            read_daily(&dir.join(DAILY_DOC)).as_deref(),
            now,
            getrandom::u32().unwrap_or_default() % 300_000,
        );
        let (service, key, os) = match platform {
            SettingsPlatform::Ios => ("bay-ios", keys::IOS, "ios"),
            SettingsPlatform::Android => ("bay-android", keys::ANDROID, "android"),
        };
        let resource = json!({
            "service.name": service, "$app_version": version, "$os": os,
            "$os_version": os_version, "arch": "arm64", "channel": "stable",
            "$lib": "bay-telemetry", "$process_person_profile": false, "$geoip_disable": true,
            "$environment": if production { "production" } else { "dev" }
        });
        client.start_session(random_id(now), now);
        // A process reclaimed by the mobile OS has no reliable previous-session outcome.
        client.record(
            "app_launched",
            json!({"previous_session": "none"}),
            random_id(now),
            now,
        );
        let phone = Arc::new(Self {
            dir,
            state: Mutex::new(State { client, daily }),
            resource,
            key,
            production,
        });
        phone.save(&mut phone.lock().client, now);
        phone
    }

    pub fn sharing(&self) -> bool {
        self.lock().client.saved.sharing
    }

    pub fn set_sharing(&self, on: bool, now_ms: i64) -> bool {
        let mut state = self.lock();
        let client = &mut state.client;
        if on == client.saved.sharing {
            return on;
        }
        let now = now_ms as f64;
        client.set_sharing(on, random_id(now), now);
        client.saved.crash_cursor = now;
        if on {
            client.start_session(random_id(now), now);
            client.record(
                "sharing_turned_on",
                json!({"source":"settings"}),
                random_id(now),
                now,
            );
        }
        if !self.save(client, now) && on {
            client.set_sharing(false, String::new(), now);
        }
        client.saved.sharing
    }

    pub fn daily_count(&self) -> bool {
        self.lock().daily.on()
    }

    /// The daily count's own switch; whether it is on now. Off drops what waits and ignores a late answer.
    pub fn set_daily_count(&self, on: bool, now_ms: i64) -> bool {
        let mut state = self.lock();
        let now = now_ms as f64;
        state.daily.set_on(on, now);
        if !self.save_daily(&state.daily) && on {
            state.daily.set_on(false, now);
        }
        state.daily.on()
    }

    /// The OS can repeat an interval on every launch. Compare a whole batch with one cursor
    /// before advancing it so several crashes in a single MetricKit payload survive.
    pub fn diagnostics(&self, reports: Vec<PhoneDiagnostic>, now_ms: i64) {
        let mut state = self.lock();
        let client = &mut state.client;
        if !client.saved.sharing {
            return;
        }
        let cursor = client.saved.crash_cursor;
        let since = client.saved.decided_at.unwrap_or(cursor);
        for item in reports.into_iter().take(25) {
            if item.since_ms < since as i64
                || item.at_ms <= cursor as i64
                || item.at_ms < item.since_ms
                || item.at_ms > now_ms
            {
                continue;
            }
            let (event, reason) = match item.fault {
                PhoneFault::IosCrash => ("$exception", "ios_crash"),
                PhoneFault::IosHang => ("app_freeze", "ios_hang"),
                PhoneFault::AndroidUncaught => ("$exception", "android_uncaught"),
                PhoneFault::AndroidAnr => ("app_freeze", "android_anr"),
                PhoneFault::AndroidLowMemory => ("$exception", "android_low_memory"),
                PhoneFault::AndroidNativeCrash => ("$exception", "android_native_crash"),
            };
            let mut props = json!({"mobile_reason": reason});
            if event == "app_freeze"
                && let Some(ms) = item.duration_ms
            {
                props["freeze_ms"] = json!(ms.min(86_400_000));
            }
            let at = item.at_ms as f64;
            if client.record(event, props, random_id(at), at) {
                client.saved.crash_cursor = client.saved.crash_cursor.max(at);
            }
        }
        if cursor != client.saved.crash_cursor {
            self.save(client, now_ms as f64);
        }
    }

    pub fn browser_action(&self, action: BrowserAction, now_ms: i64) {
        let mut state = self.lock();
        if !state.client.saved.sharing {
            return;
        }
        let now = now_ms as f64;
        state.client.record(
            "browser_action",
            json!({"action": action}),
            random_id(now),
            now,
        );
    }

    /// Mobile hosts supply the clock. Only these fixed categories and the registry's
    /// allowed outcome values can enter the consented queue.
    pub fn record_feature_outcome(&self, event: &str, outcome: &str, now_ms: i64) {
        if !matches!(
            event,
            "widget_open_result"
                | "space_copy_result"
                | "translation_rule_result"
                | "highlight_jump_result"
                | "download_activity_result"
                | "lookup_intent_result"
                | "source_compare_result"
        ) {
            return;
        }
        let mut state = self.lock();
        if state.client.saved.sharing {
            let now = now_ms as f64;
            state
                .client
                .record(event, json!({"outcome": outcome}), random_id(now), now);
        }
    }

    /// Include zero so settled launches are counted too.
    pub fn icon_fill(&self, requests: u32, now_ms: i64) {
        let mut state = self.lock();
        if state.client.saved.sharing {
            let now = now_ms as f64;
            state.client.record(
                "mobile_icon_fill",
                json!({"requests": requests}),
                random_id(now),
                now,
            );
        }
    }

    /// Counts successful subscriptions without the feed or Space identity.
    pub fn feed_subscribed(&self, now_ms: i64) {
        let mut state = self.lock();
        if !state.client.saved.sharing {
            return;
        }
        let now = now_ms as f64;
        state.client.record(
            "usage_counts",
            json!({"feeds_subscribed": 1}),
            random_id(now),
            now,
        );
    }

    /// Count only normal tabs actually recovered by Undo. The host supplies no page data.
    pub fn tabs_reopened(&self, count: u32, now_ms: i64) {
        let mut state = self.lock();
        if count == 0 || !state.client.saved.sharing {
            return;
        }
        let now = now_ms as f64;
        state.client.record(
            "usage_counts",
            json!({"tabs_reopened": count}),
            random_id(now),
            now,
        );
    }

    /// Called on foreground entry and every half minute while active. Never hold the lock
    /// across HTTP. An opt-out may invalidate a delivery before its response comes back.
    pub async fn tick(&self, http: Arc<dyn HttpClient>, now_ms: i64) {
        if !self.production {
            return;
        }
        let now = now_ms as f64;
        let count = {
            let mut state = self.lock();
            let count = state.daily.prepare(now, random_id(now), &self.resource);
            if count.is_some() {
                self.save_daily(&state.daily);
            }
            count
        };
        if let Some((ticket, body)) = count {
            let status = self.post(http.as_ref(), &body).await;
            let mut state = self.lock();
            if state.daily.completed(ticket, status, now) {
                self.save_daily(&state.daily);
            }
        }
        let delivery = self.lock().client.prepare(now, &self.resource);
        if let Some(delivery) = delivery {
            let status = self.post(http.as_ref(), &delivery.body).await;
            let mut state = self.lock();
            state.client.completed(&delivery, status, now);
            self.save(&mut state.client, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::http::{HttpError, HttpResponse};

    const START: i64 = 1_790_000_000_000;

    #[derive(Default)]
    struct Sink(Mutex<Vec<HttpRequest>>);

    #[async_trait::async_trait]
    impl HttpClient for Sink {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            self.0.lock().unwrap().push(request);
            Ok(HttpResponse::new(200, vec![]))
        }
    }

    fn open(dir: &Path, platform: SettingsPlatform, production: bool) -> Arc<PhoneTelemetry> {
        PhoneTelemetry::new(
            dir.display().to_string(),
            platform,
            "1.2.3".into(),
            "23.4".into(),
            production,
            START,
        )
    }

    #[test]
    fn off_produces_only_an_anonymous_daily_count_and_debug_never_posts() {
        for (platform, service, key) in [
            (SettingsPlatform::Ios, "bay-ios", keys::IOS),
            (SettingsPlatform::Android, "bay-android", keys::ANDROID),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let sink = Arc::new(Sink::default());
            let debug = open(dir.path(), platform, false);
            pollster::block_on(debug.tick(sink.clone(), START + 60_000));
            assert!(sink.0.lock().unwrap().is_empty());
            drop(debug);

            let phone = open(dir.path(), platform, true);
            assert!(!phone.sharing());
            pollster::block_on(phone.tick(sink.clone(), START + 30_000));
            pollster::block_on(phone.tick(sink.clone(), START + 90_000));
            let requests = sink.0.lock().unwrap();
            assert_eq!(requests.len(), 1);
            let request = &requests[0];
            assert!(!request.follow_redirects);
            assert_eq!(request.headers["X-Bay-Key"], key);
            let body = std::str::from_utf8(request.body.as_ref().unwrap()).unwrap();
            assert!(body.contains("daily_active") && body.contains(service));
            assert!(
                !body.contains("distinct_id")
                    && !body.contains("$session_id")
                    && !body.contains("23.4")
            );
        }
    }

    // c995efdfc and 3b53c0d38: opt-in must deliver on the next due tick, but
    // neither a previous consent period nor the daily count grants permission.
    #[test]
    fn phone_delivery_obeys_both_switches_after_revocation() {
        for platform in [SettingsPlatform::Ios, SettingsPlatform::Android] {
            for mask in 0..8 {
                let daily = mask & 1 != 0;
                let sharing = mask & 2 != 0;
                let reopen = mask & 4 != 0;
                let dir = tempfile::tempdir().unwrap();
                let mut phone = open(dir.path(), platform, true);
                assert!(phone.set_sharing(true, START));
                phone.browser_action(BrowserAction::SelectionOpen, START + 1);
                assert_eq!(phone.set_daily_count(daily, START + 2), daily);
                assert!(!phone.set_sharing(false, START + 3));
                if reopen {
                    drop(phone);
                    phone = open(dir.path(), platform, true);
                }
                assert!(!phone.sharing());
                assert_eq!(phone.daily_count(), daily);
                phone.browser_action(BrowserAction::FindCase, START + 4);
                assert_eq!(phone.set_sharing(sharing, START + 5), sharing);
                phone.browser_action(BrowserAction::NetworkSignIn, START + 6);

                let sink = Arc::new(Sink::default());
                pollster::block_on(phone.tick(sink.clone(), START + 600_000));
                let requests = sink.0.lock().unwrap();
                assert_eq!(
                    requests.len(),
                    usize::from(daily) + usize::from(sharing),
                    "{platform:?} {mask}"
                );
                let mut sent_daily = false;
                let mut sent_action = false;
                for request in requests.iter() {
                    let body = std::str::from_utf8(request.body.as_ref().unwrap()).unwrap();
                    assert!(!body.contains("selection_open") && !body.contains("find_case"));
                    if body.contains("daily_active") {
                        assert!(!body.contains("distinct_id") && !body.contains("$session_id"));
                        assert!(
                            !body.contains("browser_action") && !body.contains("sharing_turned_on")
                        );
                        sent_daily = true;
                    } else {
                        assert!(
                            body.contains("sharing_turned_on") && body.contains("network_sign_in")
                        );
                        sent_action = true;
                    }
                }
                assert_eq!(
                    (sent_daily, sent_action),
                    (daily, sharing),
                    "{platform:?} {mask}"
                );
            }
        }
    }

    #[test]
    fn both_switches_off_send_nothing_and_a_reopened_app_stays_off() {
        let dir = tempfile::tempdir().unwrap();
        let sink = Arc::new(Sink::default());
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        assert!(phone.daily_count() && !phone.sharing());
        assert!(!phone.set_daily_count(false, START));
        pollster::block_on(phone.tick(sink.clone(), START + 60_000));
        drop(phone);
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        assert!(!phone.daily_count());
        pollster::block_on(phone.tick(sink.clone(), START + 2 * 86_400_000));
        assert!(sink.0.lock().unwrap().is_empty());

        assert!(phone.set_daily_count(true, START + 2 * 86_400_000));
        pollster::block_on(phone.tick(sink.clone(), START + 2 * 86_400_000 + 600_000));
        assert_eq!(sink.0.lock().unwrap().len(), 1);
        fs::write(dir.path().join(DAILY_DOC), "{").unwrap();
        assert!(!open(dir.path(), SettingsPlatform::Ios, true).daily_count());
    }

    #[test]
    fn phone_feature_outcomes_are_consent_gated_and_closed_to_arbitrary_text() {
        let dir = tempfile::tempdir().unwrap();
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        phone.record_feature_outcome("widget_open_result", "resumed", START + 1);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        let before = phone.lock().client.queued();
        phone.record_feature_outcome("widget_open_result", "not a category", START + 3);
        phone.record_feature_outcome("pin_shortcut_result", "focused", START + 4);
        assert_eq!(phone.lock().client.queued(), before);
        phone.record_feature_outcome("widget_open_result", "resumed", START + 5);
        assert_eq!(phone.lock().client.queued(), before + 1);
    }

    #[test]
    fn browser_actions_require_consent_and_use_the_registered_enum() {
        let dir = tempfile::tempdir().unwrap();
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        phone.browser_action(BrowserAction::SelectionOpen, START + 1);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        let before = phone.lock().client.queued();
        phone.browser_action(BrowserAction::SelectionOpen, START + 3);
        phone.browser_action(BrowserAction::NetworkSignIn, START + 3);
        assert_eq!(phone.lock().client.queued(), before + 2);
        phone.browser_action(BrowserAction::TranslationApplied, START + 3);
        phone.browser_action(BrowserAction::TranslationWeb, START + 3);
        assert_eq!(phone.lock().client.queued(), before + 4);
        assert!(!phone.set_sharing(false, START + 4));
        phone.browser_action(BrowserAction::RepairDisplay, START + 5);
        assert_eq!(phone.lock().client.queued(), 0);
    }

    #[test]
    fn the_phone_counts_are_registered() {
        let registered = &bay_telemetry::sanitize::REGISTRY["events"]["browser_action"]["fields"];
        let registered = registered["action"].as_array().unwrap();
        for action in [
            BrowserAction::AddressEdit,
            BrowserAction::NewTabSearch,
            BrowserAction::AddressDismissed,
            BrowserAction::TabsLift,
            BrowserAction::TabsTap,
            BrowserAction::SearchPinOpened,
            BrowserAction::SpaceTap,
            BrowserAction::SpaceSwipe,
            BrowserAction::SpaceHold,
            BrowserAction::MenuMore,
            BrowserAction::CardUndo,
            BrowserAction::SettingsFound,
            BrowserAction::DataCleared,
            BrowserAction::StartRecent,
            BrowserAction::EssentialAdded,
            BrowserAction::ListUndo,
        ] {
            let name = serde_json::to_value(action).unwrap();
            assert!(registered.contains(&name), "{name}");
        }
    }

    #[test]
    fn icon_request_counts_include_zero_only_with_consent() {
        let dir = tempfile::tempdir().unwrap();
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        phone.icon_fill(100, START + 1);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        let before = phone.lock().client.queued();
        phone.icon_fill(0, START + 3);
        assert_eq!(phone.lock().client.queued(), before + 1);
    }

    #[test]
    fn sync_writes_require_consent_and_nonzero_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        phone.sync_state_bytes(4096, START + 1);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        let before = phone.lock().client.queued();
        phone.sync_state_bytes(0, START + 3);
        phone.sync_state_bytes(4096, START + 4);
        assert_eq!(phone.lock().client.queued(), before + 1);
    }

    #[test]
    fn skipped_records_require_consent() {
        let dir = tempfile::tempdir().unwrap();
        let phone = open(dir.path(), SettingsPlatform::Android, true);
        phone.sync_records_skipped("history", 1, START + 1);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        let before = phone.lock().client.queued();
        phone.sync_records_skipped("bookmarks", 2, START + 3);
        assert_eq!(phone.lock().client.queued(), before + 1);
    }

    #[test]
    fn tab_undo_counts_only_successful_restores_with_consent() {
        let dir = tempfile::tempdir().unwrap();
        let phone = open(dir.path(), SettingsPlatform::Android, true);
        phone.tabs_reopened(2, START + 1);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        let before = phone.lock().client.queued();
        phone.tabs_reopened(0, START + 3);
        assert_eq!(phone.lock().client.queued(), before);
        phone.tabs_reopened(2, START + 4);
        assert_eq!(phone.lock().client.queued(), before + 1);
    }

    #[test]
    fn delayed_reports_respect_opt_in_and_deduplicate_without_reading_local_stacks() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("crash-reports.json"), "private stack").unwrap();
        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        let reports = vec![
            PhoneDiagnostic {
                fault: PhoneFault::IosCrash,
                since_ms: START,
                at_ms: START + 5,
                duration_ms: None,
            },
            PhoneDiagnostic {
                fault: PhoneFault::IosCrash,
                since_ms: START + 4,
                at_ms: START + 6,
                duration_ms: None,
            },
            PhoneDiagnostic {
                fault: PhoneFault::IosHang,
                since_ms: START + 4,
                at_ms: START + 6,
                duration_ms: Some(532),
            },
        ];
        phone.diagnostics(reports.clone(), START + 10);
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(phone.set_sharing(true, START + 2));
        phone.diagnostics(reports.clone(), START + 10);
        phone.diagnostics(reports.clone(), START + 10);
        assert_eq!(phone.lock().client.queued(), 3);
        drop(phone);

        let phone = open(dir.path(), SettingsPlatform::Ios, true);
        phone.diagnostics(reports, START + 10);
        assert_eq!(phone.lock().client.queued(), 4);
        let sink = Arc::new(Sink::default());
        pollster::block_on(phone.tick(sink.clone(), START + 60_000));
        let requests = sink.0.lock().unwrap();
        let body = std::str::from_utf8(requests.last().unwrap().body.as_ref().unwrap()).unwrap();
        assert!(body.contains("ios_hang") && body.contains("ios_crash") && body.contains("532"));
        assert!(!body.contains("private stack"));
        assert_eq!(phone.lock().client.queued(), 0);
        assert!(!phone.set_sharing(false, START + 61_000));
        assert!(!dir.path().join(QUEUE_DOC).exists());
        assert_eq!(
            read(&dir.path().join("crash-reports.json")).as_deref(),
            Some("private stack")
        );
    }
}
