//! A local projection of already decrypted, space-specific tab records. Never query a peer as the user types.
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashSet;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{hlc::parse_hlc, scope::ScopeState};
use crate::input::address::is_web_url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTab {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub active_ms: i64,
    #[serde(default)]
    pub percent: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTabs {
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub last_seen_ms: i64,
    pub tabs: Vec<RemoteTab>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncedTabSource {
    pub url: String,
    pub seen_ms: i64,
    pub device_id: String,
    pub name: String,
    pub active_ms: i64,
    pub percent: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncedTabMatch {
    pub space_id: String,
    pub offline: bool,
    pub url: String,
    pub title: String,
    pub sources: Vec<SyncedTabSource>,
}

/// Extra keys are optional on the existing encrypted record. No local entry IDs, text or paragraph data.
pub fn tab_record(url: &str, title: &str, active_ms: i64, percent: i32) -> Value {
    let mut tab = json!({ "u": url, "t": title });
    if active_ms > 0 {
        tab["at"] = json!(active_ms);
    }
    if (1..=98).contains(&percent) {
        tab["r"] = json!(percent);
    }
    tab
}

/// Check the device directory even when a profile still has the last snapshot of a retired device.
pub fn read_tabs(app: &ScopeState, profile: &ScopeState, me: Option<&str>) -> Vec<RemoteTabs> {
    // The app directory is small. A profile can hold tens of thousands of history records.
    app.records
        .iter()
        .filter_map(|(key, directory)| {
            let device = key.strip_prefix("dev:")?;
            if Some(device) == me || device.is_empty() {
                return None;
            }
            let directory = directory.v.as_ref()?;
            let record = profile.records.get(&format!("tabs:{device}"))?;
            let value = record.v.as_ref()?;
            let name = [directory, value]
                .into_iter()
                .filter_map(|record| record.get("n")?.as_str())
                .find(|name| !name.trim().is_empty())?;
            // Older clients only supply the time when the open-tabs list was last changed.
            let written = parse_hlc(&record.h).wall;
            let last_seen_ms = profile
                .seen
                .get(device)
                .copied()
                .unwrap_or_default()
                .max(app.seen.get(device).copied().unwrap_or_default())
                .max(written);
            let tabs: Vec<_> = value
                .get("tabs")?
                .as_array()?
                .iter()
                .filter_map(|tab| {
                    let url = tab.get("u")?.as_str()?;
                    if !is_web_url(url) || tab.get("private").and_then(Value::as_bool) == Some(true)
                    {
                        return None;
                    }
                    Some(RemoteTab {
                        url: url.to_owned(),
                        title: tab
                            .get("t")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        active_ms: tab
                            .get("at")
                            .and_then(Value::as_i64)
                            .filter(|at| *at > 0)
                            .unwrap_or(written),
                        percent: tab
                            .get("r")
                            .and_then(Value::as_i64)
                            .filter(|p| (1..=98).contains(p))
                            .unwrap_or_default() as i32,
                    })
                })
                .collect();
            (!tabs.is_empty()).then_some(RemoteTabs {
                device_id: device.to_owned(),
                name: name.to_owned(),
                last_seen_ms,
                tabs,
            })
        })
        .collect()
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    let first_lo = n[0];
    let first_hi = first_lo.to_ascii_uppercase();
    let last = h.len() - n.len();
    let mut i = 0;
    if first_lo == first_hi {
        while i <= last {
            if h[i] == first_lo && h[i..i + n.len()].eq_ignore_ascii_case(n) {
                return true;
            }
            i += 1;
        }
    } else {
        while i <= last {
            let b = h[i];
            if (b == first_lo || b == first_hi) && h[i..i + n.len()].eq_ignore_ascii_case(n) {
                return true;
            }
            i += 1;
        }
    }
    false
}

#[inline]
fn contains_folded(haystack: &str, needle_lower: &str, needle_is_ascii: bool) -> bool {
    if needle_is_ascii && haystack.is_ascii() {
        contains_ascii_ci(haystack, needle_lower)
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

fn is_canonical_http_url(s: &str) -> bool {
    let rest = if let Some(r) = s.strip_prefix("https://") {
        r
    } else if let Some(r) = s.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let Some(auth_end) = rest.find(['/', '?', '#']) else {
        return false;
    };
    if auth_end == 0 || rest.as_bytes()[auth_end] != b'/' {
        return false;
    }
    let host = &rest[..auth_end];
    let hb = host.as_bytes();
    let mut prev_dot = true;
    let mut last_label_start = 0usize;
    for (i, &b) in hb.iter().enumerate() {
        if b == b'.' {
            if prev_dot || i + 1 == hb.len() {
                return false;
            }
            prev_dot = true;
            last_label_start = i + 1;
        } else if b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' {
            if b == b'-' && (prev_dot || i + 1 == hb.len() || hb[i + 1] == b'.') {
                return false;
            }
            prev_dot = false;
        } else {
            return false;
        }
    }
    if !hb[last_label_start].is_ascii_lowercase()
        || host.split('.').any(|label| label.starts_with("xn--"))
    {
        return false;
    }
    let tail = &rest[auth_end..];
    let (before_hash, fragment) = match tail.find('#') {
        Some(i) => (&tail[..i], Some(&tail[i + 1..])),
        None => (tail, None),
    };
    let (path, query) = match before_hash.find('?') {
        Some(i) => (&before_hash[..i], Some(&before_hash[i + 1..])),
        None => (before_hash, None),
    };
    let pb = path.as_bytes();
    for (i, &b) in pb.iter().enumerate() {
        let ok = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'/' | b'-'
                    | b'.'
                    | b'_'
                    | b'~'
                    | b':'
                    | b'@'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
            );
        if !ok {
            return false;
        }
        if b == b'.' && i > 0 && pb[i - 1] == b'/' {
            return false;
        }
    }
    if let Some(q) = query
        && !q.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'/' | b'?'
                        | b'-'
                        | b'.'
                        | b'_'
                        | b'~'
                        | b':'
                        | b'@'
                        | b'!'
                        | b'$'
                        | b'&'
                        | b'('
                        | b')'
                        | b'*'
                        | b'+'
                        | b','
                        | b';'
                        | b'='
                        | b'%'
                )
        })
    {
        return false;
    }
    if let Some(f) = fragment
        && !f.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'/' | b'?'
                        | b'#'
                        | b'-'
                        | b'.'
                        | b'_'
                        | b'~'
                        | b':'
                        | b'@'
                        | b'!'
                        | b'$'
                        | b'&'
                        | b'\''
                        | b'('
                        | b')'
                        | b'*'
                        | b'+'
                        | b','
                        | b';'
                        | b'='
                        | b'%'
                )
        })
    {
        return false;
    }
    true
}

