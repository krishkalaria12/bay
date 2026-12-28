//! Offline signing and verification for the reviewed plugin catalog. Trust comes
//! from host pins, never from the download. The archive is the package digest's
//! sorted record stream with a format tag, without links or compression.

use crate::{files, manifest, protocol};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cap_fs_ext::{DirExt, OpenOptions};
use cap_tempfile::{ambient_authority, cap_std::fs::Dir};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::Path;

pub const MAX_METADATA: usize = 16 * 1024;
pub const MAX_PAYLOAD: usize = 26 * 1024 * 1024;
const MAGIC: &[u8] = b"BAYPLUG1";
const PLATFORMS: [&str; 3] = ["macos", "windows", "linux"];

/// Rotation adds a second reviewed pin. A revoked pin overrides any duplicate.
#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    pub publisher: &'a str,
    pub public_key: &'a str,
    pub revoked: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Metadata {
    pub format: u64,
    pub id: String,
    pub publisher: String,
    pub key_id: String,
    pub version: String,
    pub bay: String,
    pub url: String,
    pub platforms: Vec<String>,
    pub api_version: u64,
    pub package_sha256: String,
    pub payload_sha256: String,
    pub size: usize,
    pub payload_signature: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    metadata: Metadata,
    signature: String,
}

#[derive(Debug)]
pub struct Verified {
    metadata: Metadata,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn signature(encoded: &str) -> Result<Signature, String> {
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "Invalid signature encoding")?;
    Signature::from_slice(&bytes).map_err(|_| "Invalid signature length".into())
}

impl Metadata {
    // Canonical field order and escaping are defined by this v1 struct and compact JSON.
    fn message(&self) -> Result<Vec<u8>, String> {
        let mut bytes = b"Bay plugin metadata v1\0".to_vec();
        serde_json::to_writer(&mut bytes, self).map_err(|e| e.to_string())?;
        Ok(bytes)
    }

    fn payload_message(&self) -> String {
        format!("Bay plugin payload SHA256 v1\0{}", self.payload_sha256)
    }

    fn validate(&self) -> Result<VersionReq, String> {
        if self.format != 1 || self.api_version != manifest::API_VERSION {
            return Err("Unsupported release format or plugin API".into());
        }
        if !manifest::valid_id(&self.id) || !manifest::valid_id(&self.publisher) {
            return Err("Invalid release identity".into());
        }
        if self.url != format!("embedded:{}", self.id)
            && (self.url.contains('#')
                || !protocol::web_origin(&self.url).is_some_and(|o| o.scheme == "https"))
        {
            return Err("Invalid plugin release URL".into());
        }
        if self.platforms.is_empty()
            || self.platforms.len() > PLATFORMS.len()
            || self
                .platforms
                .iter()
                .any(|p| !PLATFORMS.contains(&p.as_str()))
            || self.platforms.iter().collect::<BTreeSet<_>>().len() != self.platforms.len()
        {
            return Err("Invalid release platforms".into());
        }
        if !(MAGIC.len() + 1..=MAX_PAYLOAD).contains(&self.size)
            || [&self.package_sha256, &self.payload_sha256, &self.key_id]
                .iter()
                .any(|s| {
                    s.len() != 64
                        || !s
                            .bytes()
                            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                })
        {
            return Err("Invalid release length or SHA256".into());
        }
        Version::parse(&self.version).map_err(|_| "Invalid plugin version")?;
        VersionReq::parse(&self.bay).map_err(|_| "Invalid Bay version requirement".into())
    }
}

pub fn public_key(seed: &[u8; 32]) -> String {
    STANDARD.encode(SigningKey::from_bytes(seed).verifying_key().as_bytes())
}

pub fn sign(
    folder: &Path,
    publisher: &str,
    seed: &[u8; 32],
    bay: &str,
    platforms: &[&str],
    url: &str,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut payload = MAGIC.to_vec();
    let mut overflow = false;
    let package = files::inspect_package(folder, |path, data| {
        if payload.len() + 16 + path.len() + data.len() > MAX_PAYLOAD {
            overflow = true;
            return;
        }
        for bytes in [path.as_bytes(), data] {
            payload.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            payload.extend_from_slice(bytes);
        }
    })
    .map_err(|e| e.0)?;
    if overflow {
        return Err("Release payload too large".into());
    }
    records(&payload)?;
    let key = SigningKey::from_bytes(seed);
    let mut metadata = Metadata {
        format: 1,
        id: package.manifest.id,
        publisher: publisher.into(),
        key_id: digest(key.verifying_key().as_bytes()),
        version: package.manifest.version,
        bay: bay.into(),
        url: url.into(),
        platforms: platforms.iter().map(|s| (*s).to_owned()).collect(),
        api_version: package
            .manifest
            .api_version
            .ok_or("Catalog requires a v2 plugin")?,
        package_sha256: package.digest,
        payload_sha256: digest(&payload),
        size: payload.len(),
        payload_signature: String::new(),
    };
    metadata.validate()?;
    metadata.payload_signature =
        STANDARD.encode(key.sign(metadata.payload_message().as_bytes()).to_bytes());
    let signature = STANDARD.encode(key.sign(&metadata.message()?).to_bytes());
    let bytes = serde_json::to_vec(&Envelope {
        metadata,
        signature,
    })
    .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_METADATA {
        return Err("Release metadata too large".into());
    }
    Ok((bytes, payload))
}

