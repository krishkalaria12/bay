//! The command bar as it's drawn: its field, its rows and what it says about them.

use bay_runtime::command_bar::lines::{Line, whole_lines};
use bay_runtime::site::address::own_page;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, motion, space};
use bay_widgets::a11y::spoken;
use bay_widgets::ui::{
    ButtonSize, Surface, SurfaceRole, even_digits, ink, key_hint, panel_heading, surface_look,
    surface_presence, text, typed,
};
use gpui::{FontWeight, MouseButton};

use super::view::{calculation, site_icon, styled};
use super::*;

const MAX_WIDTH: f32 = 680.;
/// The tallest the bar gets, and how short a small window can make that.
const HEIGHTS: (f32, f32) = (160., 620.);
/// What the window keeps clear above and below it.
const CLEAR: f32 = 56.;
const FIELD_HEIGHT: f32 = 56.;
const ROW_HEIGHT: f32 = 40.;
const ANSWER_HEIGHT: f32 = 72.;
const HEADING_HEIGHT: f32 = 30.;
/// How many rows show before the list scrolls.
const VISIBLE_ROWS: f32 = 8.;
/// Above and below the list. The rows are cut off this far above the bar's round corners as it grows.
const LIST_PAD: f32 = space::LABEL;
/// The box every row's icon is in, and the field's.
const ICON: f32 = 20.;
/// Where a row's words start.
const WORDS: f32 = space::ROW + ICON + space::ROW;
/// How far the bar rises as it opens.
const RISE: f32 = space::LABEL;
/// How faint a cleaned-up tab's icon is.
const ARCHIVED: f32 = 0.6;

/// The bar as last drawn.
#[derive(Default)]
pub(super) struct Drawn {
    /// How many times it has opened: each opening has its own glass.
    pub(super) opened: usize,
    /// How far open it was, from 0 to 1.
    pub(super) shown: f32,
    pub(super) top: f32,
    pub(super) height: f32,
    /// The color of what the app draws behind it itself, kept while it closes.
    behind: Option<bay_theme::Rgba>,
}

fn row_height(row: &Suggestion) -> f32 {
    if matches!(row, Suggestion::Calc { .. }) {
        ANSWER_HEIGHT
    } else {
        ROW_HEIGHT
    }
}

/// The height of a message with `room` for its words: one line, or two.
fn message_height(message: &SharedString, room: f32, window: &Window) -> f32 {
    let role = TextRole::Body;
    let mut style = window.text_style();
    style.font_weight = FontWeight(f32::from(role.weight()));
    let run = style.to_run(message.len());
    let line = window
        .text_system()
        .shape_line(message.clone(), px(role.size()), &[run], None);
    let lines = if f32::from(line.width) > room { 2. } else { 1. };
    lines * role.line() + 2. * space::SMALL
}

/// What the bar says about its rows, in line with their words.
fn message_line(message: SharedString, r: &Roles) -> AnyElement {
    let line = text(TextRole::Body, r.text_second, message.clone()).id("command-bar-message");
    spoken(line, message)
        .flex_none()
        .pl(px(WORDS))
        .pr(px(space::ROW))
        .py(px(space::SMALL))
        .line_clamp(2)
        .into_any_element()
}

fn symbol(name: &str, r: &Roles) -> AnyElement {
    Icon::new(name)
        .size(TextRole::PanelTitle.size())
        .color(ink(r.icon))
        .into_any_element()
}

impl CommandBar {
    fn visit(&self, url: &str, cx: &App) -> Option<f64> {
        if let Some((_, source)) = self.source.as_ref() {
            return source.last_visit(url);
        }
        let b = self.host.store(cx);
        let space = &b
            .windows
            .get(&self.window_id)
            .filter(|w| !w.incognito)?
            .space_id;
        b.history_of(space)
            .iter()
            .take(32)
            .find(|h| h.url == url)
            .map(|h| h.last_visit.0)
    }

    fn other_space(&self, id: &str, cx: &App) -> Option<String> {
        let b = self.host.store(cx);
        let space = &b.tabs.get(id)?.space_id;
        if !self.search_tabs && space == &b.windows.get(&self.window_id)?.space_id {
            return None;
        }
        Some(b.spaces.get(space)?.name.clone())
    }

    /// Whether nothing is typed yet: the rows are where to start.
    fn at_start(&self) -> bool {
        self.scope.is_none()
            && !self.search_tabs
            && !self.page_context
            && (!self.edited || self.typed.trim().is_empty())
    }