fn tab_identity_cow(address: &str) -> Option<Cow<'_, str>> {
    if is_canonical_http_url(address) {
        return Some(Cow::Borrowed(address));
    }
    url::Url::parse(address).ok().map(|u| Cow::Owned(u.into()))
}

fn fast_ascii_host(url: &str) -> Option<&str> {
    let rest = if url.len() >= 8 && url.as_bytes()[..8].eq_ignore_ascii_case(b"https://") {
        &url[8..]
    } else if url.len() >= 7 && url.as_bytes()[..7].eq_ignore_ascii_case(b"http://") {
        &url[7..]
    } else {
        return None;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    if host.is_empty() {
        return None;
    }
    let hb = host.as_bytes();
    let mut last_label_start = 0usize;
    for (i, &b) in hb.iter().enumerate() {
        if b == b'.' {
            if i + 1 == hb.len() {
                return None;
            }
            last_label_start = i + 1;
        } else if !(b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
    }
    if !hb[last_label_start].is_ascii_alphabetic() {
        return None;
    }
    if host
        .split('.')
        .any(|label| label.len() >= 4 && label.as_bytes()[..4].eq_ignore_ascii_case(b"xn--"))
    {
        return None;
    }
    Some(host)
}

fn add_tab_to_groups(
    groups: &mut IndexMap<String, SyncedTabMatch>,
    id: Cow<'_, str>,
    device: &RemoteTabs,
    tab: &RemoteTab,
    now_ms: i64,
    reading: bool,
) {
    let group = if let Some(group) = groups.get_mut(id.as_ref()) {
        group
    } else {
        groups
            .entry(id.into_owned())
            .or_insert_with(|| SyncedTabMatch {
                space_id: String::new(),
                offline: false,
                url: tab.url.clone(),
                title: tab.title.clone(),
                sources: Vec::new(),
            })
    };
    let active_ms = tab.active_ms.clamp(0, now_ms.max(0));
    let source = SyncedTabSource {
        url: tab.url.clone(),
        seen_ms: device.last_seen_ms.min(now_ms),
        device_id: device.device_id.clone(),
        name: device.name.clone(),
        active_ms,
        percent: if reading && (1..=98).contains(&tab.percent) {
            tab.percent
        } else {
            0
        },
    };
    if group.sources.iter().all(|s| active_ms > s.active_ms) {
        group.title.clone_from(&tab.title);
        group.url.clone_from(&tab.url);
    }
    if let Some(previous) = group
        .sources
        .iter_mut()
        .find(|s| s.device_id == source.device_id)
    {
        if active_ms > previous.active_ms {
            *previous = source;
        }
    } else {
        group.sources.push(source);
    }
}

fn finalize_groups(groups: IndexMap<String, SyncedTabMatch>) -> Vec<SyncedTabMatch> {
    groups
        .into_values()
        .map(|mut group| {
            group.sources.sort_by_key(|s| Reverse(s.active_ms));
            if group.title.trim().is_empty() {
                group.title.clone_from(&group.url)
            }
            group
        })
        .collect()
}

/// Fast ASCII authority slice for non-special `http(s)` URLs (skips punycode/port/credential cases).
#[inline]
fn quick_ascii_authority(url: &str) -> Option<&str> {
    let rest = if url.len() >= 8 && url.as_bytes()[..8].eq_ignore_ascii_case(b"https://") {
        &url[8..]
    } else if url.len() >= 7 && url.as_bytes()[..7].eq_ignore_ascii_case(b"http://") {
        &url[7..]
    } else {
        return None;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    if host.is_empty() || !host.is_ascii() || host.contains([':', '@', '%', '\\', '[', ']']) {
        return None;
    }
    Some(host)
}

#[derive(Clone, Copy)]
struct SourceRef<'a> {
    device: &'a RemoteTabs,
    tab: &'a RemoteTab,
    active_ms: i64,
}

struct GroupRef<'a> {
    winner: SourceRef<'a>,
    max_active_ms: i64,
    first: SourceRef<'a>,
    more: Vec<SourceRef<'a>>,
}

impl<'a> GroupRef<'a> {
    fn new(src: SourceRef<'a>) -> Self {
        Self {
            winner: src,
            max_active_ms: src.active_ms,
            first: src,
            more: Vec::new(),
        }
    }

    fn push(&mut self, src: SourceRef<'a>) {
        if src.active_ms > self.max_active_ms {
            self.winner = src;
            self.max_active_ms = src.active_ms;
        }
        if self.first.device.device_id == src.device.device_id {
            if src.active_ms > self.first.active_ms {
                self.first = src;
            }
            return;
        }
        if let Some(prev) = self
            .more
            .iter_mut()
            .find(|s| s.device.device_id == src.device.device_id)
        {
            if src.active_ms > prev.active_ms {
                *prev = src;
            }
        } else {
            self.more.push(src);
        }
    }

    fn display_title(&self) -> &'a str {
        if self.winner.tab.title.trim().is_empty() {
            &self.winner.tab.url
        } else {
            &self.winner.tab.title
        }
    }

    fn matches(&self, words: &[(&str, bool)]) -> bool {
        let title = self.display_title();
        words.iter().all(|&(word, is_ascii)| {
            contains_folded(&self.winner.tab.url, word, is_ascii)
                || contains_folded(title, word, is_ascii)
                || contains_folded(&self.first.device.name, word, is_ascii)
                || self
                    .more
                    .iter()
                    .any(|s| contains_folded(&s.device.name, word, is_ascii))
        })
    }

    fn materialize(self, now_ms: i64, reading: bool) -> SyncedTabMatch {
        let to_source = |s: SourceRef<'a>| SyncedTabSource {
            url: s.tab.url.clone(),
            seen_ms: s.device.last_seen_ms.min(now_ms),
            device_id: s.device.device_id.clone(),
            name: s.device.name.clone(),
            active_ms: s.active_ms,
            percent: if reading && (1..=98).contains(&s.tab.percent) {
                s.tab.percent
            } else {
                0
            },
        };
        let mut sources = Vec::with_capacity(1 + self.more.len());
        sources.push(to_source(self.first));
        sources.extend(self.more.into_iter().map(to_source));
        sources.sort_by_key(|s| Reverse(s.active_ms));
        let title = if self.winner.tab.title.trim().is_empty() {
            self.winner.tab.url.clone()
        } else {
            self.winner.tab.title.clone()
        };
        SyncedTabMatch {
            space_id: String::new(),
            offline: false,
            url: self.winner.tab.url.clone(),
            title,
            sources,
        }
    }
}