/// Verify the publisher, plugin identity and compatibility before using the URL.
/// Hosts must also compare against their persisted high-water version.
pub fn verify(
    metadata: &[u8],
    keys: &[Key<'_>],
    expected_id: &str,
    expected_publisher: &str,
    bay_version: &str,
    platform: &str,
) -> Result<Verified, String> {
    if metadata.len() > MAX_METADATA {
        return Err("Release metadata too large".into());
    }
    let Envelope {
        metadata,
        signature: encoded,
    } = serde_json::from_slice(metadata).map_err(|e| e.to_string())?;
    if metadata.id != expected_id || metadata.publisher != expected_publisher {
        return Err("Unexpected plugin or publisher".into());
    }
    let mut key = None;
    for pin in keys {
        let bytes: [u8; 32] = STANDARD
            .decode(pin.public_key.trim())
            .map_err(|_| "Invalid publisher pin")?
            .try_into()
            .map_err(|_| "Invalid publisher pin length")?;
        if digest(&bytes) != metadata.key_id {
            continue;
        }
        if pin.revoked {
            return Err("Revoked plugin signing key".into());
        }
        if pin.publisher == expected_publisher {
            key = Some(VerifyingKey::from_bytes(&bytes).map_err(|_| "Invalid publisher key")?);
        }
    }
    let key = key.ok_or("Untrusted plugin signing key")?;
    key.verify_strict(&metadata.message()?, &signature(&encoded)?)
        .map_err(|_| "Invalid release signature")?;
    let required = metadata.validate()?;
    key.verify_strict(
        metadata.payload_message().as_bytes(),
        &signature(&metadata.payload_signature)?,
    )
    .map_err(|_| "Invalid payload signature")?;
    if !metadata.platforms.iter().any(|p| p == platform)
        || !required.matches(&Version::parse(bay_version).map_err(|_| "Invalid Bay version")?)
    {
        return Err("Plugin incompatible with this Bay version or platform".into());
    }
    Ok(Verified { metadata })
}

fn field<'a>(input: &mut &'a [u8], limit: u64) -> Result<&'a [u8], String> {
    let len = input.split_off(..8).ok_or("Missing archive field length")?;
    let len = u64::from_le_bytes(len.try_into().map_err(|_| "Invalid archive length")?);
    if len > limit {
        return Err("Archive field too large".into());
    }
    input
        .split_off(..len as usize)
        .ok_or_else(|| "Truncated archive".into())
}

fn portable(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    name.len() <= 255
        && !name.ends_with([' ', '.'])
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._ -".contains(&c))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && stem.ends_with(|c: char| c.is_ascii_digit())
            && (stem.starts_with("COM") || stem.starts_with("LPT")))
}

fn records(payload: &[u8]) -> Result<Vec<(&str, &[u8])>, String> {
    let mut input = payload
        .strip_prefix(MAGIC)
        .ok_or("Invalid plugin archive header")?;
    let mut files = Vec::new();
    let mut paths = BTreeMap::new();
    let mut previous = "";
    let mut total = 0;
    while !input.is_empty() {
        let path =
            std::str::from_utf8(field(&mut input, 512)?).map_err(|_| "Invalid archive path")?;
        if path <= previous
            || !manifest::valid_path(path)
            || path.split('/').count() > files::MAX_DEPTH
            || !path.split('/').all(portable)
        {
            return Err("Unsafe or duplicate plugin path".into());
        }
        // A case-insensitive filesystem must see exactly the same directory tree.
        for (end, _) in path.match_indices('/') {
            let dir = &path[..end];
            if paths
                .insert(dir.to_ascii_lowercase(), Some(dir))
                .is_some_and(|old| old != Some(dir))
            {
                return Err("Conflicting plugin directory".into());
            }
        }
        if paths.insert(path.to_ascii_lowercase(), None).is_some() {
            return Err("Duplicate plugin path".into());
        }
        previous = path;
        let data = field(&mut input, files::MAX_FILE_BYTES)?;
        total += data.len() as u64;
        if files.len() >= files::MAX_FILES || total > files::MAX_TOTAL_BYTES {
            return Err("Plugin archive exceeds package limits".into());
        }
        files.push((path, data));
    }
    if !files.iter().any(|(path, _)| *path == "manifest.json") {
        return Err("Missing plugin manifest".into());
    }
    Ok(files)
}

