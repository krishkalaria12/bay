//! Documents and Bitbucket's pull requests (activity/documents.ts): Notion's pages, Confluence's, Google Drive's files
//! and Bitbucket Cloud's pull requests as live folder items.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::net::{array, number, opt_text, parse_time, text};
use crate::types::{
    CheckState, DocumentInfo, LiveItem, Mergeable, PullRequestCheck, PullRequestInfo, Review,
    Section,
};

// MARK: Notion (POST /v1/search, GET /v1/users)

pub fn notion_search_body() -> Value {
    json!({ "sort": { "direction": "descending", "timestamp": "last_edited_time" }, "page_size": 30 })
}

fn rich_text(list: &[Value]) -> String {
    list.iter()
        .map(|t| text(t, "plain_text"))
        .collect::<String>()
}

fn notion_title(p: &Value) -> String {
    let title = match p.get("title").and_then(Value::as_array) {
        Some(t) => rich_text(t),
        None => p
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|props| props.values().find(|v| text(v, "type") == "title"))
            .map(|v| rich_text(array(v, "title")))
            .unwrap_or_default(),
    };
    let title = title.trim();
    if title.is_empty() {
        "Untitled".into()
    } else {
        title.to_owned()
    }
}

fn notion_icon(p: &Value) -> Option<String> {
    let icon = p.get("icon").filter(|i| i.is_object())?;
    match text(icon, "type").as_str() {
        "emoji" => opt_text(icon, "emoji"),
        kind @ ("external" | "file") => icon.get(kind).and_then(|f| opt_text(f, "url")),
        _ => None,
    }
}

/// Notion's search as items (mapNotion); `workspace` is the account's name.
pub fn map_notion(json: &Value, users: Option<&Value>, workspace: Option<&str>) -> Vec<LiveItem> {
    let names: HashMap<String, Option<String>> = users
        .map(|u| array(u, "results"))
        .unwrap_or_default()
        .iter()
        .map(|u| (text(u, "id"), opt_text(u, "name")))
        .collect();
    let flag = |p: &Value, k: &str| p.get(k).and_then(Value::as_bool) == Some(true);
    array(json, "results")
        .iter()
        .filter(|p| !flag(p, "archived") && !flag(p, "in_trash"))
        .map(|p| {
            let editor = p
                .get("last_edited_by")
                .map(|e| text(e, "id"))
                .and_then(|id| names.get(&id).cloned().flatten());
            LiveItem {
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
                    kind: if text(p, "object") == "database" {
                        "Database"
                    } else {
                        "Page"
                    }
                    .into(),
                    edited_by: editor,
                    place: workspace.map(str::to_owned),
                }),
            }
        })
        .collect()
}

// MARK: Confluence (GET /wiki/rest/api/content/search)

pub const CONFLUENCE_CQL: &str = "type=page AND (contributor=currentUser() OR creator=currentUser() OR watcher=currentUser()) ORDER BY lastmodified DESC";

