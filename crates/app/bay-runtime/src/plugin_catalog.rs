//! Signed catalog releases use the same staged files and approval journal as
//! folder installs. Transport and the consent UI stay with the desktop host.
use crate::plugin_install::{self, Prepared};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bay_plugins::release::{self, Key};
use semver::Version;
use std::{fs, io::Read, path::Path};

/// Only metadata authenticated against this build's pinned catalog may be
/// staged on its release channel.
#[derive(Debug)]
pub struct Verified(release::Verified);

impl Verified {
    pub fn metadata(&self) -> &release::Metadata {
        self.0.metadata()
    }
}

const PUBLISHER: &str = "bay";
const KEYS: &[Key<'static>] = &[Key {
    publisher: PUBLISHER,
    public_key: include_str!("../../../../packages/plugin-catalog/publisher.pub"),
    revoked: false,
}];

pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub metadata: &'static [u8],
    pub payload: &'static [u8],
}

pub const CATALOG: &[Entry] = &[
    Entry {
        id: "dashboard",
        name: "Focus dashboard",
        description: "Keep a native task list beside the current page.",
        metadata: include_bytes!("../../../../packages/plugin-catalog/dashboard.json"),
        payload: include_bytes!("../../../../packages/plugin-catalog/dashboard.bayplugin"),
    },
    Entry {
        id: "tiling",
        name: "Tiling shell",
        description: "Arrange live tabs across windows and stack or split panes.",
        metadata: include_bytes!("../../../../packages/plugin-catalog/tiling.json"),
        payload: include_bytes!("../../../../packages/plugin-catalog/tiling.bayplugin"),
    },
];

pub fn entry(id: &str) -> Result<&'static Entry, String> {
    CATALOG
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| "Unknown catalog plugin".into())
}

fn channel(id: &str) -> String {
    format!("release:{PUBLISHER}:{id}")
}

/// A local install can share both the ID and version of a catalog entry.
/// Only a durable approval from this publisher makes it a catalog install.
pub fn installed(approvals: &Path, id: &str) -> bool {
    entry(id).is_ok()
        && plugin_install::active_source(approvals, id)
            .is_ok_and(|source| source.as_deref() == Some(channel(id).as_str()))
}

pub fn verify(id: &str, metadata: &[u8], bay: &str) -> Result<Verified, String> {
    verify_with(id, metadata, bay, KEYS)
}

fn verify_with(id: &str, metadata: &[u8], bay: &str, keys: &[Key<'_>]) -> Result<Verified, String> {
    let entry = entry(id)?;
    let target = crate::kill_switches::release(bay).ok_or("Unknown Bay version")?;
    release::verify(
        metadata,
        keys,
        entry.id,
        PUBLISHER,
        &target.to_string(),
        std::env::consts::OS,
    )
    .map(Verified)
}

/// The metadata endpoint can be supplied by the user. The payload endpoint
/// must come from the signed metadata. Both requests omit credentials.
pub fn https(raw: &str) -> Result<String, String> {
    let url = url::Url::parse(raw).map_err(|_| "Invalid release URL")?;
    if raw.len() > 8192
        || url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("Use a credential-free HTTPS release URL".into());
    }
    Ok(url.to_string())
}

const MAX_DOWNLOAD: usize = 5 * 1024 * 1024;

async fn download(
    url: &str,
    limit: usize,
    send: &mut impl AsyncFnMut(String) -> Result<String, String>,
) -> Result<Vec<u8>, String> {
    let url = https(url)?;
    if limit == 0 || limit > MAX_DOWNLOAD {
        return Err("Release exceeds the 5 MiB desktop download limit".into());
    }
    let request = serde_json::json!({
        "url":url, "method":"GET", "anonymous":true, "redirects":false,
        "binary":true, "maxResponseBytes":limit
    });
    let reply = send(request.to_string()).await?;
    let response: serde_json::Value =
        serde_json::from_str(&reply).map_err(|_| "Invalid download response")?;
    if response["status"] != 200
        || response.get("error").is_some()
        || response["url"]
            .as_str()
            .and_then(|actual| https(actual).ok())
            .as_deref()
            != Some(&url)
    {
        return Err("Plugin download failed. Check the network and release address.".into());
    }
    let body = response["bodyBase64"]
        .as_str()
        .ok_or("Missing release body")?;
    if body.len() > limit.div_ceil(3) * 4 {
        return Err("Oversized release body".into());
    }
    STANDARD
        .decode(body)
        .ok()
        .filter(|bytes| bytes.len() <= limit)
        .ok_or_else(|| "Invalid release body".into())
}