fn write_file(root: &Dir, path: &str, data: &[u8]) -> io::Result<()> {
    let mut dir = root.try_clone()?;
    let mut parts = path.split('/');
    let file = parts.next_back().ok_or(io::ErrorKind::InvalidInput)?;
    for part in parts {
        if let Err(e) = dir.create_dir(part)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        dir = dir.open_dir_nofollow(part)?;
    }
    dir.open_with(file, OpenOptions::new().write(true).create_new(true))?
        .write_all(data)
}

impl Verified {
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Fresh, private staging directory removed on every failure and on drop.
    pub fn extract(&self, payload: &[u8], parent: &Path) -> Result<tempfile::TempDir, String> {
        let m = &self.metadata;
        if payload.len() != m.size || digest(payload) != m.payload_sha256 {
            return Err("Plugin payload size or SHA256 mismatch".into());
        }
        let entries = records(payload)?;
        if digest(&payload[MAGIC.len()..]) != m.package_sha256 {
            return Err("Plugin package SHA256 mismatch".into());
        }
        let staging = tempfile::Builder::new()
            .prefix(".plugin-release-")
            .tempdir_in(parent)
            .map_err(|e| e.to_string())?;
        let dir = Dir::open_ambient_dir(staging.path(), ambient_authority())
            .map_err(|e| e.to_string())?;
        for (path, data) in entries {
            write_file(&dir, path, data).map_err(|e| e.to_string())?;
        }
        let package = files::check_package(staging.path()).map_err(|e| e.0)?;
        if package.digest != m.package_sha256
            || package.manifest.id != m.id
            || package.manifest.version != m.version
            || package.manifest.api_version != Some(m.api_version)
        {
            return Err("Extracted plugin does not match its release".into());
        }
        Ok(staging)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const SEED: [u8; 32] = [7; 32];

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("manifest.json"),r#"{"manifestVersion":2,"apiVersion":1,"id":"demo","name":"Demo","version":"1.2.3","capabilities":[]}"#).unwrap();
        fs::write(root.path().join("main.js"), "run()").unwrap();
        fs::create_dir(root.path().join("assets")).unwrap();
        fs::write(root.path().join("assets/test.bin"), [0, 255, 1]).unwrap();
        root
    }

    fn signed() -> (Vec<u8>, Vec<u8>) {
        sign(
            fixture().path(),
            "bay",
            &SEED,
            ">=0.1.0",
            &["linux"],
            "embedded:demo",
        )
        .unwrap()
    }

