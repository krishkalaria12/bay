//! The search over Settings: one list of what it finds, with Return opening the one highlighted, the mark on the row it
//! led to, and what a setting needs before it does anything.

use bay_platform::capabilities::{self, CURRENT};
use bay_runtime::settings_nav::{Found, Need, Only, Page, Setting, find};
use bay_theme::design::{Roles, TextRole, corner, motion, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{self, Button, ButtonKind, ButtonSize, MenuRow, ink};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::{SearchEnd, SettingsWindow, controls, section_tile};

gpui::actions!(settings_search, [OpenFound, NextFound, PreviousFound]);

const CONTEXT: &str = "SettingsSearch";

pub fn bind_keys(cx: &mut App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("enter", OpenFound, Some(CONTEXT)),
        KeyBinding::new("down", NextFound, Some(CONTEXT)),
        KeyBinding::new("up", PreviousFound, Some(CONTEXT)),
    ]);
}

/// How long a row stays marked before its tint fades.
const MARKED: f64 = 1.6;

pub(crate) struct Search {
    field: Entity<TextInput>,
    /// What it held when it was last looked at.
    query: String,
    /// Which of what it found Return opens.
    highlighted: usize,
    /// How this search ended is told, so giving it up isn't told again.
    told: bool,
    /// What a search asked for that needs a setting first.
    wanted: Option<Found>,
    /// When the marked row was marked.
    marked: Option<f64>,
}

impl Search {
    pub fn new(cx: &mut Context<SettingsWindow>) -> Self {
        let field = cx.new(|cx| {
            let mut field = TextInput::new(
                bay_runtime::desktop_text::label("settings.search.placeholder"),
                cx,
            );
            field.set_accessibility_label(
                bay_runtime::desktop_text::label("settings.search.placeholder"),
                cx,
            );
            field.set_tab_navigation(true, cx);
            field
        });
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        Self {
            field,
            query: String::new(),
            highlighted: 0,
            told: false,
            wanted: None,
            marked: None,
        }
    }

    pub fn field(&self) -> &Entity<TextInput> {
        &self.field
    }
}

/// Where a setting is, as a search says it: "General", "General › Ask before".
fn path(page: Page) -> String {
    match page.under() {
        Some(section) => format!("{section} › {}", page.display_title()),
        None => page.display_title().to_owned(),
    }
}

/// What the development harness calls something found.
fn id_of(found: Found) -> &'static str {
    match found {
        Found::Setting(setting) => setting.id(),
        Found::Page(page) => page.id,
    }
}

fn offered(only: Only) -> bool {
    match only {
        Only::Mac => CURRENT.mac_integration,
        Only::AppIcon => CURRENT.app_icon,
        Only::LittleBay => CURRENT.little_bay_global,
        Only::WebKit => CURRENT.webkit_pages,
        Only::WindowControlsBar => CURRENT.window_controls_bar,
    }
}

impl SettingsWindow {
    /// Whether the setting's row or the page is there to go to.
    pub(crate) fn offers(&self, found: Found, cx: &App) -> bool {
        let shown = match found {
            Found::Setting(
                Setting::AutomaticUpdateChecks
                | Setting::AutomaticUpdateDownloads
                | Setting::UpdateChannel
                | Setting::TidyDownloads,
            ) => self.host.updates(cx).available,
            Found::Setting(Setting::SyncFolder) => self.host.syncing().is_some(),
            Found::Setting(setting) => setting.only().is_none_or(offered),
            Found::Page(page) => page.need != Some(Need::Sync) || self.host.syncing().is_some(),
        };
        shown && capabilities::settings_pane(found.page().id)
    }

    fn find(&self, query: &str, cx: &App) -> Vec<Found> {
        find(query, |found| self.offers(found, cx))
    }

    fn found(&self, cx: &App) -> Vec<Found> {
        self.find(self.search.field.read(cx).text(), cx)
    }

    pub(crate) fn unmet(&self, found: Found, cx: &App) -> Option<Need> {
        let syncing = self.host.syncing() == Some(true);
        found.unmet(&self.host.store(cx).settings, syncing)
    }

