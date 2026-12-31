//! bay://history: the space's pages, newest first under a heading for each day, searched as typed. A click opens a page
//! as its modifiers ask; the checkboxes pick pages to remove together.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use bay_host::HostExt;
use bay_parts::page::{Host, date_style, open_from_page, page_favicon, page_theme};
use bay_runtime::history_page::{
    DateStyle, HistoryItem, ListKey, host_label, list_items, site_beside, time_label,
};
use bay_runtime::open::{OpenMode, open_mode_for};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_state::store::HistoryEntry;
use bay_theme::design::{Ground, Roles, TextRole, space};
use bay_widgets::list_keys::{Ask, ListKeys};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{
    Button, ButtonKind, Checkbox, Field, IconButton, IconButtonSize, ListRow, Notice, by_width,
    column, column_margin, group_slice, page_header, picked_count, style_field, text,
};
use bay_widgets::{ListItem, ListRows, MenuItem, virtual_list_shared};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};

/// A row with the group's edge round it, and a day's heading.
const ROW: f32 = ListRow::HEIGHT + 2. * space::TIGHT;
const HEADING: f32 = 44.;
/// The row under the pointer, whose icon gives its place to its checkbox.
const HOVERED: &str = "history-row";
/// The room for "12:45 PM".
const TIME: f32 = 60.;
/// The narrowest page whose rows name their site, and whose rows say when.
const WITH_SITE: f32 = 420.;
const WITH_TIME: f32 = 300.;

pub struct HistoryPage {
    host: Host,
    window_id: String,
    tab_id: String,
    search: Entity<TextInput>,
    /// The query the address asked for (bay://history?q=…); a new one replaces what's typed.
    initial: String,
    selected: Rc<HashSet<String>>,
    last_clicked: Option<String>,
    keys: ListKeys,
    /// What it showed last, kept until something it was made from changes.
    listing: Option<Rc<Listing>>,
    /// Clear Browsing Data, while it shows.
    clear: Option<Entity<super::clear_data::ClearData>>,
}

impl HistoryPage {
    pub fn new(
        host: Host,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = Self::address_query(&host, tab_id, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new("Search history", cx);
            field.set_text(initial.clone(), cx);
            field.move_to_end(cx);
            field
        });
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        host.observe_in(window, cx, |this: &mut Self, _, cx| {
            this.take_clear_request(cx);
            let initial = Self::address_query(&this.host, &this.tab_id, cx);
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
            host,
            window_id: window_id.to_owned(),
            tab_id: tab_id.to_owned(),
            search,
            initial,
            selected: Rc::default(),
            last_clicked: None,
            keys: ListKeys::new(cx),
            listing: None,
            clear: None,
        }
    }

    /// ⇧⌘⌫ (clearBrowsingData) asked this window's History, shown, for the dialog.
    fn take_clear_request(&mut self, cx: &mut Context<Self>) {
        let (w, tab) = (self.window_id.clone(), self.tab_id.clone());
        let asked = self.host.store(cx).active_tab_id(&w, None).as_deref() == Some(tab.as_str())
            && self.host.take_clear_request(&w, cx);
        if asked {
            self.open_clear(cx);
        }
    }

    fn open_clear(&mut self, cx: &mut Context<Self>) {
        let space = self.space_id(cx);
        let (host, w) = (self.host.clone(), Some(self.window_id.clone()));
        let dialog = cx.new(|_| super::clear_data::ClearData::new(host, space, w));
        cx.subscribe(
            &dialog,
            |this, _, _: &super::clear_data::ClearDataDone, cx| {
                this.clear = None;
                cx.notify();
            },
        )
        .detach();
        self.clear = Some(dialog);
        cx.notify();
    }

    fn address_query(host: &Host, tab_id: &str, cx: &App) -> String {
        host.store(cx)
            .tabs
            .get(tab_id)
            .map(|t| bay_state::model::internal_query(&t.url))
            .unwrap_or_default()
    }