    fn pin(key: &str) -> Key<'_> {
        Key {
            publisher: "bay",
            public_key: key,
            revoked: false,
        }
    }

    fn verified(bytes: &[u8]) -> Result<Verified, String> {
        verify(
            bytes,
            &[pin(&public_key(&SEED))],
            "demo",
            "bay",
            "0.1.0",
            "linux",
        )
    }

    fn resign(bytes: &[u8], edit: impl FnOnce(&mut Metadata)) -> Vec<u8> {
        let mut env: Envelope = serde_json::from_slice(bytes).unwrap();
        edit(&mut env.metadata);
        env.signature = STANDARD.encode(
            SigningKey::from_bytes(&SEED)
                .sign(&env.metadata.message().unwrap())
                .to_bytes(),
        );
        serde_json::to_vec(&env).unwrap()
    }

    #[test]
    fn reproducible_across_folders_and_round_trips_binary_files() {
        let (bytes, payload) = signed();
        assert_eq!(signed(), (bytes.clone(), payload.clone()));
        let release = verified(&bytes).unwrap();
        let parent = tempfile::tempdir().unwrap();
        let extracted = release.extract(&payload, parent.path()).unwrap();
        assert_eq!(
            fs::read(extracted.path().join("assets/test.bin")).unwrap(),
            [0, 255, 1]
        );
        assert_eq!(
            files::check_package(extracted.path()).unwrap().digest,
            release.metadata().package_sha256
        );
        drop(extracted);
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    #[test]
    fn pins_rotate_and_revocation_overrides_active_duplicates() {
        let (bytes, _) = signed();
        let first = public_key(&SEED);
        let second = public_key(&[8; 32]);
        let check = |pins: &[Key<'_>]| verify(&bytes, pins, "demo", "bay", "0.1.0", "linux");
        assert!(check(&[]).is_err());
        assert!(check(&[pin(&second)]).is_err());
        assert!(
            check(&[Key {
                publisher: "other",
                ..pin(&first)
            }])
            .is_err()
        );
        assert!(check(&[pin(&second), pin(&first)]).is_ok());
        assert!(
            check(&[
                pin(&first),
                Key {
                    revoked: true,
                    ..pin(&first)
                }
            ])
            .is_err()
        );
        assert!(
            check(&[
                Key {
                    revoked: true,
                    ..pin(&second)
                },
                pin(&first)
            ])
            .is_ok()
        );
    }

    #[test]
    fn rejects_tampered_metadata_unknown_fields_and_incompatible_targets() {
        let (bytes, _) = signed();
        let key = public_key(&SEED);
        let pins = [pin(&key)];
        for (id, publisher, version, os) in [
            ("other", "bay", "0.1.0", "linux"),
            ("demo", "other", "0.1.0", "linux"),
            ("demo", "bay", "0.0.9", "linux"),
            ("demo", "bay", "0.1.0", "windows"),
        ] {
            assert!(verify(&bytes, &pins, id, publisher, version, os).is_err());
        }
        let text = String::from_utf8(bytes.clone()).unwrap();
        for tampered in [
            text.replace("embedded:demo", "https://example.com"),
            text.replacen('{', r#"{"extra":1,"#, 1),
            text.replace(r#""format":1"#, r#""format":1,"format":1"#),
        ] {
            assert!(verified(tampered.as_bytes()).is_err());
        }
        let mut padded = bytes.clone();
        padded.resize(MAX_METADATA + 1, b' ');
        assert!(verified(&padded).is_err());
        assert!(verified(&resign(&bytes, |m| m.api_version += 1)).is_err());
        assert!(verified(&resign(&bytes, |m| m.url = "http://example.com".into())).is_err());
        assert!(
            verified(&resign(&bytes, |m| m.payload_signature = STANDARD.encode([0; 64]))).is_err()
        );
        assert!(verified(&resign(&bytes, |m| m.size = MAX_PAYLOAD + 1)).is_err());
        assert!(verified(&resign(&bytes, |m| m.version = "v2".into())).is_err());
    }

    #[test]
    fn digest_and_manifest_mismatches_leave_no_files() {
        let (bytes, mut payload) = signed();
        let parent = tempfile::tempdir().unwrap();
        for changed in [
            resign(&bytes, |m| m.version = "9.9.9".into()),
            resign(&bytes, |m| m.package_sha256 = "0".repeat(64)),
        ] {
            assert!(
                verified(&changed)
                    .unwrap()
                    .extract(&payload, parent.path())
                    .is_err()
            );
        }
        payload[12] ^= 1;
        assert!(
            verified(&bytes)
                .unwrap()
                .extract(&payload, parent.path())
                .is_err()
        );
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    fn archive(paths: &[&str]) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        for path in paths {
            bytes.extend_from_slice(&(path.len() as u64).to_le_bytes());
            bytes.extend_from_slice(path.as_bytes());
            bytes.extend_from_slice(&0u64.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn rejects_ambiguous_unbounded_and_nonportable_archives() {
        for path in [
            "../leak",
            "/root",
            "C:/file",
            "bad\\path",
            "a/../b",
            "a/.secret",
            "AUX.js",
            "COM1",
            "a.",
            "a ",
            "a/b/c/d/e/f/g/h/i",
            "a:fork",
            "a//b",
        ] {
            let mut paths = [path, "manifest.json"];
            paths.sort();
            assert!(records(&archive(&paths)).is_err(), "{path}");
        }
        for paths in [
            ["A", "a", "manifest.json"],
            ["a", "a/file", "manifest.json"],
            ["A/a", "a/b", "manifest.json"],
            ["a", "a", "manifest.json"],
            ["b", "a", "manifest.json"],
        ] {
            assert!(records(&archive(&paths)).is_err());
        }
        let mut over = archive(&["manifest.json"]);
        over.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(records(&over).is_err());
        let names: Vec<_> = (0..files::MAX_FILES).map(|i| format!("a{i:04}")).collect();
        let mut paths: Vec<_> = names.iter().map(String::as_str).collect();
        paths.push("manifest.json");
        assert!(records(&archive(&paths)).is_err());
    }
}
