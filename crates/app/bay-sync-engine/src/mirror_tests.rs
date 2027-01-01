use std::sync::atomic::{AtomicUsize, Ordering};

use bay_core::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse, Relay};
use bay_core::sync::stand_in::StandInRelay;
use bay_sync::SyncKeys;
use futures::executor::block_on;

use super::*;
use crate::vault::Vault;

#[test]
fn bulk_exclusions_keep_known_order_and_duplicates() {
    let known: Vec<_> = (0..64).rev().map(|n| format!("id-{}", n % 40)).collect();
    let ids: Vec<_> = (0..24).map(|n| format!("id-{}", n % 16)).collect();
    for n in [0, 1, 7, 8, 24] {
        let expected: Vec<_> = known
            .iter()
            .filter(|id| !ids[..n].contains(id))
            .cloned()
            .collect();
        assert_eq!(without(&known, &ids[..n]), expected);
    }
}

#[derive(Default)]
struct CountingRelay {
    inner: StandInRelay,
    gets: AtomicUsize,
    removes: AtomicUsize,
    puts: AtomicUsize,
}

#[async_trait::async_trait]
impl HttpClient for CountingRelay {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        if request.method == "GET" {
            self.gets.fetch_add(1, Ordering::Relaxed);
        }
        if request.method == "PUT" {
            assert!(request.body.as_ref().unwrap().len() <= 8 * 1024 * 1024);
            self.puts.fetch_add(1, Ordering::Relaxed);
        }
        if request.url.ends_with("/remove") {
            self.removes.fetch_add(1, Ordering::Relaxed);
        }
        self.inner.send(request).await
    }
}

fn mirror(
    folder: &std::path::Path,
    keys: Arc<SyncKeys>,
    relay: Arc<dyn HttpClient>,
) -> MirrorTransport {
    MirrorTransport {
        folder: FolderTransport(Vault::new(folder, keys.clone())),
        relay: RelayTransport::new(keys, Relay::new("https://relay.test", relay)),
        state: Arc::new(Mutex::new(MirrorIndex::default())),
    }
}

#[test]
fn one_version_get_covers_twenty_idle_spaces_but_never_hides_folder_or_remote_changes() {
    use bay_core::sync::hlc::Clock;
    use bay_core::sync::scope::{ScopeOptions, ScopeState, pull};
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let net = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), Arc::new(SyncKeys::new([17; 32])), net.clone());
        let log = r#"{"v":1,"kind":"log","device":"peer","seq":1,"at":1,"ops":[]}"#;
        let first = transport.write("app", log).await.unwrap();
        let mut states = vec![ScopeState::default(); 21];
        let mut clock = Clock::new("local", None, Box::new(|| 100));
        for n in 0..2 {
            net.gets.store(0, Ordering::Relaxed);
            let options = ScopeOptions {
                chain_state: transport.chain_state().await,
                ..Default::default()
            };
            for (i, state) in states.iter_mut().enumerate() {
                let scope = if i == 0 {
                    "app".to_string()
                } else {
                    format!("p:{i}")
                };
                pull(state, &transport, &scope, &mut clock, 100, &options)
                    .await
                    .unwrap();
            }
            assert_eq!(
                net.gets.load(Ordering::Relaxed),
                if n == 0 { 22 } else { 1 }
            );
        }
        transport.folder.remove("app", &[first]).await.unwrap();
        let local = transport.folder.write("app", log).await.unwrap();
        let options = ScopeOptions {
            chain_state: transport.chain_state().await,
            ..Default::default()
        };
        pull(&mut states[0], &transport, "app", &mut clock, 100, &options)
            .await
            .unwrap();
        assert_eq!(
            transport.relay.read("app", &[]).await.unwrap().present,
            [local]
        );
        let remote = transport.relay.write("p:1", log).await.unwrap();
        let options = ScopeOptions {
            chain_state: transport.chain_state().await,
            ..Default::default()
        };
        pull(&mut states[1], &transport, "p:1", &mut clock, 100, &options)
            .await
            .unwrap();
        assert!(states[1].files.contains_key(&remote));
        assert_eq!(
            transport.folder.read("p:1", &[]).await.unwrap().present,
            [remote]
        );
    });
}

