use std::sync::atomic::{AtomicUsize, Ordering};

use bay_core::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse, Relay};
use bay_core::sync::keys::SyncKeys;
use bay_core::sync::stand_in::StandInRelay;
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
