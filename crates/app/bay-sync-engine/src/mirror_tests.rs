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
    removes: AtomicUsize,
}

#[async_trait::async_trait]
impl HttpClient for CountingRelay {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        if request.url.ends_with("/remove") {
            self.removes.fetch_add(1, Ordering::Relaxed);
        }
        self.inner.send(request).await
    }
}

fn mirror(
    folder: &std::path::Path,
    keys: Arc<SyncKeys>,
    relay: Arc<CountingRelay>,
) -> MirrorTransport {
    MirrorTransport {
        folder: FolderTransport(Vault::new(folder, keys.clone())),
        relay: RelayTransport::new(keys, Relay::new("https://relay.test", relay)),
        state: Arc::new(Mutex::new(MirrorState::default())),
    }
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
            assert!(transport.state.lock().unwrap()["app"].is_empty());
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
            assert!(transport.state.lock().unwrap()["app"].is_empty());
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
        assert_eq!(transport.state.lock().unwrap()["app"], vec![id.clone()]);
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
        let transport = MirrorTransport {
            folder: FolderTransport(Vault::new(root.path(), keys.clone())),
            relay: RelayTransport::new(keys, Relay::new("https://relay.test", relay.clone())),
            state: Arc::new(Mutex::new(MirrorState::default())),
        };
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
        assert_eq!(transport.state.lock().unwrap()["app"].len(), 100);
    });
}

#[test]
fn dropped_connection_mid_batch_preserves_progress_and_converges() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    block_on(async {
        // Case A: pure transient drop at PUT #50/100; retry uploads only the remaining 51 files.
        {
            let root = tempfile::tempdir().unwrap();
            let keys = Arc::new(SyncKeys::new([22; 32]));
            let relay = Arc::new(network_helpers::InstrumentedRelay::new(Duration::ZERO));
            relay.fail_put_at.store(50, Ordering::SeqCst);
            let transport = MirrorTransport {
                folder: FolderTransport(Vault::new(root.path(), keys.clone())),
                relay: RelayTransport::new(keys, Relay::new("https://relay.test", relay.clone())),
                state: Arc::new(Mutex::new(MirrorState::default())),
            };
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
            assert_eq!(transport.state.lock().unwrap()["app"].len(), 49);

            relay.fail_put_at.store(0, Ordering::SeqCst);
            relay.dropped.store(false, Ordering::SeqCst);
            relay.puts.store(0, Ordering::SeqCst);
            relay.read_file_count.store(0, Ordering::SeqCst);

            let listing = transport.read("app", &[]).await.unwrap();
            assert_eq!(relay.puts.load(Ordering::SeqCst), 51);
            assert_eq!(relay.read_file_count.load(Ordering::SeqCst), 0);
            assert_eq!(listing.present.len(), 100);
            assert_eq!(
                transport
                    .relay
                    .read("app", &[])
                    .await
                    .unwrap()
                    .present
                    .len(),
                100
            );
            assert_eq!(transport.state.lock().unwrap()["app"].len(), 100);
        }

        // Case B: drop at PUT #50/100 + another device compacts 10 already-uploaded files before retry.
        // Because the 49 completed files were recorded in `state` immediately, compaction propagates
        // instead of resurrecting and re-uploading deleted files.
        {
            let root = tempfile::tempdir().unwrap();
            let keys = Arc::new(SyncKeys::new([24; 32]));
            let relay = Arc::new(network_helpers::InstrumentedRelay::new(Duration::ZERO));
            relay.fail_put_at.store(50, Ordering::SeqCst);
            let transport = MirrorTransport {
                folder: FolderTransport(Vault::new(root.path(), keys.clone())),
                relay: RelayTransport::new(keys, Relay::new("https://relay.test", relay.clone())),
                state: Arc::new(Mutex::new(MirrorState::default())),
            };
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
            assert_eq!(transport.state.lock().unwrap()["app"].len(), 49);

            let on_relay_before_retry = transport.relay.read("app", &[]).await.unwrap().present;
            assert_eq!(on_relay_before_retry.len(), 49);
            let compacted: Vec<String> = on_relay_before_retry.iter().take(10).cloned().collect();
            transport.relay.remove("app", &compacted).await.unwrap();

            relay.fail_put_at.store(0, Ordering::SeqCst);
            relay.dropped.store(false, Ordering::SeqCst);
            relay.puts.store(0, Ordering::SeqCst);
            relay.read_file_count.store(0, Ordering::SeqCst);

            let listing = transport.read("app", &[]).await.unwrap();
            assert_eq!(relay.puts.load(Ordering::SeqCst), 51);
            assert_eq!(relay.read_file_count.load(Ordering::SeqCst), 0);
            assert_eq!(listing.present.len(), 90);
            assert_eq!(
                transport
                    .folder
                    .read("app", &[])
                    .await
                    .unwrap()
                    .present
                    .len(),
                90
            );
            assert_eq!(
                transport
                    .relay
                    .read("app", &[])
                    .await
                    .unwrap()
                    .present
                    .len(),
                90
            );
            assert_eq!(transport.state.lock().unwrap()["app"].len(), 90);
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
        let transport = MirrorTransport {
            folder: FolderTransport(Vault::new(root.path(), keys.clone())),
            relay: RelayTransport::new(keys, Relay::new("https://relay.test", relay)),
            state: Arc::new(Mutex::new(MirrorState::default())),
        };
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
        assert_eq!(transport.state.lock().unwrap()["app"].len(), 2_000);
    });
}