    fn tell_search(&mut self, end: SearchEnd) {
        if !std::mem::replace(&mut self.search.told, true) {
            self.host.search_ended(end);
        }
    }

    /// The window closes: a search that found nothing was given up.
    pub(crate) fn give_up_search(&mut self, cx: &App) {
        let searching = !self.search.field.read(cx).text().trim().is_empty();
        if searching && self.found(cx).is_empty() {
            self.tell_search(SearchEnd::NotFound);
        }
    }

    /// A changed search starts at its first result; one emptied without having found anything was given up.
    pub(crate) fn follow_search(&mut self, cx: &App) {
        let query = self.search.field.read(cx).text().to_owned();
        if query == self.search.query {
            return;
        }
        let last = std::mem::replace(&mut self.search.query, query);
        if self.search.query.trim().is_empty() && self.find(&last, cx).is_empty() {
            self.tell_search(SearchEnd::NotFound);
        }
        self.search.highlighted = 0;
        self.search.told = false;
    }

    fn highlight(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.follow_search(cx);
        let count = self.found(cx).len();
        if count > 0 {
            let at = self.search.highlighted.min(count - 1);
            self.search.highlighted = if forward {
                (at + 1) % count
            } else {
                (at + count - 1) % count
            };
            cx.notify();
        }
    }

    fn open_highlighted(&mut self, cx: &mut Context<Self>) {
        self.follow_search(cx);
        match self.found(cx).get(self.search.highlighted) {
            Some(&found) => self.open_found(found, cx),
            None => self.give_up_search(cx),
        }
    }

    fn open_found(&mut self, found: Found, cx: &mut Context<Self>) {
        self.tell_search(if self.unmet(found, cx).is_some() {
            SearchEnd::NeedsAnother
        } else {
            SearchEnd::Opened
        });
        self.go_found(found, cx);
    }

    /// To what a search found: a page, or a setting's row. One that needs a setting goes to that first.
    pub(crate) fn go_found(&mut self, found: Found, cx: &mut Context<Self>) {
        if let Some(need) = self.unmet(found, cx) {
            self.show_setting(need.decided_by(), cx);
            self.search.wanted = Some(found);
            return;
        }
        match found {
            Found::Setting(setting) => self.show_setting(setting, cx),
            Found::Page(page) => self.go(page.id, cx),
        }
    }

    /// To a setting's page, scrolled to its row, which is marked for a moment.
    fn show_setting(&mut self, setting: Setting, cx: &mut Context<Self>) {
        self.go(setting.page().id, cx);
        self.search.marked = Some(bay_widgets::clock::now());
        controls::set_mark(Some(setting));
        self.scroll_to_mark = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs_f64(MARKED))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// The page shown was chosen some other way: nothing in it is marked or asked for.
    pub(crate) fn forget_mark(&mut self) {
        self.scroll_to_mark = false;
        self.scroll_animation = None;
        self.search.wanted = None;
        self.search.marked = None;
        controls::set_mark(None);
    }

