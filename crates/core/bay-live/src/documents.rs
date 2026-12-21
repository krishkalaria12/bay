//! Documents and Bitbucket's pull requests (activity/documents.ts): Notion's pages, Confluence's, Google Drive's files
//! and Bitbucket Cloud's pull requests as live folder items.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::net::{array, number, opt_text, parse_time, ptr_str, text};
use crate::types::{
    CheckState, DocumentInfo, LiveItem, Mergeable, PullRequestCheck, PullRequestInfo, Review,
    Section,
};

fn titled(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        "Untitled".into()
    } else {
        t.to_owned()
    }
}

// MARK: Notion (POST /v1/search, GET /v1/users)

pub fn notion_search_body() -> Value {
    json!({ "sort": { "direction": "descending", "timestamp": "last_edited_time" }, "page_size": 30 })
}

fn rich_text(list: &[Value]) -> String {
    list.iter().map(|t| text(t, "plain_text")).collect()
}

fn notion_title(p: &Value) -> String {
    let raw = match p.get("title").and_then(Value::as_array) {
        Some(t) => rich_text(t),
        None => p
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|props| props.values().find(|v| v["type"] == "title"))
            .map(|v| rich_text(array(v, "title")))
            .unwrap_or_default(),
    };
    titled(&raw)
}

fn notion_icon(p: &Value) -> Option<String> {
    let icon = p.get("icon").filter(|i| i.is_object())?;
    match icon["type"].as_str()? {
        "emoji" => opt_text(icon, "emoji"),
        kind @ ("external" | "file") => ptr_str(icon, &format!("/{kind}/url")).map(str::to_owned),
        _ => None,
    }
}

/// Notion's search as items (mapNotion); `workspace` is the account's name.
pub fn map_notion(json: &Value, users: Option<&Value>, workspace: Option<&str>) -> Vec<LiveItem> {
    let names: HashMap<&str, &str> = users
        .map_or(&[][..], |u| array(u, "results"))
        .iter()
        .filter_map(|u| Some((u["id"].as_str()?, u["name"].as_str()?)))
        .collect();
    array(json, "results")
        .iter()
        .filter(|p| p["archived"] != true && p["in_trash"] != true)
        .map(|p| LiveItem {
            id: format!("notion:{}", text(p, "id")),
            source: "notion".into(),
            url: text(p, "url"),
            title: notion_title(p),
            subtitle: workspace.unwrap_or("Notion").to_owned(),
            icon: notion_icon(p),
            updated_at: parse_time(&text(p, "last_edited_time")),
            section: None,
            pr: None,
            doc: Some(DocumentInfo {
                kind: if p["object"] == "database" {
                    "Database"
                } else {
                    "Page"
                }
                .into(),
                edited_by: ptr_str(p, "/last_edited_by/id")
                    .and_then(|id| names.get(id))
                    .map(|s| (*s).to_owned()),
                place: workspace.map(str::to_owned),
            }),
        })
        .collect()
}

// MARK: Confluence (GET /wiki/rest/api/content/search)

pub const CONFLUENCE_CQL: &str = "type=page AND (contributor=currentUser() OR creator=currentUser() OR watcher=currentUser()) ORDER BY lastmodified DESC";

pub fn map_confluence(json: &Value, site: &str) -> Vec<LiveItem> {
    let base = ptr_str(json, "/_links/base").map_or_else(
        || format!("{}/wiki", site.trim_end_matches('/')),
        str::to_owned,
    );
    array(json, "results")
        .iter()
        .map(|r| {
            let space = ptr_str(r, "/space/name").map(str::to_owned);
            let title = text(r, "title");
            LiveItem {
                id: format!("confluence:{}", text(r, "id")),
                source: "confluence".into(),
                url: format!("{base}{}", ptr_str(r, "/_links/webui").unwrap_or_default()),
                title: if title.is_empty() {
                    "Untitled".into()
                } else {
                    title
                },
                subtitle: space.clone().unwrap_or_else(|| "Confluence".into()),
                icon: None,
                updated_at: parse_time(ptr_str(r, "/history/lastUpdated/when").unwrap_or_default()),
                section: None,
                pr: None,
                doc: Some(DocumentInfo {
                    kind: "Page".into(),
                    edited_by: ptr_str(r, "/history/lastUpdated/by/displayName").map(str::to_owned),
                    place: space,
                }),
            }
        })
        .collect()
}

// MARK: Google Drive (GET /drive/v3/files)

pub const DRIVE_QUERY: [(&str, &str); 4] = [
    (
        "q",
        "trashed = false and mimeType != 'application/vnd.google-apps.folder' and (viewedByMeTime > '1970-01-01T00:00:00Z' or 'me' in owners)",
    ),
    ("orderBy", "modifiedTime desc"),
    ("pageSize", "30"),
    (
        "fields",
        "files(id,name,mimeType,webViewLink,iconLink,modifiedTime,lastModifyingUser(displayName))",
    ),
];

fn drive_kind(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "application/vnd.google-apps.document" => "Document",
        "application/vnd.google-apps.spreadsheet" => "Spreadsheet",
        "application/vnd.google-apps.presentation" => "Presentation",
        "application/vnd.google-apps.form" => "Form",
        "application/vnd.google-apps.drawing" => "Drawing",
        "application/pdf" => "PDF",
        _ => return None,
    })
}

