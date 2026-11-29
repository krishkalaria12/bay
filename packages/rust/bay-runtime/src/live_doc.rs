//! The live folders' document, live.json (activity/activityStore.ts): what Settings › Live Folders and Calendar read
//! from it (the folders, the connected accounts, the calendar's settings) and the changes they make to it. Everything
//! else in it is kept as it is.

use serde_json::{Map, Value, json};

/// The document's name in the data folder (LIVE_DOC).
pub const LIVE_DOC: &str = "live.json";

/// The calendar's settings (CalendarSettings), each its default when missing (DEFAULT_CALENDAR).
#[derive(Clone, Debug, PartialEq)]
pub struct CalendarSettings {
    pub alert_lead: String,
    pub alert_condition: String,
    pub show_preview: bool,
    pub show_time_to_next: bool,
    pub hidden_calendar_ids: Vec<String>,
    /// Meeting alerts were offered once a calendar was pinned.
    pub prompted: bool,
}

/// How long before a meeting its alert shows (ALERT_LEADS); "start" begins the timed ones.
pub const ALERT_LEADS: [(&str, &str); 7] = [
    ("never", "Never"),
    ("start", "At Meeting Start"),
    ("1", "One Minute Before"),
    ("2", "Two Minutes Before"),
    ("3", "Three Minutes Before"),
    ("5", "Five Minutes Before"),
    ("10", "Ten Minutes Before"),
];