    /// The heights of the list's titles and rows, in order.
    fn lines(&self) -> Vec<Line> {
        let mut rows = self.items.iter();
        let mut lines = Vec::with_capacity(self.items.len() + self.sections.len());
        for (title, count) in self.sections.iter().filter(|(_, count)| *count > 0) {
            lines.extend(title.map(|_| Line::Title(HEADING_HEIGHT)));
            lines.extend(
                rows.by_ref()
                    .take(*count)
                    .map(|row| Line::Row(row_height(row))),
            );
        }
        lines
    }

    fn row(
        &self,
        i: usize,
        s: &Suggestion,
        fade: f32,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = *r;
        let selected = self.selected == Some(i);
        let action = self.action_of(s);
        let past = self.history_search(s);
        let search = past.is_some() || matches!(s, Suggestion::Search { .. });
        let mut title = self.row_title(s);
        let mut detail = String::new();
        let mut metadata = String::new();
        let mut mark = None;
        let mut archived = false;
        // Search Tabs' search is a sentence about what's typed, not words that go on from it.
        let query = if (self.edited || self.search_tabs) && !(self.search_tabs && search) {
            &self.typed[..]
        } else {
            ""
        };
        let start_tab = self.at_start() && Disposition::Current.tab_target(s).is_some();
        let icon: AnyElement = match s {
            _ if action.is_some() => Icon::new(action.map_or("command", |a| a.icon.as_str()))
                .size(TextRole::Support.size())
                .color(ink(r.icon))
                .into_any_element(),
            Suggestion::Page {
                url,
                favicon,
                tab_id,
                cleaned_id,
                bookmarked,
                visited,
                ..
            } => {
                let b = self.host.store(cx);
                let now = b.now();
                let host = host_of(url);
                let navigating = i == 0
                    && past.is_none()
                    && !query.is_empty()
                    && (!self.completion.is_empty() || query.eq_ignore_ascii_case(&host));
                if let Some(group) = past {
                    let default = group.engine_url == self.engine(cx).url;
                    detail = match (default, group.filter) {
                        (true, Some(filter)) => filter.to_owned(),
                        (false, Some(filter)) => format!("{} · {filter}", group.engine),
                        (false, None) => group.engine.clone(),
                        _ => String::new(),
                    };
                } else if own_page(url).is_some() {
                    // Its title is its name: "history" after "History" says nothing.
                } else if navigating && !host.is_empty() {
                    let address = page_address(url);
                    if title != address && title != host {
                        detail = title;
                    }
                    title = if query.contains('/') { address } else { host };
                } else if (!start_tab
                    || !bay_runtime::palette_start::title_names_site(&title, &host))
                    && !title.eq_ignore_ascii_case(&host)
                {
                    detail = host;
                }
                if let Some(id) = tab_id {
                    metadata = self.other_space(id, cx).unwrap_or_default();
                    mark = Some("square.on.square");
                } else if let Some(id) = cleaned_id {
                    archived = true;
                    metadata = b
                        .cleaned_tabs_for(&self.window_id)
                        .iter()
                        .find(|item| &item.id == id)
                        .map_or_else(
                            || "Archived".into(),
                            |item| format!("Archived · {}", age(item.closed_at.0, now, true)),
                        );
                } else if *bookmarked {
                    mark = Some("bookmark");
                } else if *visited
                    && !navigating
                    && let Some(at) = self.visit(url, cx)
                {
                    metadata = age(at, now, false);
                }
                if past.is_some_and(|group| {
                    group.engine_url == self.engine(cx).url || group.filter.is_some()
                }) {
                    symbol("clock.arrow.circlepath", &r)
                } else {
                    self.favicon(url, favicon.as_deref(), &r, cx)
                }
            }
            Suggestion::Create { site, .. } => {
                self.favicon(&format!("https://{site}"), None, &r, cx)
            }
            Suggestion::Result {
                image,
                detail: text,
                ..
            } => {
                detail = text.clone();
                if let Some(image) = image {
                    site_icon(Some(image.clone()), "", space::BLOCK, &r)
                } else {
                    let name = if self.synced_row(s).is_some() {
                        "desktopcomputer"
                    } else {
                        "doc.text.magnifyingglass"
                    };
                    symbol(name, &r)
                }
            }
            Suggestion::Emoji { value, .. } => div()
                .text_size(px(TextRole::Title.size()))
                .child(SharedString::from(value.clone()))
                .into_any_element(),
            Suggestion::Scope { scope } => {
                detail.clone_from(&scope.host);
                symbol("magnifyingglass.circle", &r)
            }
            _ => symbol("magnifyingglass", &r),
        };
        let icon = div()
            .size(px(ICON))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(action.is_some(), |d| {
                d.rounded(px(corner::MARK)).bg(ink(r.control))
            })
            .when(archived, |d| d.opacity(ARCHIVED))
            .child(icon);
        let hint = action.and_then(|a| a.hint.as_deref());
        let submit = self.submit_label(s);
        let trailing = typed(div(), TextRole::Support)
            .flex()
            .items_center()
            .flex_none()
            .gap(px(space::LABEL))
            .text_color(ink(r.text_second))
            .font_features(even_digits())
            .when(!metadata.is_empty(), |d| {
                d.child(SharedString::from(metadata.clone()))
            })
            .when_some(mark, |d, name| {
                d.child(
                    Icon::new(name)
                        .size(TextRole::Support.size())
                        .color(ink(r.icon)),
                )
            })
            .when_some(hint, |d, hint| d.child(key_hint(&r, hint)))
            .when(selected && !submit.is_empty(), |d| d.child(submit))
            .when(selected, |d| d.child(key_hint(&r, "↩")));
        let label = if let Some(group) = past {
            format!("{title}, searched {}", group.engine)
        } else if submit.is_empty() {
            title.clone()
        } else {
            format!("{title}, {submit}")
        };
        let label = if metadata.is_empty() {
            label
        } else {
            format!("{label}, {metadata}")
        };
        // The keyboard stays in the field, so a screen reader is told the row the arrows are on.
        let said = (selected && self.keyboard_selection).then(|| {
            let detail = if detail.is_empty() {
                String::new()
            } else {
                format!("{detail}, ")
            };
            let place = format!("{} of {}", i + 1, self.items.len());
            spoken(
                div().id("said").absolute().inset_0(),
                format!("{label}, {detail}{place}"),
            )
        });
        let bar = cx.entity();
        let row = s.clone();
        div()
            .id(("suggestion", i))
            .relative()
            .children(said)
            .h(px(row_height(s)))
            .flex_none()
            .px(px(space::ROW))
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .rounded(px(corner::nested(corner::PALETTE, space::SMALL)))
            .when(fade < 1. && self.fading_rows.contains(&i), |d| {
                d.opacity(fade)
            })
            .when(selected, |d| d.bg(ink(r.selected)))
            .when(!selected, |d| d.hover(move |d| d.bg(ink(r.hovered))))
            .role(Role::ListBoxOption)
            .aria_label(SharedString::from(label))
            .aria_selected(selected)
            .when(self.synced_row(s).is_some(), |d| {
                let row = row.clone();
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |bar, _, window, cx| {
                        bar.synced_menu(row.clone(), window, cx);
                    }),
                )
            })
            .on_click(move |event, window, cx| {
                let modifiers = event.modifiers();
                let disposition = if modifiers.secondary(cx) || modifiers.alt {
                    Disposition::NewTab
                } else if modifiers.shift {
                    Disposition::NewWindow
                } else {
                    Disposition::Current
                };
                let row = row.clone();
                bar.update(cx, |bar, cx| {
                    bar.choose(Some(row), disposition, false, window, cx)
                });
            })
            .map(|d| match s {
                Suggestion::Calc {
                    expression, value, ..
                } => d.child(calculation(&r, expression, value)),
                _ => d
                    .child(icon.mr(px(space::TIGHT)))
                    .child(
                        typed(div(), TextRole::Body)
                            .flex_shrink(1.)
                            .min_w_0()
                            .truncate()
                            .text_color(ink(if archived { r.text_second } else { r.text }))
                            .child(styled(title, query, search)),
                    )
                    .child(
                        typed(div(), TextRole::Support)
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_color(ink(r.text_second))
                            .when(!detail.is_empty(), |d| {
                                d.child(styled(detail, if search { "" } else { query }, false))
                            }),
                    ),
            })
            .child(trailing)
            .into_any_element()
    }

    fn favicon(
        &self,
        url: &str,
        icon: Option<&str>,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let profile = {
            let b = self.host.store(cx);
            b.windows
                .get(&self.window_id)
                .map(|w| b.engine_profile(&w.space_id))
                .unwrap_or_default()
        };
        let image = self
            .host
            .profile_icon(&profile, url, icon, cx)
            .or_else(|| self.host.bundled_icon(url, r.dark));
        site_icon(image, url, space::BLOCK, r)
    }

    fn leading_icon(&self, theme: &Theme, r: &Roles, cx: &mut Context<Self>) -> AnyElement {
        if let Some(scope) = &self.scope {
            return self.scope_chip(scope, theme, r, cx);
        }
        let page = if self.page_context {
            let b = self.host.store(cx);
            b.active_tab_id_ref(&self.window_id, None)
                .and_then(|id| b.tabs.get(id))
                .map(|t| (t.url.clone(), t.favicon.clone()))
        } else if !self.completion.is_empty()
            && self.selected == Some(0)
            && let Some(row @ Suggestion::Page { url, favicon, .. }) = self.items.first()
            && self.history_search(row).is_none()
        {
            Some((url.clone(), favicon.clone()))
        } else {
            None
        };
        div()
            .size(px(ICON))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(match page {
                Some((url, favicon)) => self.favicon(&url, favicon.as_deref(), r, cx),
                None => symbol("magnifyingglass", r),
            })
            .into_any_element()
    }

    /// A site's search as a chip before the field: its icon and name, on its own color.
    fn scope_chip(
        &self,
        scope: &SearchScope,
        theme: &Theme,
        r: &Roles,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let own = scope
            .color
            .as_deref()
            .map(|color| theme.roles(Ground::Color(color)));
        let fill = own.map_or(r.selected, |own| own.ground[0]);
        let r = own.as_ref().unwrap_or(r);
        let icon = self.favicon(&format!("https://{}", scope.host), None, r, cx);
        div()
            .h(px(ButtonSize::Regular.height()))
            .flex_none()
            .rounded(px(corner::CONTROL))
            .px(px(space::SMALL))
            .gap(px(space::LABEL))
            .flex()
            .items_center()
            .bg(ink(fill))
            .child(icon)
            .child(
                text(TextRole::PanelTitle, r.text, scope.name.clone())
                    .max_w(px(220.))
                    .truncate(),
            )
            .into_any_element()
    }

    fn style_field(&self, r: &Roles, cx: &mut Context<Self>) {
        let placeholder: SharedString = match &self.scope {
            Some(scope) => format!("Search {}", scope.name).into(),
            None if self.search_tabs => "Search Tabs".into(),
            None => "Search or enter address".into(),
        };
        let selection = bay_theme::Rgba { a: 0.3, ..r.accent };
        self.field.update(cx, |field, cx| {
            field.style(ink(r.text_faint).into(), TextRole::Prompt.size(), cx);
            field.set_metrics(TextRole::Prompt.line(), 0., cx);
            field.set_ink(ink(r.text).into(), ink(selection).into(), cx);
            field.set_placeholder(placeholder, cx);
        });
    }

    fn field_row(&self, theme: &Theme, r: &Roles, cx: &mut Context<Self>) -> AnyElement {
        let offer = (self.edited
            && self.scope.is_none()
            && !self.search_tabs
            && !self.field.read(cx).is_composing())
        .then(|| self.tab_scope(cx))
        .flatten();
        // The field's text is in line with the rows' words.
        let left = if self.scope.is_some() {
            space::ROW
        } else {
            space::SMALL + space::ROW
        };
        div()
            .h(px(FIELD_HEIGHT))
            .flex_none()
            .pl(px(left))
            .pr(px(space::BLOCK))
            .flex()
            .items_center()
            .gap(px(space::ROW))
            .child(self.leading_icon(theme, r, cx))
            .when(self.search_tabs, |d| {
                d.child(text(
                    TextRole::Support,
                    r.text_second,
                    if self.regular_window(cx) {
                        "All Spaces"
                    } else {
                        "Private window"
                    },
                ))
            })
            .child(
                typed(div(), TextRole::Prompt)
                    .flex_1()
                    .min_w_0()
                    .text_color(ink(r.text))
                    .capture_action(cx.listener(
                        |this, _: &bay_widgets::text_input::Backspace, window, cx| {
                            this.record_rejection(window, cx);
                        },
                    ))
                    .child(self.field.clone()),
            )
            .when_some(offer, |d, scope| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(space::LABEL))
                        .child(
                            text(
                                TextRole::Support,
                                r.text_second,
                                format!("Search {}", scope.name),
                            )
                            .max_w(px(160.))
                            .truncate(),
                        )
                        .child(key_hint(r, "Tab")),
                )
            })
            .into_any_element()
    }

    /// The rows under their titles, as `child_index` counts them.
    fn rows(&self, fade: f32, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut list = Vec::with_capacity(self.items.len() + self.sections.len());
        let mut at = 0;
        for (title, count) in &self.sections {
            if let Some(title) = title
                && *count > 0
            {
                list.push(
                    panel_heading(r, *title, None)
                        .h(px(HEADING_HEIGHT))
                        .px(px(space::ROW))
                        .into_any_element(),
                );
            }
            for (i, item) in self.items.iter().enumerate().skip(at).take(*count) {
                list.push(self.row(i, item, fade, r, cx));
            }
            at += *count;
        }
        list
    }

    /// What ↩ does to a row, shown on the selection when the row's own title doesn't already say it.
    fn submit_label(&self, row: &Suggestion) -> &'static str {
        if Disposition::Current.tab_target(row).is_some() {
            return "Switch to Tab";
        }
        match row {
            Suggestion::Page {
                cleaned_id: Some(_),
                ..
            } => "Restore Tab",
            Suggestion::Page { .. } | Suggestion::Result { .. } => "Open",
            Suggestion::Search { .. } => "Search the web",
            Suggestion::Calc { .. } => "Copy Answer",
            Suggestion::Emoji { .. } => "Copy Emoji",
            _ => "",
        }
    }
}

