//! Session-only credentials. The UI and CLI independently derive the same short
//! fingerprint. Neither the display name nor the fingerprint authenticates a client.
use super::{ControlError, Request, check_client_protocol, find_method};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const MAX_KEYS: usize = 32;
const WAIT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Control,
}

impl Access {
    // New methods require control until reviewed. In particular "mutates: false"
    // includes capabilities (DevTools), launching Finder and plugin operations.
    fn allows(self, method: &str) -> bool {
        self == Self::Control
            || (matches!(
                method,
                "ping"
                    | "methods"
                    | "events.list"
                    | "events.subscribe"
                    | "workspace.get"
                    | "windows.list"
                    | "spaces.list"
                    | "tabs.list"
                    | "tabs.pinned"
                    | "groups.list"
                    | "folders.list"
                    | "splits.list"
                    | "peeks.list"
                    | "commands.list"
                    | "bookmarks.list"
                    | "history.search"
                    | "downloads.list"
                    | "closed.list"
                    | "settings.get"
                    | "settings.schema"
                    | "search.list"
                    | "media.list"
                    | "extensions.list"
            ) && find_method(method).is_some_and(|spec| !spec.mutates))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key([u8; 32]);

impl Key {
    fn parse(params: &Value) -> Result<Self, ControlError> {
        let value = params["token"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or_else(unauthorized)?;
        Ok(Self(Sha256::digest(value.as_bytes()).into()))
    }

    pub fn code(self) -> String {
        hex::encode(&self.0[..6])
    }
}

fn unauthorized() -> ControlError {
    ControlError::new(
        "unauthorized",
        "Pair this client in Bay Settings → Extensions & Apps. Run bay pair and approve the matching code.",
    )
}

#[derive(Default)]
pub struct Approvals {
    waiting: Vec<(Key, Instant)>,
    approved: HashMap<Key, Access>,
    sessions: HashMap<u64, Key>,
}

impl Approvals {
    pub fn waiting(&self, now: Instant) -> impl Iterator<Item = Key> + '_ {
        self.waiting
            .iter()
            .filter(move |(_, until)| *until > now)
            .map(|(key, _)| *key)
    }

    pub fn approved(&self) -> impl Iterator<Item = (Key, Access)> + '_ {
        self.approved.iter().map(|(&key, &access)| (key, access))
    }

    pub fn decide(&mut self, key: Key, access: Option<Access>, now: Instant) -> bool {
        let Some(index) = self
            .waiting
            .iter()
            .position(|&(k, until)| k == key && until > now)
        else {
            return false;
        };
        self.waiting.remove(index);
        if let Some(access) = access {
            self.approved.insert(key, access);
        }
        true
    }

    pub fn revoke(&mut self, key: Key) -> Option<(Access, Vec<u64>)> {
        let access = self.approved.remove(&key)?;
        let mut connections = Vec::new();
        self.sessions.retain(|&id, owner| {
            if *owner == key {
                connections.push(id);
                false
            } else {
                true
            }
        });
        Some((access, connections))
    }

    pub fn disconnect(&mut self, id: u64) {
        self.sessions.remove(&id);
    }

    /// Only a successful hello binds a grant. Pairing never authenticates the
    /// requesting connection. No request waits to run after the user approves.
    pub fn authorize(
        &mut self,
        id: u64,
        request: &Request,
        now: Instant,
    ) -> Result<Option<Key>, ControlError> {
        if let Some(access) = self
            .sessions
            .get(&id)
            .and_then(|key| self.approved.get(key))
        {
            if matches!(request.method.as_str(), "hello" | "pair") {
                return Err(ControlError::refused(
                    "This connection is already authenticated.",
                ));
            }
            return if access.allows(&request.method) {
                Ok(None)
            } else {
                Err(ControlError::refused(
                    "This client has read access only. Pair a new client for control.",
                ))
            };
        }
        match request.method.as_str() {
            "pair" => {
                let key = Key::parse(&request.params)?;
                self.waiting.retain(|(_, until)| *until > now);
                if self.approved.contains_key(&key)
                    || self.waiting.iter().any(|(k, _)| *k == key)
                    || self.waiting.len() + self.approved.len() >= MAX_KEYS
                {
                    return Err(ControlError::refused(
                        "Already paired or too many clients. Check Bay Settings.",
                    ));
                }
                self.waiting.push((key, now + WAIT));
                Ok(Some(key))
            }
            "hello" => {
                check_client_protocol(&request.params, env!("CARGO_PKG_VERSION"))?;
                let key = Key::parse(&request.params)?;
                if self.waiting(now).any(|pending| pending == key) {
                    return Err(ControlError::new(
                        "pending",
                        "Waiting for approval in Bay Settings.",
                    ));
                }
                if !self.approved.contains_key(&key) {
                    return Err(unauthorized());
                }
                self.sessions.insert(id, key);
                Ok(None)
            }
            _ => Err(unauthorized()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(method: &str, byte: &str) -> Request {
        Request {
            id: json!(1),
            method: method.into(),
            params: json!({
                "caller": {"name":"bay","app":"/Applications/Bay.app"},
                "token": byte.repeat(64), "scope":"control"
            }),
        }
    }

    #[test]
    fn pairing_requires_a_matching_key_and_a_fresh_hello() {
        let now = Instant::now();
        let mut a = Approvals::default();
        for method in [
            "hello",
            "tabs.list",
            "control.devtoolsEndpoint",
            "plugins.run",
            "events.subscribe",
        ] {
            assert_eq!(
                a.authorize(1, &request(method, "a"), now)
                    .err()
                    .unwrap()
                    .code,
                "unauthorized"
            );
        }
        let key = a.authorize(1, &request("pair", "a"), now).unwrap().unwrap();
        assert_eq!(key.code(), "ffe054fe7ae0");
        assert!(a.authorize(1, &request("hello", "a"), now).is_err());
        assert!(a.decide(key, Some(Access::Read), now));
        assert!(!a.decide(key, Some(Access::Control), now));
        assert!(a.authorize(1, &request("tabs.list", "a"), now).is_err());
        assert!(a.authorize(1, &request("hello", "b"), now).is_err());
        a.authorize(1, &request("hello", "a"), now).unwrap();
        for method in ["tabs.list", "history.search", "events.subscribe"] {
            a.authorize(1, &request(method, "a"), now).unwrap();
        }
        for method in [
            "hello",
            "apply",
            "commands.run",
            "control.devtoolsEndpoint",
            "plugins.run",
            "plugins.list",
            "downloads.reveal",
            "scripts.apply",
            "new.method",
        ] {
            assert_eq!(
                a.authorize(1, &request(method, "b"), now)
                    .err()
                    .unwrap()
                    .code,
                "refused"
            );
        }
        for method in super::super::method_catalog().iter().filter(|m| m.mutates) {
            assert!(!Access::Read.allows(method.name));
        }
        a.disconnect(1);
        assert!(a.authorize(1, &request("tabs.list", "a"), now).is_err());
    }

    #[test]
    fn deny_expiry_and_shutdown_invalidate_grants() {
        let now = Instant::now();
        let mut a = Approvals::default();
        let pair = request("pair", "a");
        let key = a.authorize(1, &pair, now).unwrap().unwrap();
        assert!(!a.decide(key, Some(Access::Control), now + WAIT));
        let later = now + WAIT;
        a.authorize(1, &pair, later).unwrap();
        assert!(a.decide(key, None, later));
        assert!(a.authorize(1, &request("hello", "a"), later).is_err());
        a.authorize(1, &pair, later).unwrap();
        assert!(a.decide(key, Some(Access::Control), later));
        a.authorize(2, &request("hello", "a"), later).unwrap();
        a.authorize(2, &request("control.devtoolsEndpoint", "a"), later)
            .unwrap();
        let other = a
            .authorize(3, &request("pair", "b"), later)
            .unwrap()
            .unwrap();
        assert!(a.decide(other, Some(Access::Read), later));
        a.authorize(3, &request("hello", "b"), later).unwrap();
        assert_eq!(a.revoke(key), Some((Access::Control, vec![2])));
        assert!(a.authorize(2, &request("tabs.list", "a"), later).is_err());
        assert!(a.authorize(2, &request("hello", "a"), later).is_err());
        a.authorize(3, &request("tabs.list", "b"), later).unwrap();
        a = Approvals::default();
        assert!(a.authorize(3, &request("hello", "b"), later).is_err());
    }
}