    fn space_id(&self, cx: &App) -> String {
        self.host
            .store(cx)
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
            Rc::make_mut(&mut self.selected).extend(urls[a..=b].iter().cloned());
        } else {
            let selected = Rc::make_mut(&mut self.selected);
            if !selected.remove(url) {
                selected.insert(url.to_owned());
            }
        }
        self.last_clicked = Some(url.to_owned());
        cx.notify();
    }

    fn remove(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let space = self.space_id(cx);
        self.host.edit(cx, |b| b.remove_history(&space, &urls));
        let selected = Rc::make_mut(&mut self.selected);
        for url in &urls {
            selected.remove(url);
        }
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let ask = ConfirmOptions::new(
            if self.selected.len() == 1 {
                "Remove this page?"
            } else {
                "Remove these pages?"
            },
            if self.selected.len() == 1 {
                "It’s removed from this space’s history."
            } else {
                "They’re removed from this space’s history."
            },
            "Remove",
        )
        .destructive()
        .within(&self.window_id);
        let weak = cx.weak_entity();
        self.host.when_confirmed(
            ask,
            cx,
            Box::new(move |cx| {
                let _ = weak.update(cx, |this, cx| {
                    let urls = std::mem::take(&mut this.selected).iter().cloned().collect();
                    this.remove(urls, cx);
                });
            }),
        );
    }

    fn open(&self, url: &str, mode: OpenMode, cx: &mut App) {
        open_from_page(&self.host, &self.window_id, url, mode, cx);
    }

    fn key(
        &mut self,
        event: &KeyDownEvent,
        urls: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ask) = self.keys.key(event, urls, window, cx) else {
            return;
        };
        cx.stop_propagation();
        cx.notify();
        let Some(url) = self.keys.at(urls).and_then(|at| urls.get(at)).cloned() else {
            return;
        };
        match ask {
            Ask::Moved { extend: true } => {
                Rc::make_mut(&mut self.selected).insert(url.clone());
                self.last_clicked = Some(url);
            }
            Ask::Moved { extend: false } => {}
            Ask::Open(m) => {
                self.open(
                    &url,
                    open_mode_for(m.secondary(cx), m.shift, m.alt, false),
                    cx,
                );
            }
            Ask::Pick => self.toggle(&url, false, urls, cx),
            Ask::All => Rc::make_mut(&mut self.selected).extend(urls.iter().cloned()),
            Ask::Remove if self.selected.is_empty() => self.remove(vec![url], cx),
            Ask::Remove => self.delete_selected(cx),
        }
    }

    /// The row's menu.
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
        let Some(origin) = self.host.menu_parent(&self.window_id, cx) else {
            return;
        };
        let this = cx.weak_entity();
        let url = url.to_owned();
        let space = self.space_id(cx);
        origin.show(items.into(), cx, move |answer, cx| {
            let Ok(choice) = answer else { return };
            let _ = this.update(cx, |this, cx| {
                let url = url.as_str();
                if this.space_id(cx) != space
                    || !this.host.store(cx).tabs.contains_key(&this.tab_id)
                {
                    return;
                };
                let mode = match choice.as_deref() {
                    Some("tab") => OpenMode::Foreground,
                    Some("window") => OpenMode::Window,
                    Some("incognito") => OpenMode::Incognito,
                    Some("copy") => {
                        return bay_widgets::copy_text(&bay_core::input::clean::clean_url(url), cx);
                    }
                    Some("more") => {
                        let site = host_label(url);
                        this.search.update(cx, |field, cx| {
                            field.set_text(site, cx);
                            field.move_to_end(cx);
                        });
                        return cx.notify();
                    }
                    Some("remove") => return this.remove(vec![url.to_owned()], cx),
                    _ => return,
                };
                open_from_page(&this.host, &this.window_id, url, mode, cx);
            });
        });
    }
}