#[test]
fn a_failed_folder_listing_does_not_delete_relay_files() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([11; 32]));
        let relay = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), keys.clone(), relay.clone());
        let id = transport.write("app", "keep me").await.unwrap();
        let scope = root
            .path()
            .join(&keys.chain_tag)
            .join(keys.scope_tag("app"));
        std::fs::rename(&scope, scope.with_extension("saved")).unwrap();
        std::fs::write(&scope, "not a directory").unwrap();

        assert!(matches!(
            transport.read("app", &[]).await,
            Err(TransportError::Folder(_))
        ));
        assert_eq!(relay.removes.load(Ordering::Relaxed), 0);
        assert_eq!(
            transport.relay.read("app", &[]).await.unwrap().files,
            vec![(id, "keep me".into())]
        );
    });
}

#[test]
fn a_pending_file_is_not_marked_as_mirrored_or_deleted_on_the_next_read() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([12; 32]));
        let relay = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), keys.clone(), relay.clone());
        let scope = root
            .path()
            .join(&keys.chain_tag)
            .join(keys.scope_tag("app"));
        std::fs::create_dir_all(&scope).unwrap();
        let id = SyncKeys::new_file_id();
        let placeholder = scope.join(format!(".{id}.nns.icloud"));
        std::fs::write(&placeholder, "").unwrap();

        for _ in 0..2 {
            let listing = transport.read("app", &[]).await.unwrap();
            assert_eq!(listing.pending, vec![id.clone()]);
            assert!(placeholder.exists());
            assert!(transport.state.lock().unwrap().both["app"].is_empty());
        }
        assert_eq!(relay.removes.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn a_damaged_file_stays_on_its_original_side_until_it_can_be_copied() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([13; 32]));
        let relay = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), keys.clone(), relay.clone());
        let scope = root
            .path()
            .join(&keys.chain_tag)
            .join(keys.scope_tag("app"));
        std::fs::create_dir_all(&scope).unwrap();
        let id = SyncKeys::new_file_id();
        let file = scope.join(format!("{id}.nns"));
        std::fs::write(&file, "damaged").unwrap();

        for _ in 0..2 {
            let listing = transport.read("app", &[]).await.unwrap();
            assert_eq!(listing.damaged.len(), 1);
            assert!(file.exists());
            assert!(transport.state.lock().unwrap().both["app"].is_empty());
        }
        assert_eq!(relay.removes.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn a_disconnected_chain_does_not_delete_the_relays_copy() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([14; 32]));
        let relay = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), keys.clone(), relay.clone());
        let id = transport.write("app", "keep me").await.unwrap();
        let chain = root.path().join(&keys.chain_tag);
        std::fs::rename(&chain, chain.with_extension("disconnected")).unwrap();

        assert!(matches!(
            transport.read("app", &[]).await,
            Err(TransportError::Folder(_))
        ));
        assert_eq!(relay.removes.load(Ordering::Relaxed), 0);
        assert_eq!(
            transport.relay.read("app", &[]).await.unwrap().files,
            vec![(id, "keep me".into())]
        );
    });
}

#[cfg(unix)]
#[test]
fn a_failed_folder_removal_keeps_mirror_state_until_it_can_be_retried() {
    use std::os::unix::fs::PermissionsExt;

    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([15; 32]));
        let relay = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), keys.clone(), relay);
        let id = transport.write("app", "compact me").await.unwrap();
        transport
            .relay
            .remove("app", std::slice::from_ref(&id))
            .await
            .unwrap();
        let scope = root
            .path()
            .join(&keys.chain_tag)
            .join(keys.scope_tag("app"));
        std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = transport.read("app", &[]).await;
        std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(matches!(result, Err(TransportError::Folder(_))));
        assert_eq!(
            transport.state.lock().unwrap().both["app"],
            vec![id.clone()]
        );
        assert!(scope.join(format!("{id}.nns")).exists());
        assert!(
            transport
                .relay
                .read("app", &[])
                .await
                .unwrap()
                .present
                .is_empty()
        );
        assert!(transport.read("app", &[]).await.unwrap().present.is_empty());
        assert!(
            transport
                .relay
                .read("app", &[])
                .await
                .unwrap()
                .present
                .is_empty()
        );
    });
}

