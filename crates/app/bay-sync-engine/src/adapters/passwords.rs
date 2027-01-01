//! A space's saved passwords (adapters.ts passwordsAdapter), one record a site and username. They're Chrome's: read from
//! its file, changed through it. Turning sync off never deletes one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::scope::{Adapter, Extraction};
use bay_engine_api::calls::{PasswordsAdd, PasswordsRemove};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};

use super::text;
use crate::host::{Host, ask, on_store};

const PREFIX: &str = "pw:";

/// How often the passwords are read when nobody asked.
const READ_INTERVAL_MS: i64 = 30_000;

/// How applying waits for Chrome to write them, which it says nothing about: this many reads, this far apart, and how
/// long reads stay quiet when Chrome hasn't caught up by then.
const WRITE_CHECKS: u32 = 20;
const WRITE_CHECK_GAP_MS: u64 = 250;
const QUIET_AFTER_MS: i64 = 30_000;

/// A saved password as Chrome has it: its site (a realm or an address) and when it was saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedLogin {
    pub origin: String,
    pub username: String,
    pub password: String,
    pub created: i64,
}

/// What's kept of a space's passwords between cycles.
#[derive(Default)]
pub struct PasswordsState {
    last_read: i64,
    quiet_until: i64,
    created: HashMap<String, i64>,
}

pub struct PasswordsAdapter {
    pub host: Arc<dyn Host>,
    pub space: String,
    /// Read them now, whenever the last read was: the person asked to sync.
    pub forced: bool,
    pub state: Arc<Mutex<PasswordsState>>,
}

/// A login's site alone: "https://bank.example", from its realm or address; none for an app's or a sign-in realm's.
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

type Logins = IndexMap<String, (Value, i64)>;

impl PasswordsAdapter {
    fn profile(&self) -> Option<String> {
        let space = self.space.clone();
        on_store(&self.host, move |b| b.engine_profile(&space))
    }

    fn read(&self, profile: &str) -> Option<Logins> {
        let logins = self.host.logins(profile)?;
        Some(
            logins
                .iter()
                .filter_map(|login| {
                    let origin = origin_of(&login.origin)?;
                    let record = json!({ "o": origin, "u": login.username, "p": login.password });
                    Some((key_of(origin, &login.username), (record, login.created)))
                })
                .collect(),
        )
    }

    fn state(&self) -> std::sync::MutexGuard<'_, PasswordsState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn password(record: Option<&Value>) -> Option<&str> {
    record?.get("p")?.as_str()
}

impl Adapter for PasswordsAdapter {
    fn prefix(&self) -> &str {
        PREFIX
    }

    fn extract(&mut self, _base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let now = self.host.now();
        {
            let state = self.state();
            if now < state.quiet_until || (now - state.last_read < READ_INTERVAL_MS && !self.forced)
            {
                return None;
            }
        }
        let logins = self.read(&self.profile()?)?;
        let mut state = self.state();
        state.last_read = now;
        state.created = logins
            .iter()
            .map(|(key, (_, created))| (key.clone(), *created))
            .collect();
        Some(Extraction {
            values: logins
                .into_iter()
                .map(|(key, (record, _))| (key, record))
                .collect(),
            ignore: None,
        })
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        let key = key_of(&text(value, "o")?, &text(value, "u")?);
        self.state()
            .created
            .get(&key)
            .copied()
            .filter(|at| *at != 0)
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
        let mut ok = true;
        let mut applying = IndexSet::new();
        for key in changed {
            let Some((origin, username)) = key[PREFIX.len()..].split_once('\n') else {
                continue;
            };
            let have = local.get(key).map(|(record, _)| record);
            // One changed here since it last synced stays: the next cycle publishes it.
            if password(base(key).as_ref()) != password(have) {
                continue;
            }
            let wanted = visible.get(key);
            if have.is_some() && password(wanted) == password(have) {
                continue;
            }
            let replacement = match (wanted, password(wanted)) {
                (None, _) => None,
                (Some(_), Some(password)) if !password.is_empty() => Some(password),
                // Not a whole login, which Chrome would refuse: the one saved here stays.
                (Some(_), _) => continue,
            };
            applying.insert(key);
            let add = |password: &str| {
                let login = PasswordsAdd {
                    origin: origin.to_owned(),
                    username: username.to_owned(),
                    password: password.to_owned().into(),
                };
                ask(&self.host, &profile, login).is_ok()
            };
            // Chrome refuses a second password for a login it has, so the old one goes first, and comes back when the
            // new one isn't taken.
            if have.is_some() {
                let remove = PasswordsRemove {
                    origin: origin.to_owned(),
                    username: username.to_owned(),
                };
                if ask(&self.host, &profile, remove).is_err() {
                    ok = false;
                    continue;
                }
            }
            if let Some(replacement) = replacement
                && !add(replacement)
            {
                ok = false;
                if let Some(old) = password(have)
                    && !add(old)
                {
                    eprintln!("[sync] a saved password couldn't be put back");
                }
            }
        }
        for _ in 0..WRITE_CHECKS {
            let written = self.read(&profile).is_some_and(|now| {
                applying.iter().all(|key| {
                    password(visible.get(*key)) == password(now.get(*key).map(|(record, _)| record))
                })
            });
            if written {
                return ok;
            }
            self.host.pause(WRITE_CHECK_GAP_MS);
        }
        // Chrome hasn't caught up: the next reads would see the old passwords as changes, so they wait a while.
        let quiet = self.host.now() + QUIET_AFTER_MS;
        self.state().quiet_until = quiet;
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