impl Render for HistoryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        let r = theme.roles(Ground::Page);
        style_field(&self.search, &r, cx);
        let query = self.search.read(cx).text().to_owned();
        let space = self.space_id(cx);
        let style = date_style();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0., |d| d.as_millis() as f64);
        let b = self.host.store(cx);
        let key = ListKey::new(b.history_revision(&space), &query, now, style);
        let history = b.history_of(&space);
        let (profile, cleared) = (b.engine_profile(&space), history.is_empty());
        let kept = self.listing.take().filter(|l| l.key == key);
        let listing = kept.unwrap_or_else(|| {
            let items = list_items(history, &query, now, style);
            let listing = Listing::new(key, items);
            // Selected pages no longer listed (removed elsewhere) drop out.
            if !self.selected.is_empty() {
                let listed: HashSet<&String> = listing.urls.iter().collect();
                Rc::make_mut(&mut self.selected).retain(|u| listed.contains(u));
            }
            Rc::new(listing)
        });
        self.listing = Some(listing.clone());

        let actions: Vec<AnyElement> = if self.selected.is_empty() {
            vec![
                Button::new("history-clear-data", "Clear Browsing Data…", &r)
                    .on_click(cx.listener(|this, _, _, cx| this.open_clear(cx)))
                    .into_any_element(),
            ]
        } else {
            vec![
                picked_count(&r, self.selected.len()).into_any_element(),
                Button::new("history-cancel", "Cancel", &r)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected = Rc::default();
                        cx.notify();
                    }))
                    .into_any_element(),
                Button::new("history-remove", "Remove", &r)
                    .kind(ButtonKind::Destructive)
                    .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx)))
                    .into_any_element(),
            ]
        };
        let search = Field::search(&self.search, &r).into_any_element();
        let panel = ("history", &self.window_id, &self.tab_id, &space);
        let positions = cx.default_global::<bay_widgets::PanelPositions>();
        let scroll = positions.get(panel, &query);
        let page_width = Rc::new(Cell::new(f32::INFINITY));
        let body = if listing.items.is_empty() {
            scroll.clear();
            if cleared {
                positions.clear(panel);
            }
            if query.trim().is_empty() {
                Notice::empty("clock", "No history yet", &r).detail("Pages you visit appear here.")
            } else {
                Notice::no_matches(&r)
            }
            .into_any_element()
        } else {
            let width = page_width.clone();
            self.list(
                listing, &scroll, r, space, profile, style, width, window, cx,
            )
        };
        div()
            .relative()
            .size_full()
            .child(by_width(move |width, _, _| {
                page_width.set(width);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(page_header(
                        &r,
                        width,
                        column_margin(width),
                        "History",
                        Some(search),
                        actions,
                    ))
                    .child(div().flex_1().min_h_0().child(body))
                    .into_any_element()
            }))
            .children(self.clear.clone())
    }
}

impl HistoryPage {
    #[allow(clippy::too_many_arguments)]
    fn list(
        &mut self,
        listing: Rc<Listing>,
        scroll: &bay_widgets::PanelScroll,
        roles: Roles,
        space: String,
        profile: String,
        style: DateStyle,
        width: Rc<Cell<f32>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let handle = scroll.rows(&listing.rows).clone();
        let urls = listing.urls.clone();
        let current = self.keys.current(&urls, window, cx);
        let current = current.and_then(|at| urls.get(at).cloned());
        self.keys.reveal(&handle, |at| listing.bands[at]);
        let row = Rc::new(RowContext {
            this: cx.entity(),
            width,
            space,
            profile,
            style,
            roles,
            selected: self.selected.clone(),
            current,
            urls: urls.clone(),
        });
        div()
            .id("history")
            .size_full()
            .role(gpui::Role::List)
            .aria_label("History")
            .track_focus(self.keys.focus())
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.key(event, &urls, window, cx);
            }))
            .child(virtual_list_shared(
                "history-list",
                listing.rows.layout.clone(),
                &handle,
                move |range, _, cx| {
                    range
                        .map(|i| match listing.items.get(i) {
                            Some(HistoryItem::Day { label, .. }) => heading(&row.roles, label),
                            Some(HistoryItem::Page {
                                url,
                                entry,
                                first,
                                last,
                            }) => {
                                let page = row.this.read(cx);
                                let entry = page.host.store(cx).history_of(&row.space).get(*entry);
                                match entry.filter(|e| e.url == *url).cloned() {
                                    Some(entry) => column(group_slice(
                                        &row.roles,
                                        *first,
                                        *last,
                                        div().group(HOVERED).child(history_row(&row, &entry, cx)),
                                    ))
                                    .into_any_element(),
                                    None => div().into_any_element(),
                                }
                            }
                            None => div().into_any_element(),
                        })
                        .collect()
                },
            ))
            .into_any_element()
    }
}

/// The list as it's shown: made for all of the history, so only when `key` changes.
struct Listing {
    key: ListKey,
    items: Vec<HistoryItem>,
    rows: ListRows,
    /// Each page's address, and its row's top and height.
    urls: Rc<Vec<String>>,
    bands: Vec<(f32, f32)>,
}

impl Listing {
    fn new(key: ListKey, items: Vec<HistoryItem>) -> Self {
        let list: Vec<ListItem> = items
            .iter()
            .map(|i| {
                let height = match i {
                    HistoryItem::Day { .. } => HEADING,
                    HistoryItem::Page { .. } => ROW,
                };
                ListItem::new(i.key(), height)
            })
            .chain([ListItem::new("end", space::PAGE)])
            .collect();
        let rows = ListRows::new(&list);
        let (urls, bands) = items
            .iter()
            .enumerate()
            .filter_map(|(at, item)| match item {
                HistoryItem::Page { url, .. } => Some((url.clone(), rows.layout.band(at)?)),
                HistoryItem::Day { .. } => None,
            })
            .unzip();
        Self {
            key,
            items,
            rows,
            urls: Rc::new(urls),
            bands,
        }
    }
}