/// Allow cached results offline, but drop peers silent for a full history window. Keep query strings and
/// fragments distinct: two chapters or accounts can share the same path.
pub fn tab_matches(
    devices: &[RemoteTabs],
    query: &str,
    now_ms: i64,
    reading: bool,
) -> Vec<SyncedTabMatch> {
    let lower = query.to_lowercase();
    let words: Vec<(&str, bool)> = lower
        .split_whitespace()
        .map(|w| (w, w.is_ascii()))
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let active: Vec<&RemoteTabs> = devices
        .iter()
        .filter(|device| {
            device.last_seen_ms > 0
                && now_ms.saturating_sub(device.last_seen_ms)
                    <= super::phone::adapters::HISTORY_WINDOW_MS
        })
        .collect();
    if active.is_empty() {
        return Vec::new();
    }
    let clamped_now = now_ms.max(0);
    // Words that appear in no active device's name must all appear in the winning tab's `(url, title)`.
    let required_on_tab: Vec<(&str, bool)> = words
        .iter()
        .copied()
        .filter(|&(word, is_ascii)| {
            !active
                .iter()
                .any(|device| contains_folded(&device.name, word, is_ascii))
        })
        .collect();

    if !required_on_tab.is_empty() {
        let mut seed_identities: HashSet<Cow<'_, str>> = HashSet::new();
        let mut seed_hosts: HashSet<String> = HashSet::new();
        let mut scan_all_hosts = false;
        for &device in &active {
            for tab in &device.tabs {
                let matches_required = required_on_tab.iter().all(|&(word, is_ascii)| {
                    contains_folded(&tab.url, word, is_ascii)
                        || contains_folded(&tab.title, word, is_ascii)
                });
                if !matches_required {
                    continue;
                }
                let Some(id) = tab_identity_cow(&tab.url) else {
                    continue;
                };
                if !scan_all_hosts {
                    match fast_ascii_host(&id) {
                        Some(host) => {
                            seed_hosts.insert(host.to_ascii_lowercase());
                        }
                        None => scan_all_hosts = true,
                    }
                }
                seed_identities.insert(id);
            }
        }
        if seed_identities.is_empty() {
            return Vec::new();
        }
        let mut groups: IndexMap<Cow<'_, str>, GroupRef<'_>> =
            IndexMap::with_capacity(seed_identities.len());
        for &device in &active {
            for tab in &device.tabs {
                if !scan_all_hosts && let Some(host) = quick_ascii_authority(&tab.url) {
                    let host_matches = if seed_hosts.len() <= 8 {
                        seed_hosts.iter().any(|sh| sh.eq_ignore_ascii_case(host))
                    } else if host.bytes().all(|b| !b.is_ascii_uppercase()) {
                        seed_hosts.contains(host)
                    } else {
                        seed_hosts.contains(&host.to_ascii_lowercase())
                    };
                    if !host_matches {
                        continue;
                    }
                }
                let Some(id) = tab_identity_cow(&tab.url) else {
                    continue;
                };
                if !seed_identities.contains(id.as_ref()) {
                    continue;
                }
                let src = SourceRef {
                    device,
                    tab,
                    active_ms: tab.active_ms.clamp(0, clamped_now),
                };
                if let Some(group) = groups.get_mut(id.as_ref()) {
                    group.push(src);
                } else {
                    groups.insert(id, GroupRef::new(src));
                }
            }
        }
        let mut matched: Vec<GroupRef<'_>> = groups
            .into_values()
            .filter(|group| group.matches(&words))
            .collect();
        matched.sort_by_key(|group| (group.winner.tab.url != query, Reverse(group.max_active_ms)));
        matched.truncate(8);
        return matched
            .into_iter()
            .map(|group| group.materialize(now_ms, reading))
            .collect();
    }

    // All query words match at least one active device name: group by borrowed URL keys
    // and only allocate `SyncedTabMatch` for the final top 8 winners.
    let total_tabs: usize = active.iter().map(|d| d.tabs.len()).sum();
    let mut groups: IndexMap<Cow<'_, str>, GroupRef<'_>> = IndexMap::with_capacity(total_tabs);
    for &device in &active {
        for tab in &device.tabs {
            let Some(id) = tab_identity_cow(&tab.url) else {
                continue;
            };
            let src = SourceRef {
                device,
                tab,
                active_ms: tab.active_ms.clamp(0, clamped_now),
            };
            if let Some(group) = groups.get_mut(id.as_ref()) {
                group.push(src);
            } else {
                groups.insert(id, GroupRef::new(src));
            }
        }
    }
    let mut matched: Vec<GroupRef<'_>> = groups
        .into_values()
        .filter(|group| group.matches(&words))
        .collect();
    matched.sort_by_key(|group| (group.winner.tab.url != query, Reverse(group.max_active_ms)));
    matched.truncate(8);
    matched
        .into_iter()
        .map(|group| group.materialize(now_ms, reading))
        .collect()
}

