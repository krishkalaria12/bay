//! Bringing sign-ins along (lib/engineSiteData.ts): a page switching engines takes its site's cookies and storage from
//! the engine it leaves to the one it opens in, so the switch doesn't sign the person out. Each engine keeps its own
//! store; this copies between them in memory, for the tab's space profile and the site's registrable domain, never for a
//! private window or a site whose cookies are blocked.

use std::collections::{BTreeSet, HashMap};

use bay_engine_api::calls::SiteSettings;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The ledger's document, beside the session.
pub const LEDGER_DOC: &str = "engine-sign-ins.json";
const MAX_LEDGER_SITES: usize = 500;
/// The most cookies one carry writes, and the most it removes.
pub const MAX_CARRIED: usize = 1000;
const MAX_STORAGE_CHARS: usize = 2 * 1024 * 1024;

/// A cookie as both engines' stores give and take one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    #[serde(default)]
    pub expires: f64,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What names a stored cookie: two with the same name, domain and path are the same cookie.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CookieName {
    pub name: String,
    pub domain: String,
    pub path: String,
}

pub fn cookie_key(name: &str, domain: &str, path: &str) -> String {
    format!("{name}|{}|{path}", domain.to_lowercase())
}

impl SiteCookie {
    pub fn key(&self) -> String {
        cookie_key(&self.name, &self.domain, &self.path)
    }

    fn same(&self, other: &Self) -> bool {
        self.value == other.value
            && self.expires == other.expires
            && self.secure == other.secure
            && self.http_only == other.http_only
            && self.same_site == other.same_site
    }
}

/// What a carry writes to the engine the page opens in.
#[derive(Debug, PartialEq)]
pub struct CarryPlan {
    pub set: Vec<SiteCookie>,
    pub remove: Vec<CookieName>,
}

/// What a carry from `source` (the engine the page leaves) writes to `target`. The leaving engine's cookies win, since
/// the page was just used there. `known` is the ledger: the cookies both engines had after the site's last carry. One
/// of those the source no longer has was removed there (a sign-out), so it goes from the target too. A cookie only the
/// target ever had is its own, and stays.
pub fn plan_carry(
    source: &[SiteCookie],
    target: &[SiteCookie],
    known: &BTreeSet<String>,
) -> CarryPlan {
    let there: HashMap<String, &SiteCookie> = target.iter().map(|c| (c.key(), c)).collect();
    let source_keys: BTreeSet<String> = source.iter().map(SiteCookie::key).collect();
    let set = source
        .iter()
        .filter(|c| there.get(&c.key()).is_none_or(|t| !t.same(c)))
        .take(MAX_CARRIED)
        .cloned()
        .collect();
    let remove = target
        .iter()
        .filter(|c| known.contains(&c.key()) && !source_keys.contains(&c.key()))
        .take(MAX_CARRIED)
        .map(|c| CookieName {
            name: c.name.clone(),
            domain: c.domain.clone(),
            path: c.path.clone(),
        })
        .collect();
    CarryPlan { set, remove }
}

/// The ledger after a carry, from what `target` holds now: a cookie it refused, or one past the limit, was never in
/// both engines. One still waiting to be removed stays known, for the next carry to remove.
pub fn carried(
    source: &[SiteCookie],
    target: &[SiteCookie],
    known: &BTreeSet<String>,
) -> BTreeSet<String> {
    let source: BTreeSet<String> = source.iter().map(SiteCookie::key).collect();
    target
        .iter()
        .map(SiteCookie::key)
        .filter(|key| source.contains(key) || known.contains(key))
        .collect()
}

/// A site's blocked-cookie setting prevents copying its sign-ins to the other engine.
pub fn cookies_may_carry(site: &SiteSettings) -> bool {
    (site.settings.get("cookies")).is_none_or(|cookies| cookies.value != "block")
}

/// The cookies an engine answered, or None when it couldn't read them.
pub fn cookies_from(answer: Value) -> Option<Vec<SiteCookie>> {
    serde_json::from_value(answer).ok()
}

/// Whether an engine took the cookies: it answers with its counts.
pub fn applied(answer: &Value) -> bool {
    ["set", "rejected", "removed"]
        .iter()
        .all(|key| answer.get(key).is_some_and(Value::is_number))
}

/// The ledger, per profile and site: which cookies both engines had after the site's last carry (names, domains and
/// paths; never a value), so a sign-out carries after a relaunch too. The sites carried most recently are kept.
#[derive(Debug, Default)]
pub struct Ledger {
    sites: IndexMap<String, BTreeSet<String>>,
}

fn ledger_key(profile: &str, site: &str) -> String {
    format!("{profile}|{site}")
}

impl Ledger {
    pub fn read(document: Option<&str>) -> Self {
        let sites = document
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        Self { sites }
    }

    pub fn document(&self) -> String {
        serde_json::to_string(&self.sites).unwrap_or_default()
    }

    pub fn known(&self, profile: &str, site: &str) -> BTreeSet<String> {
        self.sites
            .get(&ledger_key(profile, site))
            .cloned()
            .unwrap_or_default()
    }

    pub fn remember(&mut self, profile: &str, site: &str, known: BTreeSet<String>) {
        let key = ledger_key(profile, site);
        self.sites.shift_remove(&key);
        self.sites.insert(key, known);
        let excess = self.sites.len().saturating_sub(MAX_LEDGER_SITES);
        self.sites.drain(..excess);
    }
}

/// A page's localStorage and sessionStorage entries. Web storage has no store-to-store copy in either engine: they're
/// read by script from the page as it leaves and written into the new one once that has loaded.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct PageStorage {
    pub local: Vec<(String, String)>,
    pub session: Vec<(String, String)>,
}

impl PageStorage {
    pub fn is_empty(&self) -> bool {
        self.local.is_empty() && self.session.is_empty()
    }
}

/// The script that answers with a page's storage, or null when it's too large to carry or unreadable.
pub fn read_storage_script() -> String {
    format!(
        "let s = \"null\"; try {{ const all = JSON.stringify({{ local: Object.entries(localStorage), session: Object.entries(sessionStorage) }}); if (all.length <= {MAX_STORAGE_CHARS}) s = all; }} catch {{}} post(\"result\", s);"
    )
}

/// The entries that script answered.
pub fn storage_from(answer: Option<&str>) -> Option<PageStorage> {
    serde_json::from_str(answer?).ok()
}

/// The script that writes carried entries into the new page's storage, leaving its other keys alone.
pub fn write_storage_script(storage: &PageStorage) -> String {
    let (local, session) = (json!(storage.local), json!(storage.session));
    format!(
        "(() => {{ const put = (area, entries) => {{ try {{ for (const [k, v] of entries) if (area.getItem(k) !== v) area.setItem(k, v); }} catch {{}} }}; try {{ put(localStorage, {local}); }} catch {{}} try {{ put(sessionStorage, {session}); }} catch {{}} }})()"
    )
}