/// Only an authenticated, compatible release may select a payload endpoint.
/// The platform supplies transport, never publisher keys or a payload override.
pub async fn from_https(
    id: &str,
    url: &str,
    bay: &str,
    send: impl AsyncFnMut(String) -> Result<String, String>,
) -> Result<(Verified, Vec<u8>), String> {
    fetch(id, url, bay, KEYS, send).await
}

async fn fetch(
    id: &str,
    url: &str,
    bay: &str,
    keys: &[Key<'_>],
    mut send: impl AsyncFnMut(String) -> Result<String, String>,
) -> Result<(Verified, Vec<u8>), String> {
    let metadata = download(url, release::MAX_METADATA, &mut send).await?;
    let verified = verify_with(id, &metadata, bay, keys)?;
    let meta = verified.metadata();
    let bytes = download(&meta.url, meta.size, &mut send).await?;
    if bytes.len() != meta.size {
        return Err("Incomplete plugin download".into());
    }
    Ok((verified, bytes))
}

fn read_file(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let read = || -> std::io::Result<Vec<u8>> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() > max as u64 {
            return Err(std::io::Error::other("Expected a bounded regular file"));
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > max {
            return Err(std::io::Error::other("Release file too large"));
        }
        Ok(bytes)
    };
    read().map_err(|e| format!("Couldn’t read release file: {e}"))
}

/// Offline distribution uses a metadata file and a sibling payload, both
/// verified against the same trust roots as the embedded and online paths.
pub fn from_disk(id: &str, path: &Path, bay: &str) -> Result<(Verified, Vec<u8>), String> {
    if path.extension().and_then(|s| s.to_str()) != Some("json") {
        return Err("Select the signed .json metadata file".into());
    }
    let release = verify(id, &read_file(path, release::MAX_METADATA)?, bay)?;
    let bytes = read_file(&path.with_extension("bayplugin"), release::MAX_PAYLOAD)?;
    Ok((release, bytes))
}

/// A signed release can retain grants only on the exact same publisher
/// channel. Compare against the locked snapshot used by Prepared::activate,
/// never a separately cached UI version.
pub fn prepare(
    root: &Path,
    approvals: &Path,
    release: &Verified,
    payload: &[u8],
    update: bool,
) -> Result<Prepared, String> {
    let metadata = release.metadata();
    let id = &metadata.id;
    let source = channel(id);
    fs::create_dir_all(approvals).map_err(|e| e.to_string())?;
    let extracted = release.0.extract(payload, approvals)?;
    let candidate = plugin_install::prepare_from(root, approvals, extracted.path(), Some(source))
        .map_err(|e| e.0)?;
    if candidate.package_sha256() != metadata.package_sha256 || candidate.manifest().id != *id {
        return Err("Staged package differs from the verified release".into());
    }
    match (candidate.baseline(), update) {
        (None, true) => return Err("Install the plugin before updating it".into()),
        (Some(_), false) => return Err("Already installed. Use Update instead.".into()),
        (Some(current), true) => {
            if candidate.diff().provenance_changed {
                return Err("This installation uses a different source. Remove it before switching to the catalog.".into());
            }
            if !newer(&candidate.manifest().version, &current.manifest.version) {
                return Err("No newer signed version available".into());
            }
        }
        (None, false) => {}
    }
    Ok(candidate)
}

/// Catalog display uses signed versions only. The activation path checks the
/// actual installed package again under the approval transaction.
pub fn newer(candidate: &str, installed: &str) -> bool {
    Version::parse(candidate)
        .ok()
        .zip(Version::parse(installed).ok())
        .is_some_and(|(new, old)| new.cmp_precedence(&old).is_gt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_install::{
        ReviewDecision::{Approved, RetainExisting},
        executable,
    };
    use serde_json::json;

    const INDEX: &str = "https://updates.example.org/dashboard.json";
    const PAYLOAD: &str = "https://updates.example.org/dashboard.bayplugin";
    const SEED: [u8; 32] = [13; 32];

    fn signed(version: &str, slots: &[&str]) -> (Vec<u8>, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let caps: Vec<_> = slots
            .iter()
            .map(|slot| json!({"kind":"ui.append","scope":{"type":"named","name":slot}}))
            .collect();
        fs::write(
            dir.path().join("manifest.json"),
            json!({
                "manifestVersion":2,"apiVersion":1,"id":"dashboard","name":"Sample",
                "version":version,"capabilities":caps
            })
            .to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("main.js"), format!("// {version}")).unwrap();
        release::sign(
            dir.path(),
            "bay",
            &SEED,
            ">=1.0.0",
            &[std::env::consts::OS],
            PAYLOAD,
        )
        .unwrap()
    }

    fn response(url: &str, body: &[u8]) -> String {
        json!({"url":url, "status":200, "bodyBase64":STANDARD.encode(body)}).to_string()
    }

    // The mock host answers synchronously. A second request must use only
    // the URL and byte budget authenticated in the first response.
    fn exchange(
        bay: &str,
        metadata: String,
        payload: Option<String>,
    ) -> Result<(Verified, Vec<u8>), String> {
        use std::task::{Context, Poll, Waker};
        let public = release::public_key(&SEED);
        let keys = [Key {
            publisher: "bay",
            public_key: &public,
            revoked: false,
        }];
        let mut replies = [Some((INDEX, metadata)), payload.map(|s| (PAYLOAD, s))]
            .into_iter()
            .flatten();
        let mut context = Context::from_waker(Waker::noop());
        let result = {
            let mut run = std::pin::pin!(fetch("dashboard", INDEX, bay, &keys, async |spec| {
                let (url, data) = replies.next().expect("unexpected download");
                let request: serde_json::Value = serde_json::from_str(&spec).unwrap();
                assert_eq!(request["url"], url);
                assert_eq!(request["method"], "GET");
                assert_eq!(request["anonymous"], true);
                assert_eq!(request["redirects"], false);
                assert_eq!(request["binary"], true);
                assert!(request["maxResponseBytes"].as_u64().unwrap() <= MAX_DOWNLOAD as u64);
                Ok(data)
            }));
            let Poll::Ready(result) = run.as_mut().poll(&mut context) else {
                panic!("mock did not answer")
            };
            result
        };
        assert!(replies.next().is_none());
        result
    }

    fn fixture(version: &str, slots: &[&str]) -> (Verified, Vec<u8>) {
        let (metadata, bytes) = signed(version, slots);
        assert!(verify("dashboard", &metadata, "1.7.0").is_err());
        exchange(
            "1.7.0",
            response(INDEX, &metadata),
            Some(response(PAYLOAD, &bytes)),
        )
        .unwrap()
    }

    #[test]
    fn invalid_or_incompatible_metadata_never_requests_the_payload() {
        let (mut metadata, _) = signed("1.0.0", &[]);
        assert!(exchange("0.9.0", response(INDEX, &metadata), None).is_err());
        assert!(exchange("1.7.0", response(PAYLOAD, &metadata), None).is_err());
        assert!(
            exchange(
                "1.7.0",
                response(INDEX, &vec![0; release::MAX_METADATA + 1]),
                None
            )
            .is_err()
        );
        let offset = metadata.windows(7).position(|s| s == b"updates").unwrap();
        metadata[offset] = b'x';
        assert!(exchange("1.7.0", response(INDEX, &metadata), None).is_err());
    }

    #[test]
    fn redirected_or_interrupted_payload_preserves_the_running_installation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Plugins");
        let approvals = tmp.path().join("PluginApprovals");
        let (release, bytes) = fixture("1.0.0", &["right"]);
        let current = prepare(&root, &approvals, &release, &bytes, false)
            .unwrap()
            .activate(&root, &approvals, Approved)
            .unwrap();
        let (metadata, mut payload) = signed("1.1.0", &["right"]);
        for reply in [
            response(INDEX, &payload),
            response(PAYLOAD, &payload[1..]),
            json!({"error":"cancelled"}).to_string(),
        ] {
            assert!(exchange("1.7.0", response(INDEX, &metadata), Some(reply)).is_err());
        }
        payload[0] ^= 1;
        let (verified, bytes) = exchange(
            "1.7.0",
            response(INDEX, &metadata),
            Some(response(PAYLOAD, &payload)),
        )
        .unwrap();
        assert!(prepare(&root, &approvals, &verified, &bytes, true).is_err());
        plugin_install::recover(&root, &approvals, "dashboard").unwrap();
        executable(&root, &approvals, &current).unwrap();
    }

    #[test]
    fn review_expansion_and_reject_replays_even_after_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Plugins");
        let approvals = tmp.path().join("PluginApprovals");
        let stage = |version, slots: &[&str], update| {
            let (verified, payload) = fixture(version, slots);
            prepare(&root, &approvals, &verified, &payload, update)
        };
        let first = stage("1.0.0", &["left", "top"], false).unwrap();
        assert!(first.diff().requires_review());
        let one = first.activate(&root, &approvals, Approved).unwrap();
        assert!(installed(&approvals, "dashboard"));
        let expanded = stage("2.0.0", &["left", "right"], true).unwrap();
        assert!(
            expanded
                .activate(&root, &approvals, RetainExisting)
                .is_err()
        );
        executable(&root, &approvals, &one).unwrap();
        let reduced = stage("1.1.0", &["left"], true).unwrap();
        let stale = stage("1.2.0", &["left", "top"], true).unwrap();
        let current = reduced.activate(&root, &approvals, RetainExisting).unwrap();
        assert!(stale.activate(&root, &approvals, RetainExisting).is_err());
        for old in ["1.0.0", "1.1.0", "1.1.0+replay", "1.1.0-rc.1"] {
            assert!(stage(old, &["left"], true).is_err());
        }
        let (signed, mut bytes) = fixture("3.0.0", &["left"]);
        bytes.pop();
        assert!(prepare(&root, &approvals, &signed, &bytes, true).is_err());
        plugin_install::recover(&root, &approvals, "dashboard").unwrap();
        executable(&root, &approvals, &current).unwrap();
        let same = stage("1.2.0", &["left"], true).unwrap();
        same.activate(&root, &approvals, RetainExisting).unwrap();
        let expanded = stage("2.0.0", &["left", "right"], true).unwrap();
        expanded.activate(&root, &approvals, Approved).unwrap();
    }

    // 133e25134, dd64d0b47: identical bytes can return under a different
    // owner while a review for the previous installation is still open.
    #[test]
    fn staged_updates_cannot_follow_an_identical_reinstall_across_sources() {
        let (base, bytes) = fixture("1.0.0", &["left", "top"]);
        for slots in [&["left"][..], &["left", "top"][..]] {
            let (next, update) = fixture("2.0.0", slots);
            for catalog_first in [false, true] {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path().join("Plugins");
                let approvals = tmp.path().join("PluginApprovals");
                let local = base.0.extract(&bytes, tmp.path()).unwrap();
                let stage_base = |catalog: bool| {
                    if catalog {
                        prepare(&root, &approvals, &base, &bytes, false).unwrap()
                    } else {
                        plugin_install::prepare(&root, &approvals, local.path()).unwrap()
                    }
                };
                let original = stage_base(catalog_first)
                    .activate(&root, &approvals, Approved)
                    .unwrap();
                let package = executable(&root, &approvals, &original).unwrap();
                let stale = if catalog_first {
                    prepare(&root, &approvals, &next, &update, true).unwrap()
                } else {
                    let updated = next.0.extract(&update, tmp.path()).unwrap();
                    for file in ["manifest.json", "main.js"] {
                        fs::copy(updated.path().join(file), local.path().join(file)).unwrap();
                    }
                    plugin_install::prepare(&root, &approvals, local.path()).unwrap()
                };
                assert!(!stale.diff().requires_review());
                plugin_install::uninstall(&root, &approvals, "dashboard").unwrap();
                plugin_install::recover(&root, &approvals, "dashboard").unwrap();
                assert!(!plugin_install::still_approved(&approvals, &package));
                assert!(!installed(&approvals, "dashboard"));
                let replacement = stage_base(!catalog_first);
                assert!(replacement.diff().requires_review());
                replacement.activate(&root, &approvals, Approved).unwrap();
                assert!(stale.activate(&root, &approvals, RetainExisting).is_err());
                assert_eq!(installed(&approvals, "dashboard"), !catalog_first);
                assert_eq!(executable(&root, &approvals, &original).unwrap(), package);
            }
        }
    }

    #[test]
    fn offline_catalog_is_pinned_and_cannot_replace_local_installs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Plugins");
        let approvals = tmp.path().join("PluginApprovals");
        for item in CATALOG {
            let path = tmp.path().join(format!("{}.json", item.id));
            fs::write(&path, item.metadata).unwrap();
            fs::write(path.with_extension("bayplugin"), item.payload).unwrap();
            let (verified, payload) = from_disk(item.id, &path, "1.7.0-nightly.4").unwrap();
            assert!(verify(item.id, item.metadata, "unknown").is_err());
            let staged = prepare(&root, &approvals, &verified, &payload, false).unwrap();
            assert!(staged.diff().requires_review());
            drop(staged);
            assert!(!root.join(item.id).exists());
            let local = verified.0.extract(&payload, tmp.path()).unwrap();
            let m = plugin_install::prepare(&root, &approvals, local.path())
                .unwrap()
                .activate(&root, &approvals, Approved)
                .unwrap();
            assert!(
                prepare(&root, &approvals, &verified, &payload, true)
                    .unwrap_err()
                    .contains("different source")
            );
            assert!(!installed(&approvals, item.id));
            executable(&root, &approvals, &m).unwrap();
        }
    }

    #[test]
    fn only_credential_free_https_downloads() {
        assert!(https("https://example.org/release.json").is_ok());
        for bad in [
            "http://example.org",
            "https://me:secret@example.org",
            "file:///etc",
            "https://example.org/#fragment",
        ] {
            assert!(https(bad).is_err());
        }
    }
}
