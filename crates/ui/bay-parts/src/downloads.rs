//! Every download the window has, newest first: the Library's Downloads, on its page and in the sidebar.

use std::rc::Rc;

use bay_host::{AppHost, FeatureOutcome, HostExt, Toast};
use bay_runtime::downloads::{matches, matching};
use bay_state::model::Download;
use bay_theme::design::{Ground, space};
use bay_widgets::list_keys::{Ask, ListKeys};
use bay_widgets::ui::{ListRow, Notice, gallery_column, group_slice};
use bay_widgets::{ListItem, virtual_list};
use gpui::{
    App, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::page::{Host, page_theme};

pub mod actions;
mod row;

pub use actions::Place;
pub use row::{download_row, draggable, file_icon_element, file_icon_image, was_dragged};

/// A row with the group's edge round it.
const ROW: f32 = ListRow::TALL + 2. * space::TIGHT;

pub struct DownloadsList {
    host: Host,
    window_id: String,
    place: Place,
    query: String,
    keys: ListKeys,
    positions: bay_widgets::PanelPositions,
}

impl DownloadsList {
    pub fn new(host: Host, window_id: &str, place: Place, cx: &mut Context<Self>) -> Self {
        host.observe(cx).detach();
        Self {
            host,
            window_id: window_id.to_owned(),
            place,
            query: String::new(),
            keys: ListKeys::new(cx),
            positions: Default::default(),
        }
    }

    pub fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.query != query {
            query.clone_into(&mut self.query);
            cx.notify();
        }
    }

    fn shown(&self, cx: &App) -> Vec<Download> {
        let all = self.host.store(cx).downloads_in(&self.window_id);
        matching(&all, &self.query).into_iter().cloned().collect()
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let downloads = self.shown(cx);
        let ids: Vec<String> = downloads.iter().map(|d| d.id.clone()).collect();
        let Some(ask) = self.keys.key(event, &ids, window, cx) else {
            return;
        };
        cx.stop_propagation();
        cx.notify();
        let choice = match ask {
            Ask::Open(_) => "open",
            Ask::Remove => "remove",
            Ask::Moved { .. } | Ask::Pick | Ask::All => return,
        };
        let Some(d) = self.keys.at(&ids).and_then(|at| downloads.get(at)) else {
            return;
        };
        let can = actions::offered(&self.host, d, cx)
            .iter()
            .any(|a| a.id == choice);
        if can {
            actions::run_in_list(&self.host, &self.window_id, d, choice, self.place, cx);
        }
    }
}

/// How many finished downloads the window shows that match the search, which `clear` takes away.
pub fn clearable(host: &(impl AppHost + ?Sized), window_id: &str, query: &str, cx: &App) -> usize {
    host.store(cx)
        .downloads_in(window_id)
        .iter()
        .filter(|d| d.state != "downloading" && matches(d, query))
        .count()
}

/// Clears the finished downloads the window shows that match the search, and offers them back for a moment.
pub fn clear<H: AppHost + ?Sized + 'static>(
    host: &Rc<H>,
    window_id: &str,
    query: &str,
    cx: &mut App,
) {
    let cleared = host.edit(cx, |b| b.clear_downloads(window_id, |d| matches(d, query)));
    let title = match cleared.count() {
        0 => return,
        1 => "Cleared 1 download".to_owned(),
        n => format!("Cleared {n} downloads"),
    };
    let counted = host
        .store(cx)
        .windows
        .get(window_id)
        .is_some_and(|w| !w.incognito);
    if counted {
        host.finished(host.sharing_period(), FeatureOutcome::DownloadsCleared);
    }
    let (undo, window) = (host.clone(), window_id.to_owned());
    let toast = Toast::new("arrow.down.circle", title).action("Undo", move |cx| {
        undo.edit(cx, |b| b.restore_downloads(&window, cleared.clone()));
        if counted {
            undo.finished(undo.sharing_period(), FeatureOutcome::DownloadsRestored);
        }
    });
    host.toast(cx, window_id, toast);
}

impl Render for DownloadsList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        let sidebar = self.place == Place::Sidebar;
        let ground = if sidebar {
            Ground::Window
        } else {
            Ground::Page
        };
        let r = theme.roles(ground);
        let downloads = self.shown(cx);
        let page = div()
            .id("downloads")
            .size_full()
            .role(gpui::Role::List)
            .aria_label("Downloads")
            .track_focus(self.keys.focus())
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)));
        let scroll = self.positions.get("downloads", &self.query);
        if downloads.is_empty() {
            scroll.clear();
            if self.query.trim().is_empty() {
                self.positions.clear("downloads");
                return page.child(
                    Notice::empty("arrow.down.circle", "No downloads yet", &r)
                        .detail("Files you download appear here."),
                );
            }
            return page.child(Notice::no_matches(&r));
        }
        let height = if sidebar { ListRow::TALL } else { ROW };
        let edge = space::TIGHT;
        let items: Vec<ListItem> = std::iter::once(ListItem::new("top", edge))
            .chain(
                downloads
                    .iter()
                    .map(|d| ListItem::new(d.id.clone(), height)),
            )
            .chain([ListItem::new("bottom", space::PAGE)])
            .collect();
        let ids: Vec<String> = downloads.iter().map(|d| d.id.clone()).collect();
        let handle = scroll.list(&items).clone();
        let current = self.keys.current(&ids, window, cx);
        self.keys
            .reveal(&handle, |at| (edge + at as f32 * height, height));
        let (host, w, place) = (self.host.clone(), self.window_id.clone(), self.place);
        page.child(virtual_list("downloads-list", &items, &handle, {
            move |range, _, cx| {
                let last = downloads.len() - 1;
                let row = |at: usize, d: &Download| {
                    let row = download_row(&host, &w, d, &r, place, cx)
                        .role(gpui::Role::ListItem)
                        .keep_controls(!sidebar && d.state == "downloading")
                        .current(current == Some(at));
                    if sidebar {
                        return div().px(px(space::TIGHT)).child(row).into_any_element();
                    }
                    gallery_column(group_slice(&r, at == 0, at == last, row)).into_any_element()
                };
                // The first and last items are the room above and below the rows.
                range
                    .map(|item| {
                        let at = item.checked_sub(1);
                        match at.and_then(|at| Some((at, downloads.get(at)?))) {
                            Some((at, d)) => row(at, d),
                            None => div().into_any_element(),
                        }
                    })
                    .collect()
            }
        }))
    }
}
