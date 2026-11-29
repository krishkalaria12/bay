//! Settings › Live Folders (components/settings/panes/LiveFolders.tsx): the live folders with Delete, and the services
//! they read from with who each is connected as. The folders are in live.json (activity/activityStore.ts).

use bay_runtime::live_doc;
use bay_theme::Theme;
use gpui::{AnyElement, Context, SharedString};

use super::calendar::{live_text, write_live};
use super::parts::{self, push_button, rich_row};
use crate::app::update_store;
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, icon_row, section_header};

fn source_row(
    view: &SettingsWindow,
    doc: Option<&str>,
    id: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let (_, name, site, about) = live_doc::SOURCES
        .iter()
        .find(|(s, ..)| *s == id)
        .copied()
        .unwrap_or((id, id, "", ""));
    let account = live_doc::connected_as(doc, id);
    let text = account
        .as_ref()
        .map_or_else(|| about.to_owned(), |who| format!("Connected as {who}"));
    let control = if account.is_some() {
        push_button(
            SharedString::from(format!("live-disconnect-{id}")),
            "Disconnect",
            false,
            true,
            theme,
            |_, _| {},
        )
    } else {
        push_button(
            SharedString::from(format!("live-connect-{id}")),
            "Connect…",
            false,
            true,
            theme,
            |_, _| {},
        )
    };
    let icon = super::site_icon(&view.shell, site, theme, cx);
    icon_row(theme, icon, name, Some(&text), Some(control))
}

/// Settings › Live Folders (LiveFoldersPane).
pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let doc = live_text();
    let folders = live_doc::folders(doc.as_deref());
    let mut out = vec![section_header(
        theme,
        "Live folders",
        Some(
            "Right-click empty space in the sidebar and choose New Live Folder to add one. Live folders refresh every few minutes; items open as tabs that stay in the folder.",
        ),
    )];
    if !folders.is_empty() {
        let shell = view.shell.clone();
        let rows = folders
            .iter()
            .map(|f| {
                let space = shell
                    .read(cx)
                    .store
                    .spaces
                    .get(&f.space_id)
                    .map_or_else(|| "Space".to_owned(), |s| s.name.clone());
                let sources: Vec<&str> =
                    f.sources.iter().map(|s| live_doc::source_name(s)).collect();
                let text = format!("{space} · {} · Not updated yet", sources.join(", "));
                let delete = {
                    let (shell, id) = (shell.clone(), f.id.clone());
                    parts::destructive_button(
                        SharedString::from(format!("live-delete-{}", f.id)),
                        "Delete",
                        theme,
                        move |_, cx| {
                            // Its tabs go with it (deleteLiveFolder).
                            update_store(&shell, cx, |b| {
                                let tabs: Vec<String> = b
                                    .tabs
                                    .values()
                                    .filter(|t| {
                                        t.live_item.as_ref().is_some_and(|l| l.folder_id == id)
                                    })
                                    .map(|t| t.id.clone())
                                    .collect();
                                if !tabs.is_empty() {
                                    b.close_tabs(&tabs);
                                }
                            });
                            write_live(&live_doc::without_folder(live_text().as_deref(), &id));
                            cx.refresh_windows();
                        },
                    )
                };
                rich_row(
                    theme,
                    SharedString::from(f.name.clone()),
                    Some(parts::description(theme, text, None)),
                    vec![
                        push_button(
                            SharedString::from(format!("live-refresh-{}", f.id)),
                            "Refresh",
                            false,
                            true,
                            theme,
                            |_, _| {},
                        ),
                        delete,
                    ],
                )
            })
            .collect();
        out.push(group(theme, rows));
    }
    out.push(section_header(theme, "Pull Requests", None));
    let prs =
        ["github", "gitlab", "bitbucket"].map(|id| source_row(view, doc.as_deref(), id, theme, cx));
    out.push(group(theme, prs.into()));
    out.push(section_header(theme, "Documents", None));
    let docs = ["notion", "confluence", "gdrive"]
        .map(|id| source_row(view, doc.as_deref(), id, theme, cx));
    out.push(group(theme, docs.into()));
    out.push(parts::note(
        theme,
        "Connecting services and refreshing folders come with the live folders' service in a later part of the GPUI app.",
        None,
    ));
    out
}
