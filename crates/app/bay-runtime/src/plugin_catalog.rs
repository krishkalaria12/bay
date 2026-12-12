//! Signed catalog releases use the same staged files and approval journal as
//! folder installs. Transport and the consent UI stay with the desktop host.
use crate::plugin_install::{self, Prepared};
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

pub fn verify(id: &str, metadata: &[u8], bay: &str) -> Result<Verified, String> {
    let entry = entry(id)?;
    let target = crate::kill_switches::release(bay).ok_or("Unknown Bay version")?;
    release::verify(
        metadata,
        KEYS,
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
    read().map_err(|e| format!("Could not read release file: {e}"))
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
    let source = format!("release:{}:{id}", metadata.publisher);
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

    fn fixture(version: &str, slots: &[&str]) -> (Verified, Vec<u8>) {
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
        let seed = [13u8; 32];
        let (metadata, bytes) = release::sign(
            dir.path(),
            "bay",
            &seed,
            ">=1.0.0",
            &[std::env::consts::OS],
            "https://updates.example.org/dashboard.bayplugin",
        )
        .unwrap();
        assert!(verify("dashboard", &metadata, "1.7.0").is_err());
        let public = release::public_key(&seed);
        let verified = release::verify(
            &metadata,
            &[Key {
                publisher: "bay",
                public_key: &public,
                revoked: false,
            }],
            "dashboard",
            "bay",
            "1.7.0",
            std::env::consts::OS,
        )
        .unwrap();
        (Verified(verified), bytes)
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