pub fn map_confluence(json: &Value, site: &str) -> Vec<LiveItem> {
    let base = json
        .get("_links")
        .and_then(|l| opt_text(l, "base"))
        .unwrap_or_else(|| format!("{}/wiki", site.trim_end_matches('/')));
    array(json, "results")
        .iter()
        .map(|r| {
            let space = r.get("space").and_then(|s| opt_text(s, "name"));
            let updated = r.get("history").and_then(|h| h.get("lastUpdated"));
            let title = text(r, "title");
            LiveItem {
                id: format!("confluence:{}", text(r, "id")),
                source: "confluence".into(),
                url: base.clone()
                    + &r.get("_links")
                        .map(|l| text(l, "webui"))
                        .unwrap_or_default(),
                title: if title.is_empty() {
                    "Untitled".into()
                } else {
                    title
                },
                subtitle: space.clone().unwrap_or_else(|| "Confluence".into()),
                icon: None,
                updated_at: updated.map_or(0, |u| parse_time(&text(u, "when"))),
                section: None,
                pr: None,
                doc: Some(DocumentInfo {
                    kind: "Page".into(),
                    edited_by: updated
                        .and_then(|u| u.get("by"))
                        .and_then(|b| opt_text(b, "displayName")),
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
            let kind = drive_kind(&text(f, "mimeType"));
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
                    edited_by: f
                        .get("lastModifyingUser")
                        .and_then(|u| opt_text(u, "displayName")),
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
        .filter(|p| text(p, "role") == "REVIEWER")
        .collect();
    let has = |state: &str| reviewers.iter().any(|p| text(p, "state") == state);
    let destination = pr.get("destination");
    let repo = destination
        .and_then(|d| d.get("repository"))
        .map(|r| text(r, "full_name"))
        .unwrap_or_default();
    let branch = |side: Option<&Value>| {
        side.and_then(|s| s.get("branch"))
            .map(|b| text(b, "name"))
            .unwrap_or_default()
    };
    let id = number(pr, "id");
    let author = pr.get("author");
    LiveItem {
        id: format!("bitbucket:{repo}#{id}"),
        source: "bitbucket".into(),
        url: pr
            .get("links")
            .and_then(|l| l.get("html"))
            .map(|h| text(h, "href"))
            .unwrap_or_default(),
        title: text(pr, "title"),
        subtitle: format!("{repo} #{id}"),
        icon: None,
        updated_at: parse_time(&text(pr, "updated_on")),
        section: Some(Section::Authored),
        pr: Some(PullRequestInfo {
            number: id,
            repo,
            author: author.map(|a| text(a, "display_name")).unwrap_or_default(),
            author_avatar: author
                .and_then(|a| a.get("links"))
                .and_then(|l| l.get("avatar"))
                .and_then(|a| opt_text(a, "href")),
            draft: pr.get("draft").and_then(Value::as_bool).unwrap_or(false),
            head_ref: branch(pr.get("source")),
            base_ref: branch(destination),
            review: if has("changes_requested") {
                Some(Review::ChangesRequested)
            } else if has("approved") {
                Some(Review::Approved)
            } else if !reviewers.is_empty() {
                Some(Review::Required)
            } else {
                None
            },
            mergeable: Mergeable::Unknown,
            checks: statuses
                .map(|s| array(s, "values"))
                .unwrap_or_default()
                .iter()
                .map(|s| PullRequestCheck {
                    name: text(s, "name"),
                    state: match text(s, "state").as_str() {
                        "SUCCESSFUL" => CheckState::Success,
                        "FAILED" => CheckState::Failure,
                        "STOPPED" => CheckState::Neutral,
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
                include_str!("../../../../apps/browser/src/activity/fixtures/notion-search.json")
            }
            "notion-users" => {
                include_str!("../../../../apps/browser/src/activity/fixtures/notion-users.json")
            }
            "notion-me" => {
                include_str!("../../../../apps/browser/src/activity/fixtures/notion-me.json")
            }
            "confluence-search" => include_str!(
                "../../../../apps/browser/src/activity/fixtures/confluence-search.json"
            ),
            _ => include_str!("../../../../apps/browser/src/activity/fixtures/drive-files.json"),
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
    fn confluence_pages_on_the_sites_base() {
        let items = map_confluence(&fixture("confluence-search"), "https://acme.atlassian.net");
        assert_eq!(
            items[0].url,
            "https://acme.atlassian.net/wiki/spaces/ENG/pages/9001/Onboarding+checklist"
        );
        assert_eq!(items[0].subtitle, "Engineering");
        assert_eq!(
            items[1].doc.as_ref().unwrap().edited_by.as_deref(),
            Some("Octo Dev")
        );
    }

    #[test]
    fn drive_files_by_kind() {
        let items = map_drive(&fixture("drive"));
        assert_eq!(items[0].subtitle, "Document");
        assert_eq!(items[1].doc.as_ref().unwrap().kind, "Spreadsheet");
        assert_eq!(items[1].doc.as_ref().unwrap().edited_by, None);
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
