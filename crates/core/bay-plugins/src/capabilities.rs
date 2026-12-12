//! Phase 1 access declarations. They describe requests; they do not authorize runtime calls.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub use crate::capabilities_generated::{CapabilityKind, ClipboardAccess, RootAccess, Scope};
use crate::manifest::{Refusal, host_pattern};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub kind: CapabilityKind,
    pub scope: Scope,
}

impl Capability {
    /// Validate the kind/scope pairing and normalize origins before diffing grants.
    pub fn validate(&mut self) -> Result<(), Refusal> {
        if self.kind.scope_type() != self.scope.scope_type() {
            return Err(Refusal("The capability has the wrong scope type".into()));
        }
        let valid = self.scope.valid_fields();
        if let Scope::Origin { origin } = &mut self.scope {
            *origin = host_pattern(origin).ok_or_else(|| Refusal("The capability origin must be an HTTPS host pattern (HTTP is allowed on localhost)".into()))?;
        }
        if !valid {
            return Err(Refusal("The capability scope is invalid; processes require trusted: true and its authority must be reviewed separately".into()));
        }
        Ok(())
    }
}

pub fn parse(value: &serde_json::Value) -> Result<BTreeSet<Capability>, Refusal> {
    let list = value
        .as_array()
        .filter(|v| v.len() <= 100)
        .ok_or_else(|| Refusal("capabilities must be a list of at most 100 declarations".into()))?;
    let mut out = BTreeSet::new();
    for value in list {
        let mut capability: Capability = serde_json::from_value(value.clone())
            .map_err(|e| Refusal(format!("Invalid capability: {e}")))?;
        capability.validate()?;
        if !out.insert(capability) {
            return Err(Refusal("Two capabilities request the same scope".into()));
        }
    }
    Ok(out)
}