#[test]
fn seeded_mirror_deletions_propagate_and_unseen_files_copy_in_both_directions() {
    const SEED: u64 = 0xa122_2026_1208;
    let mut state = SEED;
    for case in 0..8 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        block_on(async {
            let root = tempfile::tempdir().unwrap();
            let keys = Arc::new(SyncKeys::new(std::array::from_fn(|i| {
                state.rotate_left(i as u32) as u8
            })));
            let transport = mirror(root.path(), keys, Arc::new(CountingRelay::default()));
            let payload = format!("payload-{state:x}");
            let removed = transport.write("app", &payload).await.unwrap();
            if case % 2 == 0 {
                transport
                    .folder
                    .remove("app", std::slice::from_ref(&removed))
                    .await
                    .unwrap();
            } else {
                transport
                    .relay
                    .remove("app", std::slice::from_ref(&removed))
                    .await
                    .unwrap();
            }
            let local = transport
                .folder
                .write("app", &format!("local-{payload}"))
                .await
                .unwrap();
            let remote = transport
                .relay
                .write("app", &format!("remote-{payload}"))
                .await
                .unwrap();
            for sweep in 0..2 {
                // Known one-sided files must still be copied when their first listing omits payloads.
                let known = if sweep == 0 {
                    vec![local.clone(), remote.clone()]
                } else {
                    Vec::new()
                };
                let listing = transport.read("app", &known).await.unwrap();
                let actual: HashSet<_> = listing.present.iter().cloned().collect();
                let expected: HashSet<_> = [local.clone(), remote.clone()].into_iter().collect();
                assert_eq!(actual, expected, "seed={SEED:#x} case={case} sweep={sweep}");
                assert!(
                    !listing.files.iter().any(|(id, _)| id == &removed),
                    "seed={SEED:#x} case={case} sweep={sweep}"
                );
                for side in [
                    transport.folder.read("app", &[]).await.unwrap(),
                    transport.relay.read("app", &[]).await.unwrap(),
                ] {
                    assert_eq!(
                        side.present.into_iter().collect::<HashSet<_>>(),
                        expected,
                        "seed={SEED:#x} case={case} sweep={sweep}"
                    );
                }
            }
        });
    }
}