/// Comparable page identity across devices and local duplicate review. Keep queries and fragments.
pub fn tab_identity(address: &str) -> Option<String> {
    tab_identity_cow(address).map(Cow::into_owned)
}

pub fn space_matches(
    devices: &[RemoteTabs],
    space: &str,
    query: &str,
    now_ms: i64,
    reading: bool,
    offline: bool,
) -> Vec<SyncedTabMatch> {
    let mut rows = tab_matches(devices, query, now_ms, reading);
    for row in &mut rows {
        row.space_id = space.into();
        row.offline = offline;
    }
    rows
}

/// Keep Start compact. The full menu remains available for older snapshots and additional devices.
pub fn start_preview(
    devices: &[RemoteTabs],
    now: i64,
    reading: bool,
) -> (Vec<SyncedTabMatch>, bool) {
    let mut rows = grouped_tabs(devices, now, reading);
    rows.sort_by_key(|row| Reverse(row.sources[0].active_ms));
    let more = rows.len() > 1 || rows.first().is_some_and(|row| row.sources.len() > 1);
    rows.truncate(1);
    rows.retain(|row| now.saturating_sub(row.sources[0].active_ms) <= 86_400_000);
    (rows, more)
}

pub fn grouped_tabs(devices: &[RemoteTabs], now_ms: i64, reading: bool) -> Vec<SyncedTabMatch> {
    let mut groups: IndexMap<String, SyncedTabMatch> = IndexMap::new();
    for device in devices {
        if device.last_seen_ms <= 0
            || now_ms.saturating_sub(device.last_seen_ms)
                > super::phone::adapters::HISTORY_WINDOW_MS
        {
            continue;
        }
        for tab in &device.tabs {
            let Some(id) = tab_identity_cow(&tab.url) else {
                continue;
            };
            add_tab_to_groups(&mut groups, id, device, tab, now_ms, reading);
        }
    }
    finalize_groups(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::{
        hlc::format_hlc,
        phone::engine::{SyncDoc, space_tabs},
        scope::SyncRecord,
    };
    const NOW: i64 = 1_794_830_400_000;

    fn record(device: &str, value: Value) -> SyncRecord {
        SyncRecord {
            h: format_hlc(NOW, 0, device),
            v: Some(value),
            o: (device.into(), 1),
        }
    }

    fn linked() -> SyncDoc {
        let mut doc = SyncDoc::new("local");
        doc.spaces = Some(IndexMap::from([("home".into(), "main".into())]));
        for (id, name) in [("local", "Here"), ("mac", "MacBook"), ("phone", "Phone")] {
            doc.scopes
                .entry("app".into())
                .or_default()
                .records
                .insert(format!("dev:{id}"), record(id, json!({"n": name})));
            doc.scopes.entry("p:main".into()).or_default().records.insert(format!("tabs:{id}"), record(id, json!({
                "n": "Old name", "tabs": [{"u":"https://example.test/", "t":"A chapter"}]
            })));
        }
        doc
    }

    #[test]
    fn handoff_switches_without_navigation_and_only_resumes_into_a_fresh_tab() {
        use crate::reading::ReadingProgress;
        use crate::store::{
            Action,
            model::{create_tab, initial_browser_data},
            reduce,
        };
        use crate::sync::handoff::{HandoffChoice, HandoffOffer};
        let url = "https://example.test/?account=1#chapter";
        let mut doc = linked();
        doc.scopes["p:main"].records["tabs:mac"].v =
            Some(json!({"tabs":[tab_record(url,"Page", NOW, 62)]}));
        let mut data = initial_browser_data(
            create_tab("blank", NOW, "", false, "home"),
            Default::default(),
        );
        data.active_space_id = "home".into();
        data.spaces[0].id = "home".into();
        data.tabs.extend([
            create_tab(
                "query",
                NOW,
                "https://example.test/?account=2#chapter",
                false,
                "home",
            ),
            create_tab(
                "fragment",
                NOW,
                "https://example.test/?account=1#other",
                false,
                "home",
            ),
            create_tab("work", NOW, url, false, "work"),
            create_tab("private", NOW, url, true, "home"),
        ]);
        let review =
            |data: &_, doc: &_| HandoffOffer::review(data, doc, "home", "mac", url, NOW, true);
        let before = review(&data, &doc).unwrap();
        assert!(before.local_id.is_none());
        assert!(
            before
                .action(&before, HandoffChoice::SwitchLocal, "new", NOW)
                .is_none()
        );
        data.tabs.push(create_tab("local", NOW, url, false, "home"));
        let offer = review(&data, &doc).unwrap();
        assert!(
            before
                .action(&offer, HandoffChoice::FromStart, "new", NOW)
                .is_none()
        );
        let reading = ReadingProgress::new(String::new());
        reading.resume_synced("home", "local", url, false, 80);
        let count = data.tabs.len();
        for at in 1..=3 {
            let current = review(&data, &doc).unwrap();
            let action = offer
                .action(&current, HandoffChoice::SwitchLocal, "new", NOW + at)
                .unwrap();
            assert!(matches!(action, Action::ActivateTab { .. }));
            data = reduce(&data, &action).unwrap();
            assert_eq!(data.active_tab_id, "local");
            assert_eq!(data.tabs.len(), count);
        }
        let fresh = review(&data, &doc).unwrap();
        let copy = fresh
            .action(&fresh, HandoffChoice::FromStart, "copy", NOW)
            .unwrap();
        let copied = reduce(&data, &copy).unwrap();
        assert_eq!(copied.tabs.len(), count + 1);
        assert_eq!(copied.active_tab_id, "copy");
        assert_eq!(reading.percent("copy", url, false, true), 0);
        let resumed = fresh
            .action(&fresh, HandoffChoice::Resume, "new", NOW)
            .unwrap();
        let resumed = reduce(&data, &resumed).unwrap();
        reading.resume_synced(
            "home",
            &resumed.active_tab_id,
            url,
            false,
            fresh.source.percent,
        );
        assert_eq!(reading.percent("local", url, false, true), 80);
        assert_eq!(reading.percent("new", url, false, true), 62);

        let disabled = HandoffOffer::review(&data, &doc, "home", "mac", url, NOW, false).unwrap();
        assert_eq!(disabled.source.percent, 0);
        assert!(
            fresh
                .action(&disabled, HandoffChoice::Resume, "new", NOW)
                .is_none()
        );
        data.active_space_id = "elsewhere".into();
        let moved = review(&data, &doc).unwrap();
        assert!(
            fresh
                .action(&moved, HandoffChoice::FromStart, "new", NOW)
                .is_none()
        );
        data.private.showing = true;
        assert!(review(&data, &doc).is_none());
        data.private.showing = false;
        doc.scopes["app"].records["dev:mac"].v = None;
        assert!(review(&data, &doc).is_none());
        assert!(
            data.tabs
                .iter()
                .any(|tab| tab.id == "blank" && tab.url.is_empty())
        );
    }

    #[test]
    fn widget_only_resolves_current_public_rows_in_the_original_space_and_chain() {
        use crate::store::{BrowserSpace, SpaceColor};
        use crate::sync::widget::project;
        let spaces = [BrowserSpace {
            id: "home".into(),
            name: "Home".into(),
            color: SpaceColor::Blue,
            icon: None,
        }];
        let mut doc = linked();
        doc.scopes["p:main"].records["tabs:mac"].v = Some(json!({"tabs":[
            {"u":"https://private.test/", "private":true, "at": NOW},
            {"u":"file:///bad", "at": NOW},
            tab_record("https://example.test/old", "Old", NOW-10, 0),
            tab_record("https://example.test/3", "Third", NOW-3, 0),
            tab_record("https://example.test/2", "Second", NOW-2, 0),
            tab_record("https://example.test/?secret", "First", NOW-1, 62)
        ]}));
        let (groups, _) = project(&doc, &spaces, NOW, true, None);
        assert_eq!(groups.len(), 2);
        let rows = &groups.iter().find(|g| g.device == "MacBook").unwrap().rows;
        assert_eq!(
            rows.iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second", "Third"]
        );
        assert_eq!(rows[0].percent, 62);
        let key = rows[0].key.as_str();
        assert_eq!(key.len(), 64);
        let resolve = |doc: &SyncDoc| project(doc, &spaces, NOW, false, Some(key)).1;
        let target = resolve(&doc).unwrap();
        assert_eq!(target.space_id, "home");
        assert_eq!(target.tab.sources[0].percent, 0);
        assert_eq!(target.tab.sources[0].device_id, "mac");
        assert!(project(&doc, &[], NOW, true, Some(key)).1.is_none());
        assert!(
            project(&doc, &spaces, NOW + 91 * 86_400_000, true, Some(key))
                .1
                .is_none()
        );
        doc.scopes
            .insert("p:other".into(), doc.scopes["p:main"].clone());
        doc.spaces = Some(IndexMap::from([("home".into(), "other".into())]));
        assert!(resolve(&doc).is_none());
        doc.spaces = Some(IndexMap::from([("home".into(), "main".into())]));
        doc.types.tabs = false;
        assert!(resolve(&doc).is_none());
        doc.types.tabs = true;
        doc.device_id = "rejoined".into();
        assert!(resolve(&doc).is_none());
        doc.device_id = "local".into();
        doc.scopes["app"].records["dev:mac"].v = None;
        assert!(resolve(&doc).is_none());
        doc.scopes["app"].records["dev:mac"].v = Some(json!({"n":"MacBook"}));
        doc.scopes["p:main"].records["tabs:mac"].v = None;
        assert!(resolve(&doc).is_none());
    }

    #[test]
    fn legacy_snapshots_are_local_to_the_linked_space_and_retired_devices_disappear() {
        let mut doc = linked();
        let rows = tab_matches(&space_tabs(&doc, "home"), "chap mac", NOW, true);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sources.len(), 2);
        assert_eq!(rows[0].sources[0].name, "MacBook");
        assert_eq!(rows[0].sources[0].active_ms, NOW);
        assert_eq!(rows[0].sources[0].percent, 0);
        assert!(space_tabs(&doc, "work").is_empty());
        doc.scopes["app"].records["dev:mac"].v = None;
        let tabs = space_tabs(&doc, "home");
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].device_id, "phone");
        assert!(tab_matches(&tabs, "chapter", NOW + 91 * 86_400_000, true).is_empty());
        doc.types.tabs = false;
        assert!(space_tabs(&doc, "home").is_empty());
    }

    #[test]
    fn desktop_start_previews_one_page_and_exposes_the_rest_without_a_query() {
        let mut tabs = space_tabs(&linked(), "home");
        assert_eq!(start_preview(&[], NOW, true), (vec![], false));
        assert!(!start_preview(&tabs[..1], NOW, true).1);
        let mut tablet = tabs[0].clone();
        tablet.device_id = "tablet".into();
        tablet.tabs[0].url = "https://tablet.example/".into();
        tablet.tabs[0].active_ms = NOW + 1;
        tabs.push(tablet);
        let (rows, more) = start_preview(&tabs, NOW + 1, true);
        assert!(more);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sources[0].device_id, "tablet");
        assert!(
            start_preview(&tabs, NOW + 2 * 86_400_000, true)
                .0
                .is_empty()
        );
    }

    #[test]
    fn an_exact_url_remains_openable_when_many_newer_paths_share_its_prefix() {
        let mut tabs = space_tabs(&linked(), "home");
        tabs[0].tabs.extend((1..=12).map(|n| RemoteTab {
            url: format!("https://example.test/{n}"),
            title: n.to_string(),
            active_ms: NOW + n,
            percent: 0,
        }));
        let rows = tab_matches(&tabs, "https://example.test/", NOW + 12, true);
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[0].url, "https://example.test/");
        assert_eq!(rows[1].url, "https://example.test/12");
        assert!(tab_matches(&tabs, "   ", NOW, true).is_empty());
    }

    #[test]
    fn newest_per_device_keeps_resume_choices_and_distinct_fragments() {
        let mut doc = linked();
        doc.scopes["p:main"].records["tabs:phone"].v = Some(json!({"tabs":[
            tab_record("https://EXAMPLE.test", "Same", NOW - 5, 36),
            tab_record("https://example.test/", "Older", NOW - 10, 18),
            tab_record("https://example.test/#next", "Next", NOW - 20, 60),
            {"u":"javascript:bad()"}, {"u":"https://name:pw@example.test"},
            {"u":"https://private.test/", "private": true}
        ]}));
        let tabs = space_tabs(&doc, "home");
        let rows = tab_matches(&tabs, "phone", NOW, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].url, "https://example.test/");
        assert_eq!(rows[0].sources.len(), 2);
        assert_eq!(rows[0].sources[1].percent, 36);
        assert_eq!(rows[1].url, "https://example.test/#next");
        assert_eq!(rows[1].sources[0].percent, 60);
        assert!(
            tab_matches(&tabs, "phone", NOW, false)
                .iter()
                .flat_map(|row| &row.sources)
                .all(|source| source.percent == 0)
        );
    }

    #[test]
    fn fast_tab_identity_matches_whatwg_url_parse() {
        let urls = [
            "https://example.com/",
            "https://example.com",
            "https://EXAMPLE.com/",
            "http://example.com/a/b/c?x=1&y=2#frag",
            "https://sub.example.co.uk/path:1/@user/item?a=b&c=%20#top",
            "https://example.com/a/../b",
            "https://example.com/a/./b",
            "https://example.com/a/%2e%2e/b",
            "https://example.com/?q=a'b",
            "https://example.com/?q=a b",
            "https://example.com?a=1/2",
            "https://example.com:443/path",
            "https://127.0.0.1/path",
            "https://0x7f.1/path",
            "https://xn--mnchen-3ya.de/path",
            "https://café.example/東京",
            "https://foo-.example.com/",
            "not a url",
            "javascript:void(0)",
        ];
        for url in urls {
            assert_eq!(
                tab_identity(url),
                url::Url::parse(url).ok().map(String::from),
                "identity mismatch for {url}"
            );
        }
    }

    #[test]
    fn prefiltered_tab_matches_preserve_cross_device_overrides_and_unicode() {
        fn reference_tab_matches(
            devices: &[RemoteTabs],
            query: &str,
            now_ms: i64,
            reading: bool,
        ) -> Vec<SyncedTabMatch> {
            let lower = query.to_lowercase();
            let words: Vec<_> = lower.split_whitespace().collect();
            if words.is_empty() {
                return Vec::new();
            }
            let mut results = grouped_tabs(devices, now_ms, reading);
            results.retain(|group| {
                let mut haystack = format!("{} {}", group.url, group.title).to_lowercase();
                for source in &group.sources {
                    haystack.push(' ');
                    haystack.push_str(&source.name.to_lowercase());
                }
                words.iter().all(|word| haystack.contains(word))
            });
            results.sort_by_key(|group| (group.url != query, Reverse(group.sources[0].active_ms)));
            results.truncate(8);
            results
        }

        let devices = vec![
            RemoteTabs {
                device_id: "mac".into(),
                name: "MacBook Pro".into(),
                last_seen_ms: NOW,
                tabs: vec![
                    // Older title on Mac matches "stale", newer title on Phone overrides it to "Fresh Chapter"
                    RemoteTab {
                        url: "https://EXAMPLE.test".into(),
                        title: "Stale Title".into(),
                        active_ms: NOW - 100,
                        percent: 20,
                    },
                    RemoteTab {
                        url: "https://café.example/東京".into(),
                        title: "Café 東京 Guide".into(),
                        active_ms: NOW - 50,
                        percent: 40,
                    },
                    RemoteTab {
                        url: "https://example.com:443/port".into(),
                        title: "Default Port Page".into(),
                        active_ms: NOW - 10,
                        percent: 0,
                    },
                ],
            },
            RemoteTabs {
                device_id: "phone".into(),
                name: "iPhone".into(),
                last_seen_ms: NOW,
                tabs: vec![
                    RemoteTab {
                        url: "https://example.test/".into(),
                        title: "Fresh Chapter".into(),
                        active_ms: NOW - 20,
                        percent: 65,
                    },
                    RemoteTab {
                        url: "https://example.com/port".into(),
                        title: "Older Port Copy".into(),
                        active_ms: NOW - 80,
                        percent: 12,
                    },
                ],
            },
        ];

        for query in [
            "fresh macbook",
            "stale",
            "stale macbook",
            "iphone",
            "macbook iphone",
            "café 東京",
            "CAFE",
            "port iphone",
            "https://example.test/",
            "nonexistent",
            "   ",
        ] {
            assert_eq!(
                tab_matches(&devices, query, NOW, true),
                reference_tab_matches(&devices, query, NOW, true),
                "mismatch for query {query:?}"
            );
        }
    }
}