impl Render for CommandBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Extension and plugin changes refresh windows independently of the browser store.
        if let Some(revision) = &self.addons
            && self.edited
            && self.scope.is_none()
            && !self.search_tabs
            && self.typed.trim().chars().nth(1).is_some()
            && *revision != self.host.addon_revision(&self.window_id, cx)
        {
            self.refresh(cx);
        }
        let open = self.is_open(cx);
        let role = SurfaceRole::Palette;
        let Some(shown) = surface_presence("command-bar-shown", role, open, window, cx) else {
            self.drawn.shown = 0.;
            self.release_source(cx);
            return div().into_any_element();
        };
        let theme = bay_parts::page::page_theme(self.host.store(cx), &self.window_id, window);
        let look = surface_look(role, &theme, window);
        let r = look.roles;
        self.style_field(&r, cx);

        let little = self
            .host
            .store(cx)
            .windows
            .get(&self.window_id)
            .is_some_and(|w| w.is_small());
        let bar_height = if little {
            bay_widgets::layout::LITTLE_BAY_BAR_HEIGHT
        } else {
            0.
        };
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = (vw - 2. * space::BLOCK).clamp(0., MAX_WIDTH);
        // The field's place comes from the tallest the bar can be here, so nothing in the list moves it.
        let tallest = (FIELD_HEIGHT + 1. + 2. * LIST_PAD + ROW_HEIGHT * VISIBLE_ROWS)
            .min((vh - bar_height - CLEAR).clamp(HEIGHTS.0, HEIGHTS.1));
        let top = bar_height + ((vh - bar_height - tallest) / 2.).max(space::BLOCK);

        let message = self
            .message()
            .map(|message| SharedString::from(message.replace('\n', " ")));
        let said = message.as_ref().map_or(0., |message| {
            let room = width - 2. * space::SMALL - WORDS - space::ROW - space::HAIR;
            message_height(message, room, window)
        });
        // Search Tabs says what it found first; elsewhere what's said is the end of the list.
        let (above, below) = if self.search_tabs {
            (message, None)
        } else {
            (None, message)
        };
        let mut lines = self.lines();
        lines.extend(below.is_some().then_some(Line::Row(said)));
        let listed: f32 = lines.iter().map(Line::height).sum();
        let line = !self.at_start() && (listed > 0. || above.is_some());
        let head =
            FIELD_HEIGHT + if line { 1. } else { 0. } + if above.is_some() { said } else { 0. };
        let pad = if listed > 0. || above.is_some() {
            LIST_PAD
        } else {
            0.
        };
        let target = head + 2. * pad + whole_lines(&lines, tallest - head - 2. * pad);

        let now = bay_widgets::clock::now();
        let reduced = cx.reduce_motion();
        let waiting = self.waiting();
        let (height, moving) = self
            .height
            .frame(target, waiting, motion::SWITCH, now, reduced);
        let height = height.min(tallest);
        let fade = if reduced || self.fading_rows.is_empty() {
            1.
        } else {
            ((now - self.height.changed) / motion::HOVER).clamp(0., 1.) as f32
        };
        if moving || fade < 1. {
            window.request_animation_frame();
        }
        if open {
            self.drawn.behind =
                bay_parts::page::page_behind(self.host.store(cx), &self.window_id, &theme);
        }
        self.drawn.shown = shown;
        self.drawn.top = top;
        self.drawn.height = height;

        // The sidebar (or the top strip) keeps its clicks: activating a tab also closes the palette.
        let (inset_left, inset_right, inset_top) = if little {
            (0., 0., bar_height)
        } else {
            let b = self.host.store(cx);
            let top_layout = b
                .windows
                .get(&self.window_id)
                .and_then(|w| w.tab_layout.as_deref())
                .or(b.settings.str("tabLayout"))
                == Some("top");
            let right = b.settings.str("sidebarPosition") == Some("right") && !top_layout;
            match (top_layout, right) {
                (true, _) => (0., 0., bay_widgets::layout::TOP_STRIP_HEIGHT),
                (false, true) => (0., self.sidebar_width, 0.),
                (false, false) => (self.sidebar_width, 0., 0.),
            }
        };

        // The list has the height it's going to have, and the lower edge uncovers it.
        let list = div()
            .id("command-bar-rows")
            .flex_none()
            .h(px((target - head - 2. * pad).max(0.)))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .role(Role::ListBox)
            .aria_label(if self.search_tabs {
                "Open tabs"
            } else {
                "Suggestions"
            })
            .children(self.rows(fade, &r, cx))
            .children(below.map(|message| message_line(message, &r)));
        let content = div()
            .h(px(height))
            .flex()
            .flex_col()
            .child(self.field_row(&theme, &r, cx))
            .when(line, |d| {
                d.child(div().h(px(1.)).flex_none().bg(ink(r.separator)))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .my(px(pad))
                    .px(px(space::SMALL))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .children(above.map(|message| message_line(message, &r)))
                    .child(list),
            );
        let mut surface = Surface::new(("command-bar-surface", self.drawn.opened), &look)
            .shown(shown)
            .child(content);
        if let Some(behind) = self.drawn.behind {
            surface = surface.behind(behind);
        }
        let palette = div()
            .id("command-bar")
            .absolute()
            .top(px(top + RISE * (1. - shown)))
            .left(px((vw - width) / 2.))
            .w(px(width))
            .when(open, |d| {
                d.key_context("CommandBar")
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::dismiss))
                    .on_action(cx.listener(Self::open))
                    .on_action(cx.listener(Self::open_new_tab))
                    .on_action(cx.listener(Self::open_alt_new_tab))
                    .on_action(cx.listener(Self::open_shift))
                    .on_action(cx.listener(Self::force_search))
                    .on_action(cx.listener(Self::open_dot_com))
                    .on_action(cx.listener(Self::open_dot_com_window))
                    .on_action(cx.listener(Self::next))
                    .on_action(cx.listener(Self::previous))
                    .on_action(cx.listener(Self::tab_key))
                    .on_action(cx.listener(Self::on_leave_scope))
                    .on_action(cx.listener(Self::on_forget))
                    .on_action(
                        cx.listener(|this, _: &CopyLink, _, cx| this.copy_link("copyUrl", cx)),
                    )
                    .on_action(cx.listener(|this, _: &CopyMarkdownLink, _, cx| {
                        this.copy_link("copyUrlAsMarkdown", cx)
                    }))
            })
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .role(Role::Dialog)
            .aria_label(if self.new_tab {
                "New Tab"
            } else {
                "Command bar"
            })
            .child(surface);
        deferred(
            div()
                .absolute()
                .inset_0()
                .when(!open, |d| d.pointer_events_none())
                .child(
                    div()
                        .id("command-bar-dismiss")
                        .absolute()
                        .top(px(inset_top))
                        .left(px(inset_left))
                        .right(px(inset_right))
                        .bottom_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_panel(cx);
                            }),
                        ),
                )
                .child(palette),
        )
        .with_priority(1)
        .into_any_element()
    }
}