fn parse(doc: Option<&str>) -> Map<String, Value> {
    doc.and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

/// The calendar's settings in the document.
pub fn calendar(doc: Option<&str>) -> CalendarSettings {
    let map = parse(doc);
    let cal = map.get("calendar");
    let text = |k: &str, d: &str| {
        cal.and_then(|c| c.get(k))
            .and_then(Value::as_str)
            .unwrap_or(d)
            .to_owned()
    };
    let flag = |k: &str| {
        cal.and_then(|c| c.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    CalendarSettings {
        alert_lead: text("alertLead", "1"),
        alert_condition: text("alertCondition", "always"),
        show_preview: flag("showPreview"),
        show_time_to_next: flag("showTimeToNext"),
        hidden_calendar_ids: cal
            .and_then(|c| c.get("hiddenCalendarIds"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        prompted: cal
            .and_then(|c| c.get("prompted"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// The document with `patch` merged into its calendar settings (updateCalendarSettings).
pub fn with_calendar(doc: Option<&str>, patch: Value) -> String {
    let mut map = parse(doc);
    let mut cal = match map.remove("calendar") {
        Some(Value::Object(c)) => c,
        _ => Map::new(),
    };
    if let Value::Object(patch) = patch {
        cal.extend(patch);
    }
    map.insert("calendar".into(), Value::Object(cal));
    Value::Object(map).to_string()
}

/// The document with a calendar shown or hidden (setCalendarHidden).
pub fn with_calendar_hidden(doc: Option<&str>, id: &str, hidden: bool) -> String {
    let mut ids = calendar(doc).hidden_calendar_ids;
    ids.retain(|i| i != id);
    if hidden {
        ids.push(id.to_owned());
    }
    with_calendar(doc, json!({ "hiddenCalendarIds": ids }))
}

/// A call's tab group (MeetingGroup): the call's tab, the event it's for, and when the meeting ended.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MeetingGroup {
    pub group_id: String,
    pub call_tab_id: String,
    pub occurrence: Option<String>,
    pub title: String,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub ended_at: Option<f64>,
}

/// The call groups, by group id.
pub type MeetingGroups = indexmap::IndexMap<String, MeetingGroup>;

/// The call groups in the document (meetingGroups).
pub fn meeting_groups(doc: Option<&str>) -> MeetingGroups {
    parse(doc)
        .remove("meetingGroups")
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// The document with these call groups.
pub fn with_meeting_groups(doc: Option<&str>, groups: &MeetingGroups) -> String {
    let mut map = parse(doc);
    map.insert("meetingGroups".into(), json!(groups));
    Value::Object(map).to_string()
}

/// The meeting alerts dismissed, by occurrence (dismissedAlerts).
pub fn dismissed_alerts(doc: Option<&str>) -> Vec<String> {
    parse(doc)
        .get("dismissedAlerts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// The document with an alert dismissed (dismissAlert): the last 200 are kept.
pub fn with_dismissed_alert(doc: Option<&str>, occurrence: &str) -> String {
    let mut list = dismissed_alerts(doc);
    if !list.iter().any(|o| o == occurrence) {
        list.push(occurrence.to_owned());
    }
    let keep = list.len().saturating_sub(200);
    let mut map = parse(doc);
    map.insert("dismissedAlerts".into(), json!(list[keep..]));
    Value::Object(map).to_string()
}

/// A live folder as Settings lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub space_id: String,
    pub sources: Vec<String>,
}

/// The folders, in their order.
pub fn folders(doc: Option<&str>) -> Vec<Folder> {
    let map = parse(doc);
    let all = map.get("folders");
    map.get("folderOrder")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| {
            let f = all?.get(id.as_str()?)?;
            Some(Folder {
                id: id.as_str()?.to_owned(),
                name: f
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                space_id: f
                    .get("spaceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                sources: f
                    .get("sources")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}

/// The document without a folder and what it fetched (removeFolder).
pub fn without_folder(doc: Option<&str>, id: &str) -> String {
    let mut map = parse(doc);
    if let Some(Value::Array(order)) = map.get_mut("folderOrder") {
        order.retain(|v| v.as_str() != Some(id));
    }
    for key in [
        "folders",
        "items",
        "known",
        "unread",
        "completed",
        "expandedStacks",
    ] {
        if let Some(Value::Object(m)) = map.get_mut(key) {
            m.remove(id);
        }
    }
    Value::Object(map).to_string()
}

/// Who a source is connected as (connectedAs), or None when it isn't.
pub fn connected_as(doc: Option<&str>, source: &str) -> Option<String> {
    let map = parse(doc);
    let account = map.get("accounts")?.get(source)?;
    let login = account.get("login")?.as_str()?.to_owned();
    match account.get("name").and_then(Value::as_str) {
        Some(name) if !name.is_empty() && name != login => {
            Some(if source == "github" || source == "gdrive" {
                format!("{name} ({login})")
            } else {
                name.to_owned()
            })
        }
        _ => Some(login),
    }
}

/// The built-in sources: id, name, site, and what a folder of it shows (SOURCES, DESCRIPTIONS).
pub const SOURCES: [(&str, &str, &str, &str); 6] = [
    (
        "github",
        "GitHub",
        "https://github.com",
        "Your open pull requests and the ones waiting for your review, with checks and conflicts.",
    ),
    (
        "gitlab",
        "GitLab",
        "https://gitlab.com",
        "Your open merge requests and the ones waiting for your review, on GitLab.com or your own site, with pipelines.",
    ),
    (
        "bitbucket",
        "Bitbucket",
        "https://bitbucket.org",
        "Your open pull requests on Bitbucket Cloud, with build status.",
    ),
    (
        "notion",
        "Notion",
        "https://www.notion.so",
        "Pages recently edited in your workspace.",
    ),
    (
        "confluence",
        "Confluence",
        "https://www.atlassian.com",
        "Pages you created, edited or watch.",
    ),
    (
        "gdrive",
        "Google Drive",
        "https://drive.google.com",
        "Documents recently changed in your Drive.",
    ),
];

/// A source's name (a plugin's id stays as it is).
pub fn source_name(id: &str) -> &str {
    SOURCES
        .iter()
        .find(|(s, ..)| *s == id)
        .map_or(id, |(_, name, ..)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{
        "folders": {"lf-1": {"id": "lf-1", "name": "Reviews", "spaceId": "s1", "sources": ["github", "gitlab"]},
                    "lf-2": {"id": "lf-2", "name": "Docs", "spaceId": "s2", "sources": ["notion"]}},
        "folderOrder": ["lf-2", "lf-1", "gone"],
        "items": {"lf-1": [], "lf-2": []},
        "accounts": {"github": {"login": "octo", "name": "Octo Cat"}, "notion": {"login": "me@x.com", "name": "Me"}},
        "calendar": {"alertLead": "5", "hiddenCalendarIds": ["c1"]},
        "config": {"githubClientId": "abc"}
    }"#;

    #[test]
    fn reads_calendar_settings_with_defaults() {
        let cal = calendar(Some(DOC));
        assert_eq!(cal.alert_lead, "5");
        assert_eq!(cal.alert_condition, "always");
        assert!(cal.show_preview && cal.show_time_to_next);
        assert_eq!(cal.hidden_calendar_ids, ["c1"]);
        assert_eq!(calendar(None).alert_lead, "1");
        assert_eq!(calendar(Some("not json")).alert_lead, "1");
    }

    #[test]
    fn changes_calendar_settings_and_keeps_the_rest() {
        let next = with_calendar(Some(DOC), json!({"showPreview": false}));
        let cal = calendar(Some(&next));
        assert!(!cal.show_preview);
        assert_eq!(cal.alert_lead, "5");
        assert!(next.contains("githubClientId"));
        let shown = with_calendar_hidden(Some(&next), "c1", false);
        assert!(calendar(Some(&shown)).hidden_calendar_ids.is_empty());
        let hidden = with_calendar_hidden(None, "c2", true);
        assert_eq!(calendar(Some(&hidden)).hidden_calendar_ids, ["c2"]);
    }

    #[test]
    fn keeps_call_groups_and_dismissed_alerts() {
        assert!(!calendar(Some(DOC)).prompted);
        let mut groups = MeetingGroups::new();
        groups.insert(
            "g1".into(),
            MeetingGroup {
                group_id: "g1".into(),
                call_tab_id: "t1".into(),
                title: "Standup".into(),
                end: Some(5.),
                ..Default::default()
            },
        );
        let next = with_meeting_groups(Some(DOC), &groups);
        assert_eq!(meeting_groups(Some(&next)), groups);
        assert!(next.contains("githubClientId"));
        let mut doc = with_dismissed_alert(Some(&next), "e@1");
        doc = with_dismissed_alert(Some(&doc), "e@1");
        assert_eq!(dismissed_alerts(Some(&doc)), ["e@1"]);
        for i in 0..205 {
            doc = with_dismissed_alert(Some(&doc), &format!("x@{i}"));
        }
        let kept = dismissed_alerts(Some(&doc));
        assert_eq!(kept.len(), 200);
        assert_eq!(kept.last().map(String::as_str), Some("x@204"));
    }

    #[test]
    fn lists_and_removes_folders() {
        let list = folders(Some(DOC));
        let names: Vec<&str> = list.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Docs", "Reviews"]);
        assert_eq!(list[1].sources, ["github", "gitlab"]);
        let next = without_folder(Some(DOC), "lf-1");
        assert_eq!(folders(Some(&next)).len(), 1);
        assert!(!next.contains("Reviews"));
    }

    #[test]
    fn says_who_a_source_is_connected_as() {
        assert_eq!(
            connected_as(Some(DOC), "github").as_deref(),
            Some("Octo Cat (octo)")
        );
        assert_eq!(connected_as(Some(DOC), "notion").as_deref(), Some("Me"));
        assert_eq!(connected_as(Some(DOC), "gitlab"), None);
        assert_eq!(source_name("gdrive"), "Google Drive");
    }
}
