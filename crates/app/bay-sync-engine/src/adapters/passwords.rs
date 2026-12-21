//! A space's saved passwords (adapters.ts passwordsAdapter), one record a site and username.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::scope::{Adapter, Extraction};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{extraction, from_val};
use crate::host::{Host, on_store};

const PREFIX: &str = "pw:";
const READ_INTERVAL_MS: i64 = 30_000;
const WRITE_CHECKS: u32 = 20;
const WRITE_CHECK_GAP_MS: u64 = 250;
const QUIET_AFTER_MS: i64 = 30_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedLogin {
    pub origin: String,
    pub username: String,
    pub password: String,
    pub created: i64,
}

#[derive(Clone, Serialize, Deserialize)]
struct LoginRecord {
    o: String,
    u: String,
    p: String,
}

#[derive(Default)]
pub struct PasswordsState {
    last_read: i64,
    quiet_until: i64,
    created: HashMap<String, i64>,
}

pub struct PasswordsAdapter {
    pub host: Arc<dyn Host>,
    pub space: String,
    pub forced: bool,
    pub state: Arc<Mutex<PasswordsState>>,
}

fn origin_of(origin: &str) -> Option<&str> {
    let origin = origin.strip_suffix('/').unwrap_or(origin);
    let host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    (!host.is_empty() && !host.contains(|c: char| c == '/' || c.is_whitespace())).then_some(origin)
}

fn key_of(origin: &str, username: &str) -> String {
    format!("{PREFIX}{origin}\n{username}")
}

fn password(record: Option<&Value>) -> Option<&str> {
    record?.get("p")?.as_str()
}

type Logins = IndexMap<String, (LoginRecord, i64)>;

impl PasswordsAdapter {
    fn profile(&self) -> Option<String> {
        let space = self.space.clone();
        on_store(&self.host, move |b| b.engine_profile(&space))
    }

    fn read(&self, profile: &str) -> Option<Logins> {
        Some(
            self.host
                .logins(profile)?
                .into_iter()
                .filter_map(|login| {
                    let origin = origin_of(&login.origin)?.to_owned();
                    let key = key_of(&origin, &login.username);
                    let rec = LoginRecord {
                        o: origin,
                        u: login.username,
                        p: login.password,
                    };
                    Some((key, (rec, login.created)))
                })
                .collect(),
        )
    }

    fn state(&self) -> std::sync::MutexGuard<'_, PasswordsState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Adapter for PasswordsAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let now = self.host.now();
        {
            let s = self.state();
            if now < s.quiet_until || (now - s.last_read < READ_INTERVAL_MS && !self.forced) {
                return None;
            }
        }
        let logins = self.read(&self.profile()?)?;
        let mut s = self.state();
        s.last_read = now;
        s.created = logins.iter().map(|(k, (_, at))| (k.clone(), *at)).collect();
        Some(extraction(
            logins
                .into_iter()
                .map(|(k, (r, _))| (k, json!(r)))
                .collect(),
        ))
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        let rec: LoginRecord = from_val(value)?;
        self.state()
            .created
            .get(&key_of(&rec.o, &rec.u))
            .copied()
            .filter(|&at| at != 0)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        let Some(profile) = self.profile() else {
            return false;
        };
        let Some(local) = self.read(&profile) else {
            return false;
        };
        let change = |name: &str, args: Value| {
            self.host
                .engine(name, &profile, args)
                .get("error")
                .is_none()
        };
        let (mut ok, mut applying) = (true, IndexSet::new());
        for key in changed {
            let Some((origin, username)) = key[PREFIX.len()..].split_once('\n') else {
                continue;
            };
            let have = local.get(key).map(|(r, _)| r.p.as_str());
            if password(base(key).as_ref()) != have {
                continue;
            }
            let wanted = visible.get(key);
            if have.is_some() && password(wanted) == have {
                continue;
            }
            applying.insert(key);
            if have.is_some() {
                ok &= change(
                    "nn_passwords_remove",
                    json!({ "origin": origin, "username": username }),
                );
            }
            if let Some(wanted) = wanted {
                ok &= change(
                    "nn_passwords_add",
                    json!({ "origin": wanted.get("o"), "username": wanted.get("u"), "password": wanted.get("p") }),
                );
            }
        }
        for _ in 0..WRITE_CHECKS {
            let written = self.read(&profile).is_some_and(|now| {
                applying
                    .iter()
                    .all(|k| password(visible.get(*k)) == now.get(*k).map(|(r, _)| r.p.as_str()))
            });
            if written {
                return ok;
            }
            self.host.pause(WRITE_CHECK_GAP_MS);
        }
        self.state().quiet_until = self.host.now() + QUIET_AFTER_MS;
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::origin_of;

    #[test]
    fn only_a_sites_own_login_syncs() {
        assert_eq!(
            origin_of("https://bank.example/"),
            Some("https://bank.example")
        );
        assert_eq!(
            origin_of("http://nas.local:8080"),
            Some("http://nas.local:8080")
        );
        for other in [
            "android://x@app",
            "https://a.example/realm",
            "https://",
            "ftp://a",
        ] {
            assert_eq!(origin_of(other), None, "{other}");
        }
    }
}
