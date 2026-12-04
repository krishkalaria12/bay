//! Sidebar export (lib/sidebarExport.ts, a space's menu › Export Pinned Tabs): a space's Essentials, pinned tabs and
//! folders, as a bookmarks file any browser imports (Netscape bookmarks HTML) or as JSON. Folders nest as they do in
//! the sidebar.

use bay_state::Browser;
use bay_state::model::Tab;
use serde::Serialize;

/// A link or a folder of them.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportedItem {
    Link {
        title: String,
        url: String,
    },
    Folder {
        title: String,
        items: Vec<ExportedItem>,
    },
}

/// One space's pinned things.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportedSpace {
    pub name: String,
    pub essentials: Vec<ExportedItem>,
    pub pinned: Vec<ExportedItem>,
}

fn page_url(t: &Tab) -> &str {
    t.pinned_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .unwrap_or(&t.url)
}

fn link(t: &Tab) -> Option<ExportedItem> {
    let url = page_url(t);
    let lower = url.to_ascii_lowercase();
    let web = ["http:", "https:", "file:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme));
    web.then(|| ExportedItem::Link {
        title: [t.custom_title.as_deref(), Some(t.title.as_str())]
            .into_iter()
            .flatten()
            .find(|s| !s.is_empty())
            .unwrap_or(url)
            .to_owned(),
        url: url.to_owned(),
    })
}

fn folder_items(b: &Browser, folder_id: &str, space_id: &str, depth: usize) -> Vec<ExportedItem> {
    let Some(folder) = b.pinned_folders.get(folder_id) else {
        return Vec::new();
    };
    if depth > 16 {
        return Vec::new();
    }
    let mut items: Vec<ExportedItem> = b
        .child_folder_ids(Some(folder_id), Some(space_id))
        .iter()
        .flat_map(|id| folder_items(b, id, space_id, depth + 1))
        .collect();
    items.extend(
        b.folder_tab_ids(folder_id, false)
            .iter()
            .filter_map(|id| b.tabs.get(id).and_then(link)),
    );
    let title = if folder.name.is_empty() {
        "Folder".to_owned()
    } else {
        folder.name.clone()
    };
    vec![ExportedItem::Folder { title, items }]
}

/// One space's pinned things, in sidebar order (exportedSpace).
pub fn exported_space(b: &Browser, space_id: &str) -> ExportedSpace {
    let tabs: Vec<&Tab> = b
        .list_ids(&b.space_list_key(space_id))
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .filter(|t| t.space_id == space_id)
        .collect();
    let mut pinned: Vec<ExportedItem> = b
        .child_folder_ids(None, Some(space_id))
        .iter()
        .flat_map(|id| folder_items(b, id, space_id, 0))
        .collect();
    pinned.extend(
        tabs.iter()
            .filter(|t| t.pinned_row == Some(true) && t.folder_id.is_none())
            .filter_map(|t| link(t)),
    );
    ExportedSpace {
        name: b
            .spaces
            .get(space_id)
            .map_or_else(|| "Space".to_owned(), |s| s.name.clone()),
        essentials: tabs
            .iter()
            .filter(|t| t.pinned)
            .filter_map(|t| link(t))
            .collect(),
        pinned,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_items(items: &[ExportedItem], indent: &str) -> String {
    items
        .iter()
        .map(|item| match item {
            ExportedItem::Link { title, url } => format!(
                "{indent}<DT><A HREF=\"{}\">{}</A>\n",
                escape(url),
                escape(title)
            ),
            ExportedItem::Folder { title, items } => format!(
                "{indent}<DT><H3>{}</H3>\n{indent}<DL><p>\n{}{indent}</DL><p>\n",
                escape(title),
                html_items(items, &format!("{indent}    "))
            ),
        })
        .collect()
}

/// Netscape bookmarks HTML: each space a folder, its Essentials a folder inside it (bookmarksHtml).
pub fn bookmarks_html(spaces: &[ExportedSpace]) -> String {
    let folders: Vec<ExportedItem> = spaces
        .iter()
        .map(|space| {
            let mut items = Vec::new();
            if !space.essentials.is_empty() {
                items.push(ExportedItem::Folder {
                    title: "Essentials".into(),
                    items: space.essentials.clone(),
                });
            }
            items.extend(space.pinned.iter().cloned());
            ExportedItem::Folder {
                title: space.name.clone(),
                items,
            }
        })
        .collect();
    format!(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<!-- This is an automatically generated file. It will be read and overwritten. DO NOT EDIT! -->\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n{}</DL><p>\n",
        html_items(&folders, "    ")
    )
}

/// The same as JSON, for scripts (bookmarksJson): two-space indented, as JSON.stringify writes it.
pub fn bookmarks_json(spaces: &[ExportedSpace]) -> String {
    let doc = serde_json::json!({ "format": "bay-sidebar", "version": 1, "spaces": spaces });
    format!(
        "{}\n",
        serde_json::to_string_pretty(&doc).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space() -> ExportedSpace {
        ExportedSpace {
            name: "Work & Play".into(),
            essentials: vec![ExportedItem::Link {
                title: "Mail".into(),
                url: "https://mail.example/".into(),
            }],
            pinned: vec![ExportedItem::Folder {
                title: "Docs".into(),
                items: vec![ExportedItem::Link {
                    title: "\"Spec\"".into(),
                    url: "https://docs.example/?a=1&b=2".into(),
                }],
            }],
        }
    }

    #[test]
    fn html_nests_each_space_with_its_essentials_first() {
        let html = bookmarks_html(&[space()]);
        assert!(html.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n"));
        let expected = "    <DT><H3>Work &amp; Play</H3>\n    <DL><p>\n        <DT><H3>Essentials</H3>\n        <DL><p>\n            <DT><A HREF=\"https://mail.example/\">Mail</A>\n        </DL><p>\n        <DT><H3>Docs</H3>\n        <DL><p>\n            <DT><A HREF=\"https://docs.example/?a=1&amp;b=2\">&quot;Spec&quot;</A>\n        </DL><p>\n    </DL><p>\n</DL><p>\n";
        assert!(html.ends_with(expected), "{html}");
    }

    #[test]
    fn json_names_its_format_and_kinds() {
        let json: serde_json::Value = serde_json::from_str(&bookmarks_json(&[space()])).unwrap();
        assert_eq!(json["format"], "bay-sidebar");
        assert_eq!(json["version"], 1);
        assert_eq!(json["spaces"][0]["essentials"][0]["kind"], "link");
        assert_eq!(json["spaces"][0]["pinned"][0]["kind"], "folder");
        assert_eq!(
            json["spaces"][0]["pinned"][0]["items"][0]["url"],
            "https://docs.example/?a=1&b=2"
        );
    }

    #[test]
    fn a_space_exports_its_folders_then_its_loose_pinned_rows() {
        use bay_state::store::{CreateWindow, NewTab};
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            bay_state::store::Clock::Manual(std::cell::Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow {
            url: Some("https://first.example/".into()),
            ..Default::default()
        });
        let first = b.active_tab_id(&w, None).unwrap();
        let second = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://second.example/".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let internal = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("bay://library".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        b.new_pinned_folder(
            &w,
            std::slice::from_ref(&first),
            "Reading",
            None,
            None,
            None,
        )
        .unwrap();
        b.pin_rows(&[second.clone(), internal], true);
        let space = b.windows[&w].space_id.clone();
        let exported = exported_space(&b, &space);
        assert_eq!(exported.pinned.len(), 2);
        assert!(
            matches!(&exported.pinned[0], ExportedItem::Folder { title, items } if title == "Reading" && items.len() == 1)
        );
        assert!(
            matches!(&exported.pinned[1], ExportedItem::Link { url, .. } if url == "https://second.example/")
        );
    }
}