mod network_helpers {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use bay_core::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse};
    use bay_core::sync::stand_in::StandInRelay;
    use futures::channel::oneshot;

    struct TimerEntry {
        at: Instant,
        seq: u64,
        tx: oneshot::Sender<()>,
    }

    impl PartialEq for TimerEntry {
        fn eq(&self, other: &Self) -> bool {
            self.at == other.at && self.seq == other.seq
        }
    }
    impl Eq for TimerEntry {}
    impl PartialOrd for TimerEntry {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }
    impl Ord for TimerEntry {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            self.at
                .cmp(&other.at)
                .then_with(|| self.seq.cmp(&other.seq))
        }
    }

    struct TimerWheel {
        state: Mutex<(BinaryHeap<Reverse<TimerEntry>>, u64)>,
        cv: Condvar,
    }

    fn sleep_async(duration: Duration) -> oneshot::Receiver<()> {
        static WHEEL: OnceLock<Arc<TimerWheel>> = OnceLock::new();
        let wheel = WHEEL.get_or_init(|| {
            let w = Arc::new(TimerWheel {
                state: Mutex::new((BinaryHeap::new(), 0)),
                cv: Condvar::new(),
            });
            let bg = Arc::clone(&w);
            std::thread::spawn(move || {
                let mut guard = bg.state.lock().unwrap();
                loop {
                    while let Some(Reverse(top)) = guard.0.peek() {
                        let now = Instant::now();
                        if top.at <= now {
                            let Reverse(entry) = guard.0.pop().unwrap();
                            let _ = entry.tx.send(());
                        } else {
                            let wait = top.at - now;
                            let (g, _) = bg.cv.wait_timeout(guard, wait).unwrap();
                            guard = g;
                            break;
                        }
                    }
                    if guard.0.is_empty() {
                        guard = bg.cv.wait(guard).unwrap();
                    }
                }
            });
            w
        });
        let (tx, rx) = oneshot::channel();
        let mut guard = wheel.state.lock().unwrap();
        guard.1 += 1;
        let seq = guard.1;
        guard.0.push(Reverse(TimerEntry {
            at: Instant::now() + duration,
            seq,
            tx,
        }));
        wheel.cv.notify_one();
        rx
    }

    pub struct InstrumentedRelay {
        pub inner: StandInRelay,
        pub rtt: Duration,
        pub puts: AtomicUsize,
        pub read_file_count: AtomicUsize,
        pub in_flight: AtomicUsize,
        pub max_in_flight: AtomicUsize,
        pub fail_put_at: AtomicUsize,
        pub dropped: AtomicBool,
    }

    impl InstrumentedRelay {
        pub fn new(rtt: Duration) -> Self {
            Self {
                inner: StandInRelay::default(),
                rtt,
                puts: AtomicUsize::new(0),
                read_file_count: AtomicUsize::new(0),
                in_flight: AtomicUsize::new(0),
                max_in_flight: AtomicUsize::new(0),
                fail_put_at: AtomicUsize::new(0),
                dropped: AtomicBool::new(false),
            }
        }
    }

    #[async_trait::async_trait]
    impl HttpClient for InstrumentedRelay {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
            if !self.rtt.is_zero() {
                let _ = sleep_async(self.rtt).await;
            }
            let is_put = request.method == "PUT" && request.url.contains("/files/");
            if is_put {
                let n = self.puts.fetch_add(1, Ordering::SeqCst) + 1;
                let fail_at = self.fail_put_at.load(Ordering::SeqCst);
                if self.dropped.load(Ordering::SeqCst) || (fail_at > 0 && n >= fail_at) {
                    self.dropped.store(true, Ordering::SeqCst);
                    self.in_flight.fetch_sub(1, Ordering::SeqCst);
                    return Err(HttpError::Offline {
                        reason: "simulated connection drop".into(),
                    });
                }
            }
            if request.method == "POST"
                && request.url.ends_with("/read")
                && let Some(body) = request.body.as_deref()
                && let Ok(val) = serde_json::from_slice::<serde_json::Value>(body)
                && let Some(arr) = val["ids"].as_array()
            {
                self.read_file_count.fetch_add(arr.len(), Ordering::SeqCst);
            }
            let res = self.inner.send(request).await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            res
        }
    }
}

#[test]
fn slow_network_100_file_mirror_catchup_pipelines_uploads() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([21; 32]));
        let relay = Arc::new(network_helpers::InstrumentedRelay::new(
            Duration::from_millis(100),
        ));
        let transport = mirror(root.path(), keys, relay.clone());
        let mut expected = HashMap::with_capacity(100);
        for i in 0..100 {
            let payload = format!(r#"{{"v":1,"op":{i},"payload":"data"}}"#);
            let id = transport.folder.write("app", &payload).await.unwrap();
            expected.insert(id, payload);
        }

        let listing = transport.read("app", &[]).await.unwrap();
        assert_eq!(listing.present.len(), 100);
        assert_eq!(relay.puts.load(Ordering::SeqCst), 100);
        assert!(
            relay.max_in_flight.load(Ordering::SeqCst) >= 8,
            "expected pipelined folder->relay uploads, saw max_in_flight={}",
            relay.max_in_flight.load(Ordering::SeqCst)
        );

        let on_relay = transport.relay.read("app", &[]).await.unwrap();
        let actual: HashMap<String, String> = on_relay.files.into_iter().collect();
        assert_eq!(actual, expected);
        assert_eq!(transport.state.lock().unwrap().both["app"].len(), 100);
    });
}

