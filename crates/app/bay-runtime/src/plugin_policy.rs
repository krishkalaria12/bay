//! Capability checks and the public-window change journal. Cursors carry no browser data.
use bay_plugins::capabilities::{CapabilityKind, Scope};
use bay_plugins::manifest::Manifest;
use serde_json::{Value, json};

pub fn browser(manifest: &Manifest, kind: CapabilityKind, scope: &(String, String)) -> bool {
    manifest.capabilities.iter().flatten().any(|cap| {
        cap.kind == kind
            && matches!(
        &cap.scope, Scope::Browser {window, profile, private:false}
        if (window == "current" || window == &scope.0)
            && (profile == "current" || profile == &scope.1))
    })
}

pub fn named(manifest: &Manifest, kind: CapabilityKind, name: &str) -> bool {
    manifest.capabilities.iter().flatten().any(|cap| {
        cap.kind == kind
            && matches!(
        &cap.scope, Scope::Named {name: allowed} if allowed == name)
    })
}

/// Only a registered, explicitly exported tool with a matching caller grant may run.
/// Restrict the method identifier to keep plugin.name unambiguous.
pub fn tool(caller: &Manifest, recipient: &Manifest, name: &str) -> bool {
    caller.id != recipient.id
        && !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && named(
            caller,
            CapabilityKind::ToolsCall,
            &format!("{}.{name}", recipient.id),
        )
        && named(recipient, CapabilityKind::ToolsRegister, name)
}

const RETENTION: u64 = 64;
/// Each event is the same invalidation, so the sequence and epoch are a lossless
/// representation of the retained ring. No titles, URLs or history survive deletion.
pub struct Journal {
    epoch: String,
    head: u64,
}
impl Journal {
    pub fn new(epoch: String) -> Self {
        Self { epoch, head: 0 }
    }
    fn cursor(&self, n: u64) -> String {
        format!("{}:{n}", self.epoch)
    }
    fn event(&self, n: u64) -> Value {
        json!({"name":"browser.changed","cursor":self.cursor(n)})
    }
    pub fn changed(&mut self) -> Value {
        self.head += 1;
        self.event(self.head)
    }
    pub fn since(&self, cursor: Option<&str>) -> Value {
        let offset = cursor
            .and_then(|c| c.rsplit_once(':'))
            .filter(|(epoch, _)| *epoch == self.epoch)
            .and_then(|(_, n)| n.parse::<u64>().ok())
            .filter(|n| *n <= self.head && self.head - *n <= RETENTION);
        let events: Vec<_> = offset
            .into_iter()
            .flat_map(|n| (n + 1)..=self.head)
            .map(|n| self.event(n))
            .collect();
        json!({"cursor":self.cursor(self.head),"resync":offset.is_none(),"events":events})
    }
}

pub fn deletes_history(payload: &Value) -> bool {
    payload["kind"] == "deleted"
        || (payload["kind"] == "batch"
            && payload["changes"]
                .as_array()
                .is_some_and(|changes| changes.iter().any(|change| change["kind"] == "deleted")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_plugins::manifest::check;
    fn plugin(id: &str, caps: Value) -> Manifest {
        check(&json!({"id":id,"name":"Example","version":"1","manifestVersion":2,"apiVersion":1,"capabilities":caps}).to_string()).unwrap()
    }
    #[test]
    fn history_deletions_in_batches_invalidate_the_profile() {
        assert!(deletes_history(&json!({"kind":"deleted"})));
        assert!(deletes_history(
            &json!({"kind":"batch","changes":[{"kind":"visit"},{"kind":"deleted"}]})
        ));
        assert!(!deletes_history(&json!({"kind":"visit"})));
    }
    #[test]
    fn journal_expires_and_resyncs_across_restarts() {
        let mut j = Journal::new("boot1".into());
        for _ in 0..65 {
            j.changed();
        }
        assert_eq!(j.since(Some("boot1:0"))["resync"], true);
        assert_eq!(
            j.since(Some("boot1:1"))["events"].as_array().unwrap().len(),
            64
        );
        for cursor in ["boot2:64", "boot1:66", "bad"] {
            assert_eq!(j.since(Some(cursor))["resync"], true);
        }
    }
    #[test]
    fn caller_and_recipient_must_both_opt_in() {
        let a = plugin(
            "caller",
            json!([{"kind":"tools.call","scope":{"type":"named","name":"target.sort"}}]),
        );
        let b = plugin(
            "target",
            json!([{"kind":"tools.register","scope":{"type":"named","name":"sort"}}]),
        );
        assert!(tool(&a, &b, "sort"));
        assert!(!tool(&a, &b, "other"));
        assert!(!tool(&a, &plugin("target", json!([])), "sort"));
        assert!(!tool(&plugin("caller", json!([])), &b, "sort"));
    }
    #[test]
    fn private_or_other_profile_does_not_match() {
        let p = plugin(
            "scope",
            json!([{"kind":"browser.read","scope":{"type":"browser","window":"current","profile":"work","private":false}},{"kind":"browser.mutate","scope":{"type":"browser","window":"current","profile":"work","private":true}}]),
        );
        let scope = ("one".into(), "work".into());
        assert!(browser(&p, CapabilityKind::BrowserRead, &scope));
        assert!(!browser(&p, CapabilityKind::BrowserMutate, &scope));
        assert!(!browser(
            &p,
            CapabilityKind::BrowserRead,
            &("one".into(), "home".into())
        ));
    }
}