/// What every row draws with and acts on.
struct RowContext {
    this: Entity<HistoryPage>,
    /// The page's, once it's laid out.
    width: Rc<Cell<f32>>,
    space: String,
    profile: String,
    style: DateStyle,
    roles: Roles,
    selected: Rc<HashSet<String>>,
    /// The page the keyboard is on.
    current: Option<String>,
    urls: Rc<Vec<String>>,
}

fn heading(roles: &Roles, day: &str) -> AnyElement {
    column(
        div()
            .size_full()
            .flex()
            .items_end()
            // A row's words start past its group's edge.
            .px(px(space::ROW + 1.))
            .pb(px(space::SMALL))
            .child(text(TextRole::Section, roles.text, day.to_owned()).truncate()),
    )
    .into_any_element()
}

/// A page's icon, or its checkbox in the same place while there's something to pick.
fn icon_or_check(icon: impl IntoElement, check: Checkbox, picking: bool) -> impl IntoElement {
    div()
        .flex_none()
        .relative()
        .size(px(space::BLOCK))
        .child(
            div()
                .when(picking, |d| d.invisible())
                .group_hover(HOVERED, |d| d.invisible())
                .child(icon),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .when(!picking, |d| {
                    d.invisible().group_hover(HOVERED, |d| d.visible())
                })
                .child(check),
        )
}

fn history_row(row: &Rc<RowContext>, entry: &HistoryEntry, cx: &mut App) -> ListRow {
    let r = &row.roles;
    let url: Rc<str> = entry.url.as_str().into();
    let selecting = !row.selected.is_empty();
    let selected = row.selected.contains(&entry.url);
    let host = row.this.read(cx).host.clone();
    let icon = page_favicon(
        host.as_ref(),
        &row.profile,
        &url,
        entry.favicon.as_deref(),
        r,
        cx,
    );
    let title = if entry.title.is_empty() {
        &entry.url
    } else {
        &entry.title
    };
    let (time, site) = (
        time_label(entry.last_visit.0, row.style),
        site_beside(title, &url),
    );
    let current = row.current.as_deref() == Some(&url);
    let toggle = {
        let (row, url) = (row.clone(), url.clone());
        move |shift: bool, cx: &mut App| {
            row.this
                .update(cx, |page, cx| page.toggle(&url, shift, &row.urls, cx));
        }
    };
    let menu = {
        let (this, url) = (row.this.clone(), url.clone());
        move |cx: &mut App| this.update(cx, |page, cx| page.row_menu(&url, cx))
    };
    let id = |part: &str| SharedString::from(format!("history-{part}-{url}"));
    let check = Checkbox::new(id("check"), format!("Select {title}"), selected, r)
        .mark_only()
        .on_click({
            let toggle = toggle.clone();
            move |event, _, cx| {
                cx.stop_propagation();
                toggle(event.modifiers().shift, cx);
            }
        });
    let more = IconButton::new(id("more"), "ellipsis", "More Actions", r)
        .size(IconButtonSize::Small)
        .on_click({
            let menu = menu.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                menu(cx);
            }
        });
    let name = [Some(title.as_str()), site.as_deref(), Some(&time)];
    let name = name.into_iter().flatten().collect::<Vec<_>>().join(", ");
    ListRow::new(id("row"), title.clone(), r)
        .name(name)
        .role(gpui::Role::ListItem)
        .selected(selected)
        .current(current)
        .when(row.width.get() >= WITH_TIME, |d| {
            d.lead(
                text(TextRole::Support, r.text_second, time)
                    .flex_none()
                    .w(px(TIME)),
            )
        })
        .lead(icon_or_check(icon, check, selecting || current))
        .when_some(
            site.filter(|_| row.width.get() >= WITH_SITE),
            ListRow::beside,
        )
        .control(more)
        .on_click({
            let (row, url) = (row.clone(), url.clone());
            move |event, _, cx| {
                let m = event.modifiers();
                if selecting {
                    return toggle(m.shift, cx);
                }
                row.this.update(cx, |page, cx| {
                    page.keys.put(&url, &row.urls);
                    let mode = open_mode_for(m.secondary(cx), m.shift, m.alt, false);
                    page.open(&url, mode, cx);
                });
            }
        })
        .on_menu(move |_, cx| menu(cx))
        .dress({
            let this = row.this.clone();
            move |d| {
                d.on_mouse_up(MouseButton::Middle, move |_, _, cx| {
                    this.update(cx, |page, cx| page.open(&url, OpenMode::Background, cx));
                })
            }
        })
}
