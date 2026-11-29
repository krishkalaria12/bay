//! bay://history (components/pages/HistoryPage.tsx): the space's pages, newest first under a header for each day,
//! searched as typed. A click opens a page as its modifiers ask; the checkboxes pick pages to remove together.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bay_runtime::history_page::{HistoryItem, host_label, list_items, time_label};
use bay_runtime::open::{OpenMode, open_mode_for};
use bay_state::store::HistoryEntry;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, ListItem, MenuItem, color, show_menu, virtual_list};
use gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, div, img, prelude::FluentBuilder, px,
};

use super::{
    button, checkbox, empty_state, open_from_page, page_header, page_theme, pop_up, search_box,
};
use crate::app::{Shell, update_store};

const PAGE_WIDTH: f32 = 880.;
const ROW: f32 = 38.;
const HEADER: f32 = 44.;
const RADIUS: f32 = 10.;

pub struct HistoryPage {
    shell: Entity<Shell>,
    window_id: String,
    tab_id: String,
    search: Entity<TextInput>,
    /// The query the address asked for (bay://history?q=…); a new one replaces what's typed.
    initial: String,
    selected: HashSet<String>,
    last_clicked: Option<String>,
    scroll: ScrollHandle,
    /// Clear Browsing Data, while it shows.
    clear: Option<ClearDialog>,
}

/// Clear Browsing Data's choices (ClearDataDialog).
#[derive(Clone)]
struct ClearDialog {
    range: &'static str,
    history: bool,
    site_data: bool,
    busy: bool,
}