pub fn map_drive(json: &Value) -> Vec<LiveItem> {
    array(json, "files")
        .iter()
        .map(|f| {
            let kind = drive_kind(f["mimeType"].as_str().unwrap_or_default());
            let name = text(f, "name");
            LiveItem {
                id: format!("gdrive:{}", text(f, "id")),
                source: "gdrive".into(),
                url: text(f, "webViewLink"),
                title: if name.is_empty() {
                    "Untitled".into()
                } else {
                    name
                },
                subtitle: kind.unwrap_or("Google Drive").into(),
                icon: None,
                updated_at: parse_time(&text(f, "modifiedTime")),
                section: None,
                pr: None,
                doc: Some(DocumentInfo {
                    kind: kind.unwrap_or("File").into(),
                    edited_by: ptr_str(f, "/lastModifyingUser/displayName").map(str::to_owned),
                    place: None,
                }),
            }
        })
        .collect()
}

// MARK: Bitbucket Cloud (GET /2.0/pullrequests/{user}, …/statuses)

pub fn map_bitbucket(pr: &Value, statuses: Option<&Value>) -> LiveItem {
    let reviewers: Vec<&Value> = array(pr, "participants")
        .iter()
        .filter(|p| p["role"] == "REVIEWER")
        .collect();
    let has = |state: &str| reviewers.iter().any(|p| p["state"] == state);
    let repo = ptr_str(pr, "/destination/repository/full_name")
        .unwrap_or_default()
        .to_owned();
    let id = number(pr, "id");
    LiveItem {
        id: format!("bitbucket:{repo}#{id}"),
        source: "bitbucket".into(),
        url: ptr_str(pr, "/links/html/href")
            .unwrap_or_default()
            .to_owned(),
        title: text(pr, "title"),
        subtitle: format!("{repo} #{id}"),
        icon: None,
        updated_at: parse_time(&text(pr, "updated_on")),
        section: Some(Section::Authored),
        pr: Some(PullRequestInfo {
            number: id,
            repo,
            author: ptr_str(pr, "/author/display_name")
                .unwrap_or_default()
                .to_owned(),
            author_avatar: ptr_str(pr, "/author/links/avatar/href").map(str::to_owned),
            draft: pr["draft"] == true,
            head_ref: ptr_str(pr, "/source/branch/name")
                .unwrap_or_default()
                .to_owned(),
            base_ref: ptr_str(pr, "/destination/branch/name")
                .unwrap_or_default()
                .to_owned(),
            review: if has("changes_requested") {
                Some(Review::ChangesRequested)
            } else if has("approved") {
                Some(Review::Approved)
            } else {
                (!reviewers.is_empty()).then_some(Review::Required)
            },
            mergeable: Mergeable::Unknown,
            checks: statuses
                .map_or(&[][..], |s| array(s, "values"))
                .iter()
                .map(|s| PullRequestCheck {
                    name: text(s, "name"),
                    state: match s["state"].as_str() {
                        Some("SUCCESSFUL") => CheckState::Success,
                        Some("FAILED") => CheckState::Failure,
                        Some("STOPPED") => CheckState::Neutral,
                        _ => CheckState::Pending,
                    },
                    url: opt_text(s, "url"),
                })
                .collect(),
            comments: number(pr, "comment_count"),
            unresolved_threads: 0,
            additions: 0,
            deletions: 0,
            changed_files: 0,
            approved_by: None,
            stack: None,
        }),
        doc: None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fixture(name: &str) -> Value {
        let text = match name {
            "notion-search" => {
                include_str!("../fixtures/notion-search.json")
            }
            "notion-users" => {
                include_str!("../fixtures/notion-users.json")
            }
            "notion-me" => {
                include_str!("../fixtures/notion-me.json")
            }
            "confluence-search" => include_str!("../fixtures/confluence-search.json"),
            _ => include_str!("../fixtures/drive-files.json"),
        };
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn notion_pages_with_their_editors_and_icons() {
        let items = map_notion(
            &fixture("notion-search"),
            Some(&fixture("notion-users")),
            Some("Acme"),
        );
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["Q4 Roadmap", "Live folders spec", "Bug triage"]);
        assert_eq!(items[0].icon.as_deref(), Some("🗺️"));
        assert_eq!(
            items[0].doc.as_ref().unwrap().edited_by.as_deref(),
            Some("Mira Chen")
        );
        assert_eq!(items[2].doc.as_ref().unwrap().kind, "Database");
        assert_eq!(items[1].subtitle, "Acme");
        assert_eq!(
            map_notion(&fixture("notion-search"), None, None)[0].subtitle,
            "Notion"
        );
    }

    #[test]
    fn bitbucket_reviewers_and_statuses() {
        let pr = json!({ "id": 7, "title": "Tidy", "updated_on": "2026-09-25T06:00:00Z", "comment_count": 2, "author": { "display_name": "Octo" }, "source": { "branch": { "name": "tidy" } }, "destination": { "branch": { "name": "main" }, "repository": { "full_name": "acme/pipelines" } }, "links": { "html": { "href": "https://b/7" } }, "participants": [{ "role": "REVIEWER", "state": "approved" }] });
        let statuses =
            json!({ "values": [{ "state": "SUCCESSFUL", "name": "Pipeline #12", "url": "u" }] });
        let item = map_bitbucket(&pr, Some(&statuses));
        assert_eq!(item.id, "bitbucket:acme/pipelines#7");
        let info = item.pr.unwrap();
        assert_eq!(info.review, Some(Review::Approved));
        assert_eq!(info.checks[0].state, CheckState::Success);
        assert_eq!(
            (info.head_ref.as_str(), info.base_ref.as_str()),
            ("tidy", "main")
        );
    }
}