#[test]
fn dropped_connection_mid_batch_preserves_progress_and_converges() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    block_on(async {
        // Retry after a dropped upload, with and without compaction by another device.
        for (seed, removed) in [(22, 0), (24, 10)] {
            let root = tempfile::tempdir().unwrap();
            let keys = Arc::new(SyncKeys::new([seed; 32]));
            let relay = Arc::new(network_helpers::InstrumentedRelay::new(Duration::ZERO));
            relay.fail_put_at.store(50, Ordering::SeqCst);
            let transport = mirror(root.path(), keys, relay.clone());
            for i in 0..100 {
                transport
                    .folder
                    .write("app", &format!(r#"{{"v":1,"op":{i}}}"#))
                    .await
                    .unwrap();
            }

            assert!(matches!(
                transport.read("app", &[]).await,
                Err(TransportError::Relay(_))
            ));
            assert_eq!(transport.state.lock().unwrap().both["app"].len(), 49);

            if removed != 0 {
                let on_relay_before_retry = transport.relay.read("app", &[]).await.unwrap().present;
                assert_eq!(on_relay_before_retry.len(), 49);
                let compacted: Vec<String> = on_relay_before_retry
                    .iter()
                    .take(removed)
                    .cloned()
                    .collect();
                transport.relay.remove("app", &compacted).await.unwrap();
            }

            relay.fail_put_at.store(0, Ordering::SeqCst);
            relay.dropped.store(false, Ordering::SeqCst);
            relay.puts.store(0, Ordering::SeqCst);
            relay.read_file_count.store(0, Ordering::SeqCst);

            let listing = transport.read("app", &[]).await.unwrap();
            assert_eq!(relay.puts.load(Ordering::SeqCst), 51);
            assert_eq!(relay.read_file_count.load(Ordering::SeqCst), 0);
            let expected = 100 - removed;
            assert_eq!(listing.present.len(), expected);
            assert_eq!(
                transport
                    .folder
                    .read("app", &[])
                    .await
                    .unwrap()
                    .present
                    .len(),
                expected
            );
            assert_eq!(
                transport
                    .relay
                    .read("app", &[])
                    .await
                    .unwrap()
                    .present
                    .len(),
                expected
            );
            assert_eq!(transport.state.lock().unwrap().both["app"].len(), expected);
        }
    });
}

#[test]
fn huge_uncompacted_scope_2000_files_reads_and_mirrors_cleanly() {
    use std::time::Duration;

    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new([23; 32]));
        let relay = Arc::new(network_helpers::InstrumentedRelay::new(Duration::ZERO));
        let transport = mirror(root.path(), keys, relay);
        let mut ids = Vec::with_capacity(2_000);
        for i in 0..2_000 {
            let id = transport
                .folder
                .write("app", &format!(r#"{{"i":{i}}}"#))
                .await
                .unwrap();
            ids.push(id);
        }
        for id in ids.iter().take(1_900) {
            transport
                .relay
                .write_as("app", id, r#"{"i":0}"#)
                .await
                .unwrap();
        }
        *transport
            .state
            .lock()
            .unwrap()
            .both
            .entry("app".into())
            .or_default() = ids[..1_900].to_vec();

        let vault_listing = transport.folder.0.read("app", &ids).unwrap();
        assert_eq!(vault_listing.present.len(), 2_000);
        assert!(vault_listing.files.is_empty());

        let mirrored = transport.read("app", &ids).await.unwrap();
        assert_eq!(mirrored.present.len(), 2_000);
        assert!(mirrored.files.is_empty());
        assert_eq!(
            transport
                .relay
                .read("app", &[])
                .await
                .unwrap()
                .present
                .len(),
            2_000
        );
        assert_eq!(transport.state.lock().unwrap().both["app"].len(), 2_000);
    });
}

#[test]
fn an_old_folder_snapshot_with_unique_records_survives_upgrade_and_reaches_a_new_peer() {
    use bay_core::sync::hlc::Clock;
    use bay_core::sync::scope::{ScopeOptions, ScopeState, SyncRecord, compact, pull, sync_scope};

    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let relay = Arc::new(CountingRelay::default());
        let transport = mirror(
            root.path(),
            Arc::new(SyncKeys::new([41; 32])),
            relay.clone(),
        );
        let options = ScopeOptions::default();
        let mut writer = ScopeState::default();
        writer.vv.insert("old".into(), 1);
        for i in 0..2 {
            writer.records.insert(
                format!("k:{i}"),
                SyncRecord {
                    h: format!("000000001.000{i}.old"),
                    v: Some(serde_json::json!("x".repeat(4 * 1024 * 1024))),
                    o: ("old".into(), 1),
                },
            );
        }
        // Folder-only compaction has no limit. Its old logs may already be gone.
        assert!(
            compact(
                &mut writer,
                &transport.folder,
                "s",
                "old",
                1,
                &options,
                true
            )
            .await
            .unwrap()
        );
        let original = writer.files.keys().next().unwrap().clone();
        let mut clock = Clock::new("old", None, Box::new(|| 10_000_000));
        for _ in 0..3 {
            sync_scope(
                "s",
                &mut writer,
                &transport,
                &mut [],
                &mut clock,
                "old",
                &options,
            )
            .await
            .unwrap();
        }
        assert_eq!(relay.puts.load(Ordering::Relaxed), 2);
        assert!(
            transport
                .folder
                .read("s", &[])
                .await
                .unwrap()
                .present
                .contains(&original)
        );
        assert!(!transport.can_verify("s", &original));
        let mut fresh = ScopeState::default();
        pull(
            &mut fresh,
            &transport.relay,
            "s",
            &mut clock,
            10_000_000,
            &options,
        )
        .await
        .unwrap();
        assert_eq!(fresh.records, writer.records);
        assert!(fresh.vv.is_empty(), "neither part alone covers the batch");
    });
}