impl HistoryPage {
    pub fn new(
        shell: Entity<Shell>,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = Self::address_query(&shell, tab_id, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new("Search history", cx);
            field.set_text(initial.clone(), cx);
            field.move_to_end(cx);
            field
        });
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        cx.observe_in(&shell, window, |this: &mut Self, _, _, cx| {
            this.take_clear_request(cx);
            let initial = Self::address_query(&this.shell, &this.tab_id, cx);
            if initial != this.initial {
                this.initial.clone_from(&initial);
                this.search.update(cx, |field, cx| {
                    field.set_text(initial, cx);
                    field.move_to_end(cx);
                });
            }
            cx.notify();
        })
        .detach();
        Self {
            shell,
            window_id: window_id.to_owned(),
            tab_id: tab_id.to_owned(),
            search,
            initial,
            selected: HashSet::new(),
            last_clicked: None,
            scroll: ScrollHandle::new(),
            clear: None,
        }
    }

    /// ⇧⌘⌫ (clearBrowsingData) asked this window's History, shown, for the dialog.
    fn take_clear_request(&mut self, cx: &mut Context<Self>) {
        let (w, tab) = (self.window_id.clone(), self.tab_id.clone());
        let asked = self.shell.update(cx, |shell, _| {
            let shown = shell.store.active_tab_id(&w, None).as_deref() == Some(tab.as_str());
            shown && shell.clear_data_request.take_if(|r| *r == w).is_some()
        });
        if asked {
            self.open_clear(cx);
        }
    }

    fn open_clear(&mut self, cx: &mut Context<Self>) {
        self.clear = Some(ClearDialog {
            range: "hour",
            history: true,
            site_data: true,
            busy: false,
        });
        cx.notify();
    }

    /// Clears what was picked (clearData): the app's history at once, then the engine's data.
    fn run_clear(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self
            .clear
            .as_mut()
            .filter(|d| !d.busy && (d.history || d.site_data))
        else {
            return;
        };
        let space = {
            let b = &self.shell.read(cx).store;
            b.tabs
                .get(&self.tab_id)
                .map(|t| t.space_id.clone())
                .unwrap_or_default()
        };
        let now = self.shell.read(cx).store.now();
        let (since, types) = bay_runtime::history_page::clear_plan(
            &space,
            dialog.range,
            now,
            dialog.history,
            dialog.site_data,
        );
        if dialog.history {
            update_store(&self.shell, cx, |b| b.clear_history(&space, since));
        }
        if types.is_empty() {
            self.clear = None;
            return cx.notify();
        }
        if let Some(d) = self.clear.as_mut() {
            d.busy = true;
        }
        let profile = self.shell.read(cx).store.engine_profile(&space);
        let this = cx.entity().downgrade();
        let (tx, rx) = futures::channel::oneshot::channel::<()>();
        bay_engine::macos::shell::clear_browsing_data(&profile, &types, since, move || {
            let _ = tx.send(());
        });
        cx.spawn(async move |_, cx| {
            let _ = rx.await;
            let _ = this.update(cx, |this, cx| {
                this.clear = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_range(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.clear.as_ref().map(|d| d.range) else {
            return;
        };
        let items: Vec<MenuItem> = bay_runtime::history_page::CLEAR_RANGES
            .iter()
            .map(|(id, title, _)| MenuItem::action(*id, *title).checked(*id == current))
            .collect();
        if let Some(choice) = show_menu(&items)
            && let Some((id, _, _)) = bay_runtime::history_page::CLEAR_RANGES
                .iter()
                .find(|(id, _, _)| *id == choice)
            && let Some(d) = self.clear.as_mut()
        {
            d.range = id;
            cx.notify();
        }
    }

    /// The dialog over the page (ClearDataDialog).
    fn clear_dialog(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.clear.clone()?;
        let space_name = {
            let b = &self.shell.read(cx).store;
            b.tabs
                .get(&self.tab_id)
                .and_then(|t| b.spaces.get(&t.space_id))
                .map_or_else(|| "Incognito".to_owned(), |s| s.name.clone())
        };
        let range_title = bay_runtime::history_page::CLEAR_RANGES
            .iter()
            .find(|(id, _, _)| *id == dialog.range)
            .map_or("", |(_, title, _)| *title);
        let option =
            |id: &'static str, on: bool, title: &str, subtitle: &str, cx: &mut Context<Self>| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(id)
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = this.clear.as_mut() {
                                    if id == "clear-history" {
                                        d.history = !d.history;
                                    } else {
                                        d.site_data = !d.site_data;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(checkbox(SharedString::from(format!("{id}-box")), on, theme))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(color(&theme.text_primary))
                                    .child(SharedString::from(title.to_owned())),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(21.))
                            .mt(px(2.))
                            .text_size(px(11.5))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    )
            };
        let can_clear = !dialog.busy && (dialog.history || dialog.site_data);
        let panel =
            div()
                .id("clear-data")
                .w(px(440.))
                .p(px(20.))
                .flex()
                .flex_col()
                .rounded(px(14.))
                .bg(color(&theme.panel))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child("Clear Browsing Data"),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(format!("From your {space_name} space"))),
                )
                .child(
                    div()
                        .mt(px(16.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(color(&theme.text_primary))
                                .child("Time range"),
                        )
                        .child(
                            pop_up("clear-range", range_title, 150., theme)
                                .on_click(cx.listener(|this, _, _, cx| this.pick_range(cx))),
                        ),
                )
                .child(
                    div()
                        .mt(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(option(
                            "clear-history",
                            dialog.history,
                            "Browsing history",
                            "Clears the pages you visited from History and the command bar.",
                            cx,
                        ))
                        .child(option(
                            "clear-site-data",
                            dialog.site_data,
                            "Cookies, site data and cached files",
                            "Signs you out of most sites.",
                            cx,
                        )),
                )
                .child(
                    div()
                        .mt(px(22.))
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("clear-cancel", "Cancel", false, theme).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.clear = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            button("clear-run", "Clear Data", true, theme)
                                .when(!can_clear, |b| b.opacity(0.5))
                                .on_click(cx.listener(|this, _, _, cx| this.run_clear(cx))),
                        ),
                );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("clear-data-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(color(if theme.dark {
                            "rgba(0,0,0,0.35)"
                        } else {
                            "rgba(0,0,0,0.15)"
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.clear.as_ref().is_some_and(|d| d.busy) {
                                this.clear = None;
                                cx.notify();
                            }
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(panel),
                )
                .into_any_element(),
        )
    }

    fn address_query(shell: &Entity<Shell>, tab_id: &str, cx: &App) -> String {
        shell
            .read(cx)
            .store
            .tabs
            .get(tab_id)
            .map(|t| bay_state::model::internal_query(&t.url))
            .unwrap_or_default()
    }

    fn space_id(&self, cx: &App) -> String {
        self.shell
            .read(cx)
            .store
            .tabs
            .get(&self.tab_id)
            .map(|t| t.space_id.clone())
            .unwrap_or_default()
    }

    /// A checkbox or a click while picking: the page in or out, or with ⇧ every page from the last one clicked.
    fn toggle(&mut self, url: &str, shift: bool, urls: &[String], cx: &mut Context<Self>) {
        let range = shift
            .then(|| {
                let from = urls
                    .iter()
                    .position(|u| Some(u) == self.last_clicked.as_ref())?;
                let to = urls.iter().position(|u| u == url)?;
                Some((from.min(to), from.max(to)))
            })
            .flatten();
        if let Some((a, b)) = range {
            self.selected.extend(urls[a..=b].iter().cloned());
        } else if !self.selected.remove(url) {
            self.selected.insert(url.to_owned());
        }
        self.last_clicked = Some(url.to_owned());
        cx.notify();
    }

    fn remove(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let space = self.space_id(cx);
        update_store(&self.shell, cx, |b| b.remove_history(&space, &urls));
        for url in &urls {
            self.selected.remove(url);
        }
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let ok = bay_engine::macos::shell::confirm_destructive(
            "Remove selected items?",
            "Are you sure you want to delete these pages from your history?",
            "Remove",
        );
        if ok {
            let urls = self.selected.drain().collect();
            self.remove(urls, cx);
        }
    }

    /// The row's menu (HistoryRow menu).
    fn row_menu(&mut self, url: &str, cx: &mut Context<Self>) {
        let items = [
            MenuItem::action("tab", "Open in New Tab"),
            MenuItem::action("window", "Open in New Window"),
            MenuItem::action("incognito", "Open in Incognito Window"),
            MenuItem::separator(),
            MenuItem::action("copy", "Copy Link"),
            MenuItem::action("more", "More from This Site"),
            MenuItem::separator(),
            MenuItem::action("remove", "Remove from History"),
        ];
        let mode = match show_menu(&items).as_deref() {
            Some("tab") => OpenMode::Foreground,
            Some("window") => OpenMode::Window,
            Some("incognito") => OpenMode::Incognito,
            Some("copy") => {
                return cx.write_to_clipboard(ClipboardItem::new_string(
                    bay_core::input::clean::clean_url(url),
                ));
            }
            Some("more") => {
                let site = host_label(url);
                self.search.update(cx, |field, cx| {
                    field.set_text(site, cx);
                    field.move_to_end(cx);
                });
                return cx.notify();
            }
            Some("remove") => return self.remove(vec![url.to_owned()], cx),
            _ => return,
        };
        open_from_page(&self.shell, &self.window_id, url, mode, cx);
    }
}

impl Render for HistoryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(&self.shell, &self.window_id, window, cx);
        let query = self.search.read(cx).text().to_owned();
        let space = self.space_id(cx);
        let (items, entries, profile) = {
            let b = &self.shell.read(cx).store;
            let history = b.history.get(&space).map(Vec::as_slice).unwrap_or_default();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0., |d| d.as_millis() as f64);
            let items = list_items(history, &query, now);
            let entries: HashMap<String, HistoryEntry> = items
                .iter()
                .filter_map(|i| match i {
                    HistoryItem::Page { url, .. } => history
                        .iter()
                        .find(|h| &h.url == url)
                        .map(|h| (url.clone(), h.clone())),
                    HistoryItem::Day { .. } => None,
                })
                .collect();
            (items, entries, b.engine_profile(&space))
        };
        // Selected pages no longer listed (removed elsewhere) drop out.
        self.selected.retain(|u| entries.contains_key(u));

        let actions: Vec<AnyElement> = if self.selected.is_empty() {
            vec![
                button("history-clear-data", "Clear Browsing Data…", false, &theme)
                    .on_click(cx.listener(|this, _, _, cx| this.open_clear(cx)))
                    .into_any_element(),
            ]
        } else {
            vec![
                div()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(format!(
                        "{} selected",
                        self.selected.len()
                    )))
                    .into_any_element(),
                button("history-cancel", "Cancel", false, &theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected.clear();
                        cx.notify();
                    }))
                    .into_any_element(),
                button("history-delete", "Delete", true, &theme)
                    .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx)))
                    .into_any_element(),
            ]
        };
        let header = page_header(
            &theme,
            "History",
            search_box(&theme, self.search.clone().into_any_element()),
            actions,
        );
        let dialog = self.clear_dialog(&theme, cx);
        let mut page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(color(&theme.card))
            .child(header);
        if items.is_empty() {
            let title = if query.trim().is_empty() {
                "Your browsing history appears here"
            } else {
                "No search results found"
            };
            return page
                .child(empty_state(&theme, "clock", title, None))
                .children(dialog);
        }

        let list: Vec<ListItem> = items
            .iter()
            .map(|i| {
                ListItem::new(
                    i.key(),
                    if matches!(i, HistoryItem::Day { .. }) {
                        HEADER
                    } else {
                        ROW
                    },
                )
            })
            .chain([ListItem::new("end", 40.)])
            .collect();
        let urls: Rc<Vec<String>> = Rc::new(
            items
                .iter()
                .filter_map(|i| match i {
                    HistoryItem::Page { url, .. } => Some(url.clone()),
                    HistoryItem::Day { .. } => None,
                })
                .collect(),
        );
        let row = Rc::new(RowContext {
            this: cx.entity(),
            shell: self.shell.clone(),
            window_id: self.window_id.clone(),
            profile,
            theme,
            selected: self.selected.clone(),
            urls,
        });
        page = page.child(div().flex_1().min_h_0().child(virtual_list(
            "history-list",
            &list,
            &self.scroll,
            {
                move |range, _, cx| {
                    range
                        .map(|i| match items.get(i) {
                            Some(HistoryItem::Day { label, .. }) => day_header(&row.theme, label),
                            Some(HistoryItem::Page { url, first, last }) => {
                                match entries.get(url) {
                                    Some(entry) => history_row(&row, entry, *first, *last, cx),
                                    None => div().into_any_element(),
                                }
                            }
                            None => div().into_any_element(),
                        })
                        .collect()
                }
            },
        )));
        page.children(dialog)
    }
}

