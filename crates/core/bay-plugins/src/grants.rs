//! Host approval data. This is separate from plugin settings and contains no secrets.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    files::Package,
    manifest::{API_VERSION, MANIFEST_VERSION, Manifest, NEXT_MANIFEST_VERSION, Refusal, valid_id},
    styles::Styles,
};

/// The complete authority reviewed for one immutable package and local source folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub id: String,
    pub author: Option<String>,
    pub manifest_version: u64,
    pub api_version: Option<u64>,
    pub package_sha256: String,
    /// Canonical local path, explicit development registration or verified publisher channel.
    pub source: String,
    pub access: BTreeSet<String>,
}

/// What a mod's claims start with: `style.sidebar.tab.radius`. A script has nothing to claim here, so these also tell
/// an approved mod from an approved plugin.
pub const STYLE_CLAIM: &str = "style.";

// serde_json's preserve_order feature is selected by some hosts but not others.
// Sort recursively so approval identity does not depend on feature unification.
fn canonical(mut value: Value) -> String {
    fn sort(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for value in map.values_mut() {
                    sort(value);
                }
                map.sort_keys();
            }
            Value::Array(values) => {
                for value in values {
                    sort(value);
                }
            }
            _ => {}
        }
    }
    sort(&mut value);
    value.to_string()
}

/// Canonical declarations used by consent and scope diffs, including retained v1 access.
pub fn access(manifest: &Manifest) -> BTreeSet<String> {
    let mut claims = BTreeSet::new();
    if let Some(capabilities) = &manifest.capabilities {
        for capability in capabilities {
            // Earlier approvals described a dormant process declaration. Only a
            // fresh review with the separate trust prompt enables execution.
            if capability.kind == crate::capabilities::CapabilityKind::Processes {
                claims.insert("process.trust.v1".into());
            }
            claims.insert(canonical(json!(capability)));
        }
        for (property, _) in manifest.contributes.styles.iter().flat_map(Styles::iter) {
            claims.insert(format!("{STYLE_CLAIM}{}", property.path()));
        }
    } else {
        for host in &manifest.permissions.hosts {
            claims.insert(json!({"v1.network":host}).to_string());
        }
        if manifest.permissions.tabs {
            claims.insert("v1.tabs".into());
        }
        if manifest.permissions.links {
            claims.insert("v1.links".into());
        }
        for setting in &manifest.settings {
            if setting.is_secret() {
                claims.insert(json!({"v1.secret":setting.key}).to_string());
            }
        }
    }
    claims
}

impl Approval {
    pub fn new(package: &Package, source: String) -> Self {
        Self {
            id: package.manifest.id.clone(),
            author: package.manifest.author.clone(),
            manifest_version: package.manifest.manifest_version,
            api_version: package.manifest.api_version,
            package_sha256: package.digest.clone(),
            source,
            access: access(&package.manifest),
        }
    }

    pub fn is_mod(&self) -> bool {
        self.access
            .iter()
            .any(|claim| claim.starts_with(STYLE_CLAIM))
    }

    pub fn matches(&self, package: &Package) -> bool {
        self.id == package.manifest.id
            && self.author == package.manifest.author
            && self.manifest_version == package.manifest.manifest_version
            && self.api_version == package.manifest.api_version
            && self.package_sha256 == package.digest
            && self.access == access(&package.manifest)
    }

    pub fn validate(&self, id: &str) -> bool {
        self.id == id
            && valid_id(id)
            && self.package_sha256.len() == 64
            && self.package_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && !self.source.is_empty()
            && self.access.len() <= 150
            && ((self.manifest_version == MANIFEST_VERSION && self.api_version.is_none())
                || (self.manifest_version == NEXT_MANIFEST_VERSION
                    && self.api_version == Some(API_VERSION)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessDiff {
    pub added: BTreeSet<String>,
    pub removed: BTreeSet<String>,
    pub identity_changed: bool,
    pub provenance_changed: bool,
}

impl AccessDiff {
    pub fn between(previous: Option<&Approval>, candidate: &Approval) -> Self {
        let empty = BTreeSet::new();
        let old = previous.map_or(&empty, |p| &p.access);
        Self {
            added: candidate.access.difference(old).cloned().collect(),
            removed: old.difference(&candidate.access).cloned().collect(),
            identity_changed: previous.is_none_or(|p| {
                p.id != candidate.id
                    || p.author != candidate.author
                    || p.manifest_version != candidate.manifest_version
                    || p.api_version != candidate.api_version
            }),
            provenance_changed: previous.is_none_or(|p| p.source != candidate.source),
        }
    }

    pub fn requires_review(&self) -> bool {
        self.identity_changed || self.provenance_changed || !self.added.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    pub approval: Approval,
    pub staging: String,
    pub backup: String,
}

/// Versioned journal; `active` remains the rollback authority until replacement succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub format: u64,
    pub id: String,
    pub active: Option<Approval>,
    pub pending: Option<Pending>,
}

impl Record {
    pub fn validate(&self, id: &str) -> Result<(), Refusal> {
        let valid = self.format == 1
            && self.id == id
            && valid_id(id)
            && self.active.as_ref().is_none_or(|a| a.validate(id))
            && self.pending.as_ref().is_none_or(|p| {
                p.approval.validate(id)
                    && [(&p.staging, ".adding-"), (&p.backup, ".removing-")]
                        .iter()
                        .all(|(name, prefix)| {
                            name.strip_prefix(&format!("{prefix}{id}-"))
                                .is_some_and(|suffix| {
                                    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                                })
                        })
            });
        if valid {
            Ok(())
        } else {
            Err(Refusal("Malformed plugin approval journal; restore its host-owned backup or review the plugin again".into()))
        }
    }
}
