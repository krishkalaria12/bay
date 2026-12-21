use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use bay_core::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse, Relay};
use bay_core::sync::stand_in::StandInRelay;
use bay_sync::SyncKeys;
use futures::executor::block_on;

use super::*;
use crate::vault::Vault;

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

struct Fixture {
    root: tempfile::TempDir,
    keys: Arc<SyncKeys>,
    relay: Arc<CountingRelay>,
    transport: MirrorTransport,
}

impl Fixture {
    fn new(key: [u8; 32]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new(key));
        let relay = Arc::new(CountingRelay::default());
        let transport = MirrorTransport {
            folder: FolderTransport(Vault::new(root.path(), keys.clone())),
            relay: RelayTransport::new(
                keys.clone(),
                Relay::new("https://relay.test", relay.clone()),
            ),
            state: Arc::new(Mutex::new(MirrorState::default())),
        };
        Self {
            root,
            keys,
            relay,
            transport,
        }
    }

    fn scope(&self) -> PathBuf {
        self.root
            .path()
            .join(&self.keys.chain_tag)
            .join(self.keys.scope_tag("app"))
    }
}

#[test]
fn a_failed_folder_listing_does_not_delete_relay_files() {
    block_on(async {
        let f = Fixture::new([11; 32]);
        let id = f.transport.write("app", "keep me").await.unwrap();
        let scope = f.scope();
        std::fs::rename(&scope, scope.with_extension("saved")).unwrap();
        std::fs::write(&scope, "not a directory").unwrap();

        assert!(matches!(
            f.transport.read("app", &[]).await,
            Err(TransportError::Folder(_))
        ));
        assert_eq!(f.relay.removes.load(Ordering::Relaxed), 0);
        assert_eq!(
            f.transport.relay.read("app", &[]).await.unwrap().files,
            vec![(id, "keep me".into())]
        );
    });
}

#[test]
fn a_pending_file_is_not_marked_as_mirrored_or_deleted_on_the_next_read() {
    block_on(async {
        let f = Fixture::new([12; 32]);
        let scope = f.scope();
        std::fs::create_dir_all(&scope).unwrap();
        let id = SyncKeys::new_file_id();
        let placeholder = scope.join(format!(".{id}.nns.icloud"));
        std::fs::write(&placeholder, "").unwrap();

        for _ in 0..2 {
            let listing = f.transport.read("app", &[]).await.unwrap();
            assert_eq!(listing.pending, vec![id.clone()]);
            assert!(placeholder.exists());
            assert!(f.transport.state.lock().unwrap()["app"].is_empty());
        }
        assert_eq!(f.relay.removes.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn a_damaged_file_stays_on_its_original_side_until_it_can_be_copied() {
    block_on(async {
        let f = Fixture::new([13; 32]);
        let scope = f.scope();
        std::fs::create_dir_all(&scope).unwrap();
        let id = SyncKeys::new_file_id();
        let file = scope.join(format!("{id}.nns"));
        std::fs::write(&file, "damaged").unwrap();

        for _ in 0..2 {
            let listing = f.transport.read("app", &[]).await.unwrap();
            assert_eq!(listing.damaged.len(), 1);
            assert!(file.exists());
            assert!(f.transport.state.lock().unwrap()["app"].is_empty());
        }
        assert_eq!(f.relay.removes.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn a_disconnected_chain_does_not_delete_the_relays_copy() {
    block_on(async {
        let f = Fixture::new([14; 32]);
        let id = f.transport.write("app", "keep me").await.unwrap();
        let chain = f.root.path().join(&f.keys.chain_tag);
        std::fs::rename(&chain, chain.with_extension("disconnected")).unwrap();

        assert!(matches!(
            f.transport.read("app", &[]).await,
            Err(TransportError::Folder(_))
        ));
        assert_eq!(f.relay.removes.load(Ordering::Relaxed), 0);
        assert_eq!(
            f.transport.relay.read("app", &[]).await.unwrap().files,
            vec![(id, "keep me".into())]
        );
    });
}

#[cfg(unix)]
#[test]
fn a_failed_folder_removal_keeps_mirror_state_until_it_can_be_retried() {
    use std::os::unix::fs::PermissionsExt;

    block_on(async {
        let f = Fixture::new([15; 32]);
        let id = f.transport.write("app", "compact me").await.unwrap();
        f.transport
            .relay
            .remove("app", std::slice::from_ref(&id))
            .await
            .unwrap();
        let scope = f.scope();
        std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o500)).unwrap();
        let result = f.transport.read("app", &[]).await;
        std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(matches!(result, Err(TransportError::Folder(_))));
        assert_eq!(f.transport.state.lock().unwrap()["app"], vec![id.clone()]);
        assert!(scope.join(format!("{id}.nns")).exists());
        assert!(
            f.transport
                .relay
                .read("app", &[])
                .await
                .unwrap()
                .present
                .is_empty()
        );
        assert!(
            f.transport
                .read("app", &[])
                .await
                .unwrap()
                .present
                .is_empty()
        );
        assert!(
            f.transport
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
            let f = Fixture::new(std::array::from_fn(|i| state.rotate_left(i as u32) as u8));
            let payload = format!("payload-{state:x}");
            let removed = f.transport.write("app", &payload).await.unwrap();
            if case % 2 == 0 {
                f.transport
                    .folder
                    .remove("app", std::slice::from_ref(&removed))
                    .await
                    .unwrap();
            } else {
                f.transport
                    .relay
                    .remove("app", std::slice::from_ref(&removed))
                    .await
                    .unwrap();
            }
            let local = f
                .transport
                .folder
                .write("app", &format!("local-{payload}"))
                .await
                .unwrap();
            let remote = f
                .transport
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
                let listing = f.transport.read("app", &known).await.unwrap();
                let actual: HashSet<_> = listing.present.iter().cloned().collect();
                let expected: HashSet<_> = [local.clone(), remote.clone()].into_iter().collect();
                assert_eq!(actual, expected, "seed={SEED:#x} case={case} sweep={sweep}");
                assert!(
                    !listing.files.iter().any(|(id, _)| id == &removed),
                    "seed={SEED:#x} case={case} sweep={sweep}"
                );
                for side in [
                    f.transport.folder.read("app", &[]).await.unwrap(),
                    f.transport.relay.read("app", &[]).await.unwrap(),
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