#[test]
fn a_redundant_oversized_snapshot_is_removed_only_after_its_log_is_mirrored() {
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let net = Arc::new(CountingRelay::default());
        let transport = mirror(root.path(), Arc::new(SyncKeys::new([43; 32])), net.clone());
        let log =
            r#"{"v":1,"kind":"log","device":"a","seq":1,"at":1,"ops":[{"k":"x","h":"1","v":42}]}"#;
        let snapshot = r#"{"v":1,"kind":"snapshot","device":"a","at":2,"vv":{"a":1},"seen":{},"records":{"x":{"h":"1","v":42,"o":["a",1]}}}"#.to_owned() + &" ".repeat(8 * 1024 * 1024);
        let id = transport.folder.write("s", log).await.unwrap();
        let old = transport.folder.write("s", &snapshot).await.unwrap();
        *net.inner.offline.lock().unwrap() = true;
        assert!(transport.read("s", &[]).await.is_err());
        assert_eq!(
            transport.folder.read("s", &[]).await.unwrap().present.len(),
            2
        );
        *net.inner.offline.lock().unwrap() = false;
        let listing = transport.read("s", &[old]).await.unwrap();
        assert_eq!(listing.present, std::slice::from_ref(&id));
        assert_eq!(
            transport.folder.read("s", &[]).await.unwrap().present,
            std::slice::from_ref(&id)
        );
        assert_eq!(transport.relay.read("s", &[]).await.unwrap().present, [id]);
        assert_eq!(net.puts.load(Ordering::Relaxed), 1);
    });
}