    /// Fades the mark once it has been there long enough.
    pub(crate) fn fade_mark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(marked) = self.search.marked else {
            return;
        };
        let fading = (bay_widgets::clock::now() - marked - MARKED) / motion::PANEL;
        if fading < 0. {
            return;
        }
        if fading >= 1. || cx.reduce_motion() {
            // A row its pane never drew isn't looked for any longer.
            self.scroll_to_mark = false;
            self.search.marked = None;
            controls::set_mark(None);
        } else {
            controls::fade_mark(1. - fading as f32);
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// The search field, and what it found while there's something in it.
    pub(crate) fn search_view(
        &self,
        roles: &Roles,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let field = div()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &OpenFound, _, cx| this.open_highlighted(cx)))
            .on_action(cx.listener(|this, _: &NextFound, _, cx| this.highlight(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousFound, _, cx| this.highlight(false, cx)))
            .child(controls::search_field(roles, &self.search.field, cx))
            .into_any_element();
        if self.search.field.read(cx).text().trim().is_empty() {
            return (field, None);
        }
        let found = self.found(cx);
        let results = if found.is_empty() {
            div()
                .id("settings-found-none")
                .role(gpui::Role::Status)
                .aria_label(bay_runtime::desktop_text::label("settings.search.empty"))
                .p(px(space::SMALL))
                .child(ui::text(
                    TextRole::Body,
                    roles.text_second,
                    bay_runtime::desktop_text::label("settings.search.empty"),
                ))
                .into_any_element()
        } else {
            let highlighted = self.search.highlighted.min(found.len() - 1);
            let rows: Vec<MenuRow> = found
                .into_iter()
                .enumerate()
                .map(|(index, found)| self.found_row(found, index == highlighted, roles, cx))
                .collect();
            div()
                .id("settings-found")
                .role(gpui::Role::ListBox)
                .aria_label(bay_runtime::desktop_text::label("desktop.results"))
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .children(rows)
                .into_any_element()
        };
        (field, Some(results))
    }

    fn found_row(
        &self,
        found: Found,
        highlighted: bool,
        roles: &Roles,
        cx: &mut Context<Self>,
    ) -> MenuRow {
        let (id, place) = match found {
            Found::Setting(setting) => (setting.id(), Some(path(setting.page()))),
            Found::Page(page) => (page.id, page.under().map(str::to_owned)),
        };
        let under = match self.unmet(found, cx) {
            Some(need) => Some(format!("Needs {}", need.words())),
            None => place,
        };
        let row = MenuRow::new(
            SharedString::from(format!("found-{id}")),
            found.title(),
            roles,
        )
        .lead(section_tile(found.page()))
        .when_some(under, MenuRow::under);
        row.role(gpui::Role::ListBoxOption)
            .selected(highlighted)
            .on_click(cx.listener(move |this, _, _, cx| this.open_found(found, cx)))
    }

    /// Above the page of a setting something needs, however far that's scrolled: what needs it, and the way back once it's so.
    pub(crate) fn needed_view(
        &mut self,
        roles: &Roles,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let wanted = self.search.wanted?;
        let unmet = self.unmet(wanted, cx);
        let words = match unmet {
            Some(need) => format!(
                "“{}” needs {}. {}",
                wanted.title(),
                need.words(),
                need.remedy(),
            ),
            None => format!("“{}” is available now.", wanted.title()),
        };
        let go = unmet.is_none().then(|| {
            Button::new("settings-go-wanted", "Go to It", roles)
                .kind(ButtonKind::Main)
                .size(ButtonSize::Small)
                .on_click(cx.listener(move |this, _, _, cx| this.go_found(wanted, cx)))
        });
        let notice = div()
            .id("settings-needed")
            .role(gpui::Role::Status)
            .aria_label(SharedString::from(words.clone()))
            .flex_none()
            .w_full()
            .px(px(space::ROW))
            .py(px(space::ITEM))
            .flex()
            .items_center()
            .gap(px(space::ROW))
            .rounded(px(corner::CARD))
            .bg(ink(roles.selected))
            .child(
                ui::text(TextRole::Body, roles.text, words)
                    .flex_1()
                    .min_w_0(),
            )
            .children(go);
        Some(notice.into_any_element())
    }

    /// Types into the search for the development harness.
    pub(crate) fn dev_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.search
            .field
            .update(cx, |field, cx| field.set_text(query, cx));
    }

    /// What the search shows, without what was typed.
    pub(crate) fn search_state(&self, cx: &App) -> serde_json::Value {
        let found: Vec<&str> = self.found(cx).into_iter().map(id_of).collect();
        serde_json::json!({
            "length": self.search.field.read(cx).text().len(),
            "found": found,
            "highlighted": self.search.highlighted,
            "wanted": self.search.wanted.map(id_of),
            "marked": controls::marked().map(|(setting, strength)| (setting.id(), strength)),
            "markedDrawn": controls::mark_bounds().is_some(),
        })
    }
}
