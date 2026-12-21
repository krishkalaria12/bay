//! Shared serde wire DTOs and tiny helpers used across all import readers.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_with::skip_serializing_none;
use zeroize::Zeroizing;

pub(crate) fn to_value<T: Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("serializing wire DTO")
}

pub(crate) fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}

pub(crate) fn is_web_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

pub(crate) fn non_empty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn rgb_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// A card number with spaces and dashes stripped: 12 to 19 ASCII digits, or `None`.
pub(crate) fn card_digits_bytes(plain: &[u8]) -> Option<crate::Plain> {
    if !plain
        .iter()
        .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-'))
    {
        return None;
    }
    let digits: crate::Plain =
        Zeroizing::new(plain.iter().copied().filter(u8::is_ascii_digit).collect());
    (12..=19).contains(&digits.len()).then_some(digits)
}

#[skip_serializing_none]
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BookmarkNode {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub title: String,
    pub url: Option<String>,
    pub page_title: Option<String>,
    pub role: Option<&'static str>,
    pub date_added: Option<f64>,
    pub children: Option<Vec<BookmarkNode>>,
}

impl BookmarkNode {
    pub fn folder(title: impl Into<String>) -> Self {
        Self {
            kind: "folder",
            title: title.into(),
            children: Some(Vec::new()),
            ..Self::default()
        }
    }

    pub fn url(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            kind: "url",
            title: title.into(),
            url: Some(url.into()),
            ..Self::default()
        }
    }

    pub fn children_mut(&mut self) -> &mut Vec<BookmarkNode> {
        self.children.get_or_insert_with(Vec::new)
    }

    pub fn link_count(&self) -> u64 {
        if self.kind == "url" {
            1
        } else {
            self.children
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(Self::link_count)
                .sum()
        }
    }
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: i64,
    pub last_visit: f64,
    pub typed_count: Option<i32>,
}

#[skip_serializing_none]
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Credential {
    pub url: String,
    pub username: String,
    pub password: String,
    pub title: Option<String>,
    pub note: Option<String>,
    pub realm: Option<String>,
    pub http_auth: Option<bool>,
    pub otp_auth: Option<String>,
    pub created: Option<f64>,
    pub last_used: Option<f64>,
    pub times_used: Option<i64>,
}

#[skip_serializing_none]
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub window_index: usize,
    pub active: bool,
    pub custom_title: Option<String>,
    pub group_id: Option<String>,
    pub last_active: Option<Value>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TabGroup {
    pub id: String,
    pub title: String,
    pub color: String,
    pub collapsed: bool,
}

#[derive(Serialize)]
pub(crate) struct TabsPayload {
    pub tabs: Vec<Tab>,
    pub groups: Vec<TabGroup>,
}

#[skip_serializing_none]
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Space {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub pinned: Vec<BookmarkNode>,
    pub tabs: Vec<Tab>,
    pub favorites: Option<Vec<Tab>>,
    pub emoji: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub colors: Option<Vec<String>>,
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpaceSummary {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub emoji: Option<String>,
    pub icon: Option<String>,
    pub pinned_count: u64,
    pub tab_count: usize,
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Profile {
    pub id: String,
    pub name: String,
    pub path: String,
    pub email: Option<String>,
    pub color: Option<String>,
    pub avatar_path: Option<String>,
    pub is_default: bool,
    pub available: Vec<String>,
    pub spaces: Option<Vec<SpaceSummary>>,
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrowserSource {
    pub id: String,
    pub name: String,
    pub family: &'static str,
    pub app_path: Option<String>,
    pub requires_export: bool,
    pub needs_keychain: bool,
    pub needs_full_disk_access: Option<bool>,
    pub profiles: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledApp {
    pub id: &'static str,
    pub name: &'static str,
    pub app_path: String,
}

#[skip_serializing_none]
#[derive(Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Address {
    pub name: Option<String>,
    pub organization: Option<String>,
    pub street: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Card {
    pub number: Value,
    pub name: Option<String>,
    pub exp_month: Option<i64>,
    pub exp_year: Option<i64>,
    pub nickname: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartitionKey {
    pub top_level_site: String,
    pub cross_site: bool,
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Cookie {
    pub domain: String,
    pub name: String,
    pub value: Value,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: &'static str,
    pub priority: &'static str,
    pub source_scheme: &'static str,
    pub source_port: i64,
    pub partition_key: Option<PartitionKey>,
    pub expires: Option<f64>,
    pub created: Option<f64>,
    pub last_access: Option<f64>,
}

#[derive(Serialize)]
pub(crate) struct ExtensionCompat {
    pub status: &'static str,
    pub reasons: Vec<String>,
}

#[skip_serializing_none]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub web_store_url: Option<String>,
    pub path: Option<String>,
    pub enabled: bool,
    pub pinned: bool,
    pub source: &'static str,
    pub compatibility: Option<ExtensionCompat>,
    pub destination_id: Option<String>,
    pub update_mode: Option<&'static str>,
    pub warnings: Vec<String>,
}

#[skip_serializing_none]
#[derive(Serialize)]
pub(crate) struct Warning {
    pub kind: Option<String>,
    pub code: String,
    pub message: String,
}

#[derive(Serialize)]
pub(crate) struct EnginePassword {
    pub origin: String,
    pub url: String,
    pub username: String,
    pub password: String,
    pub created: f64,
}

#[skip_serializing_none]
#[derive(Default, Serialize)]
pub(crate) struct SafariProfile {
    pub name: Option<String>,
    pub history: Vec<HistoryEntry>,
    pub extensions: Vec<String>,
}

#[skip_serializing_none]
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SafariResult {
    pub bookmarks: Option<BookmarkNode>,
    pub credentials: Vec<Value>,
    pub profiles: Vec<SafariProfile>,
    pub tabs: Vec<Tab>,
    pub warnings: Vec<Warning>,
    pub cookie_count: usize,
    pub card_count: usize,
}

#[skip_serializing_none]
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileSuggestion {
    pub name: Value,
    pub color: Option<String>,
    pub avatar_path: Option<String>,
}

#[skip_serializing_none]
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReadResult {
    pub browser_id: String,
    pub profile_id: String,
    pub profile: ProfileSuggestion,
    pub bookmarks: Option<Value>,
    pub history: Value,
    pub history_count: i64,
    pub tabs: Value,
    pub tab_groups: Value,
    pub credentials: Value,
    pub extensions: Option<Vec<Value>>,
    pub spaces: Value,
    pub favorites: Value,
    pub failed: Vec<String>,
    pub warnings: Vec<Warning>,
    pub cookie_count: usize,
    pub address_count: usize,
    pub card_count: usize,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum IntOrStr {
    Int(i64),
    Str(String),
}

impl IntOrStr {
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Str(s) => s.trim().parse().ok(),
        }
    }
}