#[test]
fn file_refusals_do_not_hide_pulls_or_authorize_pruning_but_transient_errors_retry() {
    use bay_core::sync::hlc::Clock;
    use bay_core::sync::http::RelayError;
    use bay_core::sync::scope::{LogFile, LogKind, ScopeOptions, ScopeState, compact, sync_scope};

    struct Refusing {
        inner: StandInRelay,
        status: AtomicUsize,
        puts: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl HttpClient for Refusing {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            if request.method == "PUT" {
                self.puts.fetch_add(1, Ordering::Relaxed);
                match self.status.load(Ordering::Relaxed) {
                    0 => {
                        return Err(HttpError::Offline {
                            reason: "timeout".into(),
                        });
                    }
                    413 => return Ok(HttpResponse::new(413, br#"{"error":"too-big"}"#.to_vec())),
                    507 => return Ok(HttpResponse::new(413, br#"{"error":"full"}"#.to_vec())),
                    500 => return Ok(HttpResponse::new(500, vec![])),
                    _ => {}
                }
            }
            self.inner.send(request).await
        }
    }
    block_on(async {
        let root = tempfile::tempdir().unwrap();
        let net = Arc::new(Refusing {
            inner: StandInRelay::default(),
            status: 200.into(),
            puts: 0.into(),
        });
        let transport = mirror(root.path(), Arc::new(SyncKeys::new([42; 32])), net.clone());
        let log = |seq| {
            serde_json::to_string(&LogFile {
                v: 1,
                kind: LogKind::Log,
                device: "old".into(),
                seq,
                at: 1,
                ops: vec![],
            })
            .unwrap()
        };
        let id = transport.write("s", &log(1)).await.unwrap();
        let mut state = ScopeState::default();
        let mut clock = Clock::new("old", None, Box::new(|| 10_000_000));
        let options = ScopeOptions {
            prune_grace: 0,
            compact_after_files: 0,
            ..Default::default()
        };
        // An earlier client wrote a valid snapshot in the folder before the relay refused it.
        bay_core::sync::scope::pull(&mut state, &transport, "s", &mut clock, 1, &options)
            .await
            .unwrap();
        let mut old_options = options.clone();
        old_options.prune_grace = 86_400_000;
        compact(
            &mut state,
            &transport.folder,
            "s",
            "old",
            2,
            &old_options,
            true,
        )
        .await
        .unwrap();
        transport.relay.write("s", &log(2)).await.unwrap();
        net.status.store(413, Ordering::Relaxed);
        let before = net.puts.load(Ordering::Relaxed);
        for _ in 0..3 {
            sync_scope(
                "s",
                &mut state,
                &transport,
                &mut [],
                &mut clock,
                "old",
                &options,
            )
            .await
            .unwrap();
        }
        assert_eq!(state.vv["old"], 2);
        assert!(state.files.contains_key(&id));
        assert_eq!(
            net.puts.load(Ordering::Relaxed) - before,
            2,
            "one old and one new snapshot"
        );
        assert_eq!(state.snapshot_deferred_at, Some(10_000_000));
        assert_eq!(state.snapshot_at, 2);
        assert_eq!(
            transport.folder.read("s", &[]).await.unwrap().present.len(),
            3
        );
        transport.folder.write("s", &log(3)).await.unwrap();
        for (status, expected) in [(500, 500), (0, 0), (507, 413)] {
            net.status.store(status, Ordering::Relaxed);
            let Err(TransportError::Relay(error)) = transport.read("s", &[]).await else {
                panic!("expected {status}")
            };
            assert_eq!(error.status(), expected);
            if expected == 0 {
                assert_eq!(error, RelayError::Offline);
            }
        }
        net.status.store(200, Ordering::Relaxed);
        transport.read("s", &[]).await.unwrap();
        assert!(
            transport
                .relay
                .read("s", &[])
                .await
                .unwrap()
                .files
                .iter()
                .any(|(_, payload)| *payload == log(3))
        );
        // Restart, then retry once the cooldown has elapsed. Until then even
        // a healthy relay must not cause repeated snapshot writes.
        let mut restored = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        let retry = 10_000_000 + 86_400_000;
        assert!(
            !compact(
                &mut restored,
                &transport,
                "s",
                "old",
                retry - 1,
                &options,
                false
            )
            .await
            .unwrap()
        );
        assert!(
            compact(
                &mut restored,
                &transport,
                "s",
                "old",
                retry,
                &options,
                false
            )
            .await
            .unwrap()
        );
        assert_eq!(restored.snapshot_at, retry);
        assert_eq!(restored.snapshot_deferred_at, None);
    });
}