/// What every row draws with and acts on.
struct RowContext {
    this: Entity<HistoryPage>,
    shell: Entity<Shell>,
    window_id: String,
    profile: String,
    theme: Theme,
    selected: HashSet<String>,
    urls: Rc<Vec<String>>,
}

fn centered() -> gpui::Div {
    div().size_full().flex().justify_center()
}

fn day_header(theme: &Theme, label: &str) -> AnyElement {
    centered()
        .child(
            div()
                .w(px(PAGE_WIDTH))
                .max_w_full()
                .h_full()
                .flex()
                .items_end()
                .pb(px(8.))
                .px(px(30.))
                .text_size(px(12.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(label.to_owned())),
        )
        .into_any_element()
}

fn history_row(
    row: &Rc<RowContext>,
    entry: &HistoryEntry,
    first: bool,
    last: bool,
    cx: &mut App,
) -> AnyElement {
    let theme = &row.theme;
    let form = form_colors(theme.dark);
    let url = entry.url.clone();
    let selected = row.selected.contains(&url);
    let selecting = !row.selected.is_empty();
    let favicon = row.shell.update(cx, |shell, _| {
        shell
            .engine
            .favicon(&row.profile, &url, entry.favicon.as_deref())
    });
    let icon = match favicon {
        Some(image) => img(image).size(px(16.)).rounded(px(3.)).into_any_element(),
        None => Icon::new("globe")
            .size(14.)
            .color(color(&theme.text_secondary))
            .into_any_element(),
    };
    let title = if entry.title.is_empty() {
        entry.url.clone()
    } else {
        entry.title.clone()
    };
    let group: SharedString = "history-row".into();
    let bg = if selected {
        color(form.selected)
    } else {
        color(form.group)
    };
    let hover = color(&theme.row_hover);

    let toggle = {
        let (row, url) = (row.clone(), url.clone());
        move |shift: bool, cx: &mut App| {
            let urls = row.urls.clone();
            row.this
                .update(cx, |page, cx| page.toggle(&url, shift, &urls, cx));
        }
    };
    let menu = {
        let (this, url) = (row.this.clone(), url.clone());
        move |cx: &mut App| this.update(cx, |page, cx| page.row_menu(&url, cx))
    };

    let body = div()
        .id(SharedString::from(format!("history-row-{url}")))
        .size_full()
        .flex()
        .items_center()
        .px(px(12.))
        .gap(px(12.))
        .bg(bg)
        .when(!selected, |d| d.hover(move |d| d.bg(hover)))
        .when(first, |d| d.rounded_t(px(RADIUS)))
        .when(last, |d| d.rounded_b(px(RADIUS)))
        .on_mouse_down(MouseButton::Right, {
            let menu = menu.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                menu(cx);
            }
        })
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .when(!selecting, |d| {
                    d.invisible().group_hover(group.clone(), |s| s.visible())
                })
                .child(
                    checkbox(
                        SharedString::from(format!("history-check-{url}")),
                        selected,
                        theme,
                    )
                    .on_click({
                        let toggle = toggle.clone();
                        move |_, _, cx| {
                            cx.stop_propagation();
                            toggle(false, cx);
                        }
                    }),
                ),
        )
        .child(
            div()
                .w(px(64.))
                .flex_none()
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(time_label(entry.last_visit.0))),
        )
        .child(
            div()
                .id(SharedString::from(format!("history-open-{url}")))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .on_click({
                    let (row, url, toggle) = (row.clone(), url.clone(), toggle.clone());
                    move |event, _, cx| {
                        let m = event.modifiers();
                        if selecting {
                            toggle(m.shift, cx);
                            return;
                        }
                        open_from_page(
                            &row.shell,
                            &row.window_id,
                            &url,
                            open_mode_for(m.platform, m.shift, m.alt, false),
                            cx,
                        );
                    }
                })
                .on_mouse_up(MouseButton::Middle, {
                    let (row, url) = (row.clone(), url.clone());
                    move |_, _, cx| {
                        open_from_page(&row.shell, &row.window_id, &url, OpenMode::Background, cx)
                    }
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_shrink_1()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_tertiary))
                        .child(SharedString::from(host_label(&url))),
                ),
        )
        .child(
            div()
                .id(SharedString::from(format!("history-more-{url}")))
                .tooltip(bay_widgets::tooltip("More actions"))
                .flex_none()
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .hover(|d| d.bg(color(form.control_hover)))
                .on_click(move |_, _, cx| menu(cx))
                .child(
                    Icon::new("ellipsis")
                        .size(13.)
                        .color(color(&theme.text_secondary)),
                ),
        );

    centered()
        .child(
            div()
                .group(group)
                .relative()
                .w(px(PAGE_WIDTH))
                .max_w_full()
                .h_full()
                .px(px(16.))
                .child(body)
                .when(!last, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(28.))
                            .right(px(28.))
                            .bottom_0()
                            .h(px(1.))
                            .bg(color(form.separator)),
                    )
                }),
        )
        .into_any_element()
}
