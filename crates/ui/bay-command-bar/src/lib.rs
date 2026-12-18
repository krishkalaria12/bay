//! The command bar (components/commandBar/CommandBar.tsx, open.ts): ⌘L navigates the shown tab, ⌘T opens a new one.
//! Rows come from bay-core's suggestions over the space's tabs, history, bookmarks and cleaned-up tabs, with the search
//! engine's own. The field completes addresses and previous searches. ↑↓ (and ⌃N/⌃P) move through the rows,
//! ⇥ fills in the completion or searches the site the text names, ↩ opens the row, ⌘↩ and ⌥↩ in a new tab, ⇧↩ in a new
//! window (or the top result of a site search), ⌘⇧↩ searches what was typed, ⌃↩ adds www. and .com.

use bay_core::input::engines::{SearchEngine, suggest_request_url};
use bay_core::input::scope_suggest::scope_suggest_request;
use bay_core::input::site_search::{SearchScope, find_scope_with_host, scoped_search_url};
use bay_core::input::suggest::{SuggestEngine, SuggestOptions, Suggestion};
use bay_core::input::url::resolve_input;
use bay_platform::{about, desktop, dialogs, net};
use bay_runtime::bar_actions::{BarAction, addons, bar_actions, shown_actions};
use bay_runtime::command_bar::{
    ACTION, CommandBarSource, ROW_LIMIT, SearchGroup, SuggestionRequests, action_row, fill_text,
    forgettable, page_address, row_markdown_link, row_url, same_destination, scoped_rows,
    strip_scheme, suggestion_source, title_of, top_result_url,
};
use bay_runtime::palette_menu::PaletteAction;
use bay_state::store::{CreateWindow, NewTab};
use bay_widgets::text_input::{CompositionCommitted, TextChanged, TextInput};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, Role, SharedString,
    Window, actions, deferred, div, img, prelude::*, px,
};

use bay_host::{AppHost, HostExt};
use std::rc::Rc;

pub type Host = Rc<dyn CommandBarHost>;

/// Only the kind and position of a choice cross the diagnostics boundary.
pub enum RowKind {
    Page,
    History,
    Tab,
    Archived,
    Bookmark,
    PastSearch,
    Search,
    Prediction,
    Command,
    Create,
    Calculator,
    Emoji,
    Scope,
    Result,
}

/// App commands, plugin contributions and profile-specific browser state.
pub trait CommandBarHost: AppHost {
    fn query_timing(&self, started: bool);
    fn sync_revision(&self) -> u64;
    fn synced_tabs(
        &self,
        window: &str,
        query: &str,
        cx: &App,
    ) -> Vec<bay_core::sync::tab_search::SyncedTabMatch>;
    fn synced_tab_opened(&self, tab: &str, percent: i32, cx: &App);
    fn discovered_scope(
        &self,
        window: &str,
        text: &str,
        prefix: bool,
        cx: &App,
    ) -> Option<SearchScope>;
    fn site_search_used(&self, window: &str, cx: &App);
    fn completion_opened(&self);
    fn completion_rejected(&self);
    fn row_chosen(&self, kind: RowKind, rank: usize);
    fn history_search_opened(&self);
    fn revision(&self, cx: &App) -> u64;
    fn runs(&self, command: &str) -> bool;
    fn plugin_provider(&self, window: &str, query: &str, cx: &App)
    -> Option<(String, u64, String)>;
    fn plugin_suggestions(
        &self,
        request: (String, u64, String),
        cx: &mut App,
    ) -> gpui::Task<Vec<Suggestion>>;
    fn addon_revision(&self, window: &str, cx: &App) -> addons::Revision;
    fn addon_actions(&self, window: &str, cx: &App) -> Vec<BarAction>;
    fn run_action(&self, window: &str, id: &str, cx: &mut App);
    fn dispatch_menu(&self, command: &str, cx: &App);
}

mod menu;
mod network;
mod synced;
mod view;

use bay_core::input::url::host_of;
use bay_runtime::command_bar::presentation::{BarHeight, age};
use bay_widgets::palette::footer_group;
pub use view::tab_icon;

use menu::Side;
use view::{PaletteSurface, footer_button, keycaps, section_title, site_icon};

actions!(
    command_bar,
    [
        Dismiss,
        Open,
        OpenNewTab,
        OpenAltNewTab,
        OpenShift,
        ForceSearch,
        OpenDotCom,
        OpenDotComWindow,
        Next,
        Previous,
        TabKey,
        LeaveScope,
        RowMenu,
        AppMenu,
        Forget,
        CopyLink,
        CopyMarkdownLink,
    ]
);

const PALETTE_FIELD_HEIGHT: f32 = 56.;
const PALETTE_FOOTER_HEIGHT: f32 = 46.;
const PALETTE_ROW_HEIGHT: f32 = 40.;
const CALCULATION_ROW_HEIGHT: f32 = 72.;
const PALETTE_VISIBLE_ROWS: f32 = 8.;
const PALETTE_LIST_TOP: f32 = 6.;
const PALETTE_MAX_WIDTH: f32 = 680.;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(key_bindings(cfg!(target_os = "macos")));
    menu::bind_keys(cx);
}

fn key_bindings(macos: bool) -> Vec<KeyBinding> {
    let c = Some("CommandBar");
    let mut keys = vec![
        KeyBinding::new("escape", Dismiss, c),
        KeyBinding::new("enter", Open, c),
        KeyBinding::new("alt-enter", OpenAltNewTab, c),
        KeyBinding::new("shift-enter", OpenShift, c),
        KeyBinding::new("down", Next, c),
        KeyBinding::new("ctrl-n", Next, c),
        KeyBinding::new("up", Previous, c),
        KeyBinding::new("ctrl-p", Previous, c),
        KeyBinding::new("tab", TabKey, c),
        KeyBinding::new("shift-tab", Previous, c),
        KeyBinding::new("backspace", LeaveScope, c),
        KeyBinding::new("shift-backspace", Forget, c),
    ];
    if macos {
        keys.extend([
            KeyBinding::new("ctrl-enter", OpenDotCom, c),
            KeyBinding::new("cmd-enter", OpenNewTab, c),
            KeyBinding::new("cmd-shift-enter", ForceSearch, c),
            KeyBinding::new("ctrl-shift-enter", OpenDotComWindow, c),
            KeyBinding::new("cmd-k", RowMenu, c),
            KeyBinding::new("cmd-/", AppMenu, c),
            KeyBinding::new("shift-cmd-c", CopyLink, c),
            KeyBinding::new("alt-shift-cmd-c", CopyMarkdownLink, c),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-enter", OpenNewTab, c),
            KeyBinding::new("ctrl-shift-enter", ForceSearch, c),
            KeyBinding::new("ctrl-k", RowMenu, c),
            KeyBinding::new("ctrl-/", AppMenu, c),
            KeyBinding::new("shift-ctrl-c", CopyLink, c),
            KeyBinding::new("alt-shift-ctrl-c", CopyMarkdownLink, c),
        ]);
    }
    keys
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Disposition {
    Current,
    NewTab,
    NewWindow,
}

pub struct CommandBar {
    host: Host,
    window_id: String,
    field: Entity<TextInput>,
    focus: FocusHandle,
    /// The panel session the bar shows; a new one starts it over.
    session: Option<String>,
    new_tab: bool,
    /// Search Tabs (⇧⌘A): the rows are the window's tabs, nothing else.
    search_tabs: bool,
    initial: String,
    /// What the person typed (the field also shows the completion after it).
    typed: String,
    edited: bool,
    /// The completion is off after a deletion, until the next character typed.
    suppress_completion: bool,
    items: Vec<Suggestion>,
    sync_revision: u64,
    synced_tabs: Vec<bay_core::sync::tab_search::SyncedTabMatch>,
    /// The commands among the rows (`action_row`), by what `action_of` finds them.
    actions: Vec<BarAction>,
    /// Reuse the page's contributions while typing.
    addons: Option<addons::Revision>,
    available_actions: Vec<BarAction>,
    completion: String,
    /// The selected row; None while the field holds the page's own address unedited.
    selected: Option<usize>,
    keyboard_selection: bool,
    requests: SuggestionRequests,
    network: network::Network,
    hovered: Option<usize>,
    height: BarHeight,
    fading_rows: Vec<usize>,
    scope: Option<SearchScope>,
    /// What was typed before a scope was entered (Backspace on its chip puts it back).
    scope_from: String,
    sidebar_width: f32,
    /// The rows' sections: each one's title and how many rows it holds.
    sections: Vec<(Option<&'static str>, usize)>,
    /// What a row shows beside its title when it says so itself (a page action's link).
    details: Vec<Option<String>>,
    /// A frequent site's host, by row: forgetting it forgets the whole site.
    hosts: Vec<Option<String>>,
    /// ⌘L on a page, nothing typed: the rows are that page's actions.
    page_context: bool,
    menu: Option<menu::BarMenu>,
    theme_placeholder: String,
    scroll: gpui::ScrollHandle,
    presence: bay_runtime::overlay_motion::Presence,
    menu_presence: bay_runtime::overlay_motion::Presence,
    /// The tabs, history and bookmarks suggestions are drawn from, and the store revision they were read at.
    source: Option<(u64, Rc<CommandBarSource>)>,
}

impl CommandBar {
    /// The background replay's field, rows, selection and live presence values.
    pub fn dev_state(&self, cx: &App) -> serde_json::Value {
        let now = bay_widgets::clock::now();
        serde_json::json!({
            "typed": self.typed, "completion": self.completion, "selected": self.selected,
            "scope": self.scope, "rows": self.items, "sections": self.sections,
            "pageContext": self.page_context, "newTab": self.new_tab,
            "open": self.presence.target(), "progress": self.presence.value(now, cx.reduce_motion()),
            "moving": self.presence.moving(now, cx.reduce_motion()),
            "menu": self.dev_menu_state(cx),
        })
    }

    pub fn new(host: Host, window_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextInput::new("Search or enter address", cx));
        cx.subscribe_in(&field, window, |this, field, _: &TextChanged, _, cx| {
            let text = field.read(cx).text().to_owned();
            this.typed_changed(text, cx);
        })
        .detach();
        cx.subscribe_in(
            &field,
            window,
            |this, _, _: &CompositionCommitted, _, cx| {
                this.refresh(cx);
            },
        )
        .detach();
        host.observe_in(window, cx, |this, window, cx| this.follow(window, cx))
            .detach();
        Self {
            host,
            window_id,
            field,
            focus: cx.focus_handle(),
            session: None,
            new_tab: false,
            search_tabs: false,
            initial: String::new(),
            typed: String::new(),
            edited: false,
            suppress_completion: false,
            items: Vec::new(),
            sync_revision: 0,
            synced_tabs: Vec::new(),
            actions: Vec::new(),
            addons: None,
            available_actions: Vec::new(),
            completion: String::new(),
            selected: None,
            keyboard_selection: false,
            requests: SuggestionRequests::default(),
            network: Default::default(),
            hovered: None,
            height: Default::default(),
            fading_rows: Vec::new(),
            scope: None,
            scope_from: String::new(),
            sidebar_width: 0.,
            sections: Vec::new(),
            details: Vec::new(),
            hosts: Vec::new(),
            page_context: false,
            menu: None,
            theme_placeholder: String::new(),
            scroll: gpui::ScrollHandle::new(),
            presence: Default::default(),
            menu_presence: Default::default(),
            source: None,
        }
    }

    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = width;
    }

    /// A new panel session (⌘L, ⌘T): the field holds its text, all selected, and takes the keyboard.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = self.host.store(cx);
        let panel = b
            .window_ui
            .get(&self.window_id)
            .map(|ui| ui.panel.clone())
            .unwrap_or_default();
        if !panel.open {
            // Only a bar that was open (or still fading in) has anything to redraw.
            let closing = self.presence.target() || self.session.is_some();
            self.presence.set(
                false,
                0.110,
                bay_runtime::overlay_motion::Curve::InQuad,
                bay_widgets::clock::now(),
            );
            self.session = None;
            self.addons = None;
            self.sync_requests(cx);
            if closing {
                cx.notify();
            }
            return;
        }
        self.presence.set(
            true,
            0.170,
            bay_runtime::overlay_motion::Curve::OutCubic,
            bay_widgets::clock::now(),
        );
        let requests_changed = self.sync_requests(cx);
        if self.session == panel.session_id {
            let removed = self.source.as_ref().is_some_and(|(_, source)| {
                source.history_shrank(self.host.store(cx), &self.window_id)
            });
            if removed {
                self.source = None;
                if !self.field.read(cx).is_composing()
                    && (self.keyboard_selection || !self.completion.is_empty())
                {
                    self.restore_typed(cx);
                }
            }
            if requests_changed
                || removed
                || (self.sync_revision != self.host.sync_revision()
                    && (self.search_tabs || self.edited)
                    && self.scope.is_none()
                    && !self.typed.trim().is_empty())
            {
                let menu_tab = self
                    .menu
                    .as_ref()
                    .filter(|_| self.menu_presence.target())
                    .and_then(|menu| menu.target.as_ref())
                    .and_then(|row| self.synced_row(row))
                    .cloned();
                self.refresh(cx);
                if menu_tab.is_some_and(|tab| !self.synced_tabs.contains(&tab)) {
                    self.close_menu(window, cx);
                }
            }
            return;
        }
        self.addons = None;
        self.height = BarHeight::default();
        self.session.clone_from(&panel.session_id);
        self.new_tab = panel.mode.as_deref() == Some("newTab");
        self.search_tabs = panel.mode.as_deref() == Some("searchTabs");
        self.initial.clone_from(&panel.initial_text);
        // The palette shows an address without its scheme (CommandBar.tsx initial).
        self.source = None;
        self.typed = strip_scheme(&panel.initial_text).to_owned();
        self.edited = false;
        self.suppress_completion = false;
        self.scope = None;
        self.menu = None;
        self.menu_presence = Default::default();
        self.items.clear();
        self.completion.clear();
        self.hovered = None;
        let current = self.current_url(cx);
        let on_page = !self.initial.is_empty() && Some(&self.initial) == current.as_ref();
        self.selected = (self.new_tab || !on_page).then_some(0);
        self.keyboard_selection = false;
        let text = self.typed.clone();
        let end = text.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(text, 0..end, cx));
        window.focus(&self.field.focus_handle(cx), cx);
        self.refresh(cx);
    }

    fn is_open(&self, cx: &App) -> bool {
        self.host
            .store(cx)
            .window_ui
            .get(&self.window_id)
            .is_some_and(|ui| ui.panel.open)
    }

    /// The closing palette remains mounted until its page-switch fade ends.
    pub fn visible(&self, cx: &App) -> bool {
        self.is_open(cx)
            || self
                .presence
                .visible(bay_widgets::clock::now(), cx.reduce_motion())
    }

    /// Before anything is typed (usePaletteStart, currentPageActions): the page's actions for ⌘L on a page, else the
    /// window's recent tabs and the space's frequent sites.
    fn show_start(&mut self, cx: &mut Context<Self>) {
        self.source = None;
        use bay_core::input::search_history::SearchTemplates;
        use bay_runtime::palette_start::{PaletteRow, current_page_actions, palette_start_for};
        let b = self.host.store(cx);
        let active = b.active_tab_id(&self.window_id, None);
        let tab = active.as_ref().and_then(|id| b.tabs.get(id));
        let on_page = !self.new_tab
            && !self.initial.is_empty()
            && tab.is_some_and(|t| !t.url.is_empty() && t.url == self.initial);
        self.page_context = on_page && !self.edited;
        let sections = match tab.filter(|_| self.page_context) {
            Some(t) => current_page_actions(&t.url, &bay_runtime::library::lists::tab_title(t)),
            None => {
                let space = b
                    .windows
                    .get(&self.window_id)
                    .map(|w| w.space_id.clone())
                    .unwrap_or_default();
                let tabs: Vec<&bay_state::model::Tab> = b
                    .tabs
                    .values()
                    .filter(|t| t.window_id == self.window_id && t.space_id == space)
                    .collect();
                let history = b
                    .windows
                    .get(&self.window_id)
                    .filter(|w| !w.incognito)
                    .and_then(|_| b.history.get(&space))
                    .map_or(&[][..], Vec::as_slice);
                let templates = SearchTemplates::new(b.settings.search_engines());
                palette_start_for(
                    &tabs,
                    history,
                    active.as_deref().unwrap_or(""),
                    &templates,
                    bay_runtime::library::lists::tab_title,
                )
            }
        };
        self.items.clear();
        self.details.clear();
        self.hosts.clear();
        self.actions.clear();
        self.sections = sections
            .into_iter()
            .map(|section| {
                let count = section.rows.len();
                for row in section.rows {
                    match row {
                        PaletteRow::Page { suggestion, host } => {
                            self.items.push(suggestion);
                            self.details.push(None);
                            self.hosts.push(host);
                        }
                        PaletteRow::Action { action, detail } => {
                            self.items.push(action_row(&action));
                            self.details.push((!detail.is_empty()).then_some(detail));
                            self.hosts.push(None);
                            self.actions.push(action);
                        }
                    }
                }
                (section.title, count)
            })
            .collect();
        self.completion.clear();
        cx.notify();
    }

    /// The rows as one untitled section, nothing beside them but their own.
    fn one_section(&mut self) {
        self.sections = vec![(None, self.items.len())];
        self.details = vec![None; self.items.len()];
        self.hosts = vec![None; self.items.len()];
        self.page_context = false;
    }

    fn current_url(&self, cx: &App) -> Option<String> {
        let b = self.host.store(cx);
        b.active_tab_id(&self.window_id, None)
            .and_then(|id| b.tabs.get(&id))
            .map(|t| t.url.clone())
            .filter(|u| !u.is_empty())
    }

    /// The field changed: what was typed is what's before the selected completion.
    fn typed_changed(&mut self, text: String, cx: &mut Context<Self>) {
        let measure = self.regular_window(cx);
        if measure {
            self.host.query_timing(true);
        }
        // Deleting just the selected suffix leaves the original prefix unchanged.
        self.suppress_completion = text.len() <= self.typed.len() || !text.starts_with(&self.typed);
        self.typed = text;
        self.scroll.set_offset(Default::default());
        self.edited = true;
        self.selected = Some(0);
        self.keyboard_selection = false;
        self.refresh(cx);
        if measure {
            self.host.query_timing(false);
        }
    }

    fn engine(&self, cx: &App) -> SearchEngine {
        self.host.store(cx).settings.search_engine()
    }

    fn regular_window(&self, cx: &App) -> bool {
        self.host
            .store(cx)
            .windows
            .get(&self.window_id)
            .is_some_and(|w| !w.incognito)
    }

    fn suggestions_allowed(&self, cx: &App) -> bool {
        let b = self.host.store(cx);
        self.is_open(cx)
            && self.regular_window(cx)
            && b.settings
                .value("searchSuggestions")
                .and_then(|value| value.as_bool())
                != Some(false)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.height.changed = bay_widgets::clock::now();
        self.fading_rows.clear();
        self.refresh_rows(false, cx);
    }

    fn refresh_rows(&mut self, late: bool, cx: &mut Context<Self>) {
        self.sync_requests(cx);
        self.hovered = None;
        let selected = (self.keyboard_selection || late)
            .then(|| self.current_row())
            .flatten();
        self.synced_tabs.clear();
        self.sync_revision = self.host.sync_revision();
        let query = self.typed.trim().to_owned();
        if self.search_tabs {
            self.items = self.tab_rows(&query, cx);
            self.one_section();
            self.add_synced_tabs(&query, cx);
            self.completion.clear();
            self.selected = Some(0);
            cx.notify();
            return;
        }
        if self.scope.is_none() && (!self.edited || query.is_empty()) {
            return self.show_start(cx);
        }
        if let Some(scope) = self.scope.clone() {
            let url = scope_suggest_request(scope.clone(), self.typed.clone());
            let results = match self.predictions(url, cx) {
                Some(network::Reply::Site(rows)) => rows,
                _ => Vec::new(),
            };
            let rows = scoped_rows(&scope, &query, &self.engine(cx).url, results);
            if late {
                self.note_arrival(&rows);
            }
            self.items = rows;
            self.one_section();
            self.completion.clear();
            self.restore_selection(selected, late, cx);
            cx.notify();
            return;
        }
        if self.suggestions_allowed(cx)
            && !self.field.read(cx).is_composing()
            && let Some(provider) = self.host.plugin_provider(&self.window_id, &query, cx)
        {
            self.items.clear();
            self.completion.clear();
            self.actions.clear();
            self.one_section();
            if let Some(request) = self.requests.begin() {
                let suggestions = self.host.plugin_suggestions(provider.clone(), cx);
                cx.spawn(async move |bar, cx| {
                    let rows = suggestions.await;
                    let _ = bar.update(cx, |bar, cx| {
                        bar.sync_requests(cx);
                        if bar.requests.finish(request)
                            && bar.host.plugin_provider(&bar.window_id, &query, cx)
                                == Some(provider)
                        {
                            bar.note_arrival(&rows);
                            bar.items = rows;
                            bar.one_section();
                            bar.selected = (!bar.items.is_empty()).then_some(0);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            cx.notify();
            return;
        }
        let engine = self.engine(cx);
        let current_revision = self.host.revision(cx);
        let b = self.host.store(cx);
        let source = match &self.source {
            Some((revision, source)) if *revision == current_revision => source.clone(),
            _ => {
                let url = b
                    .active_tab_id(&self.window_id, None)
                    .and_then(|id| b.tabs.get(&id))
                    .map_or("", |tab| tab.url.as_str());
                self.available_actions = bar_actions(
                    b,
                    &self.window_id,
                    bay_library::boosts::available(url),
                    |id| self.host.runs(id),
                );
                self.addons = None;
                let source = std::rc::Rc::new(suggestion_source(b, &self.window_id));
                self.source = Some((current_revision, source.clone()));
                source
            }
        };
        let revision = query
            .chars()
            .nth(1)
            .map(|_| self.host.addon_revision(&self.window_id, cx));
        if self.addons != revision {
            self.available_actions
                .retain(|row| !addons::is_addon(&row.id));
            if revision.is_some() {
                self.available_actions
                    .extend(self.host.addon_actions(&self.window_id, cx));
            }
            self.addons = revision;
        }
        let actions = &self.available_actions;
        let (lead, after) = shown_actions(&query, actions);
        let exact_command = lead.is_some()
            || query
                .strip_prefix('?')
                .is_some_and(|q| shown_actions(q.trim(), actions).0.is_some());
        let endpoint = if exact_command {
            None
        } else {
            suggest_request_url(&engine, &self.typed)
        };
        let remote = match self.predictions(endpoint, cx) {
            Some(network::Reply::Engine(words)) => words,
            _ => Vec::new(),
        };
        let b = self.host.store(cx);
        let active = b.active_tab_id(&self.window_id, None);
        let options = SuggestOptions {
            limit: ROW_LIMIT,
            remote_limit: 8,
            pages_ahead: 8,
            now: b.now(),
            engine: SuggestEngine {
                name: engine.name.clone(),
                url: engine.url.clone(),
            },
            website_first: b.settings.str("commandBarPreference") != Some("search"),
            remote,
            current_tab_id: active.clone(),
            current_url: active.and_then(|id| b.tabs.get(&id)).map(|t| t.url.clone()),
            calculator_enabled: b
                .settings
                .value("calculatorEnabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        };
        let mut result = source.suggest(&self.typed, &options);
        if let Some(scope) = self
            .host
            .discovered_scope(&self.window_id, &self.typed, true, cx)
        {
            // Keep the normal Return target. Choosing the row or pressing Tab enters the chip.
            result
                .items
                .insert(result.items.len().min(1), Suggestion::Scope { scope });
        }
        let mut rows = source.with_commands(result, lead.as_ref(), &after);
        if late {
            if let Some(first) = self.items.first() {
                // Synced results are appended separately, including the selected one.
                let local = selected
                    .as_ref()
                    .filter(|row| !matches!(row, Suggestion::Result { .. }));
                source.preserve_rows(&mut rows.items, first, local);
            }
            self.note_arrival(&rows.items);
        } else {
            self.completion = if self.suppress_completion || self.field.read(cx).is_composing() {
                String::new()
            } else {
                rows.completion
            };
        }
        self.items = rows.items;
        self.one_section();
        self.add_synced_tabs(&query, cx);
        self.actions = lead.into_iter().chain(after).collect();
        self.restore_selection(selected, late, cx);
        cx.notify();
    }

    fn note_arrival(&mut self, rows: &[Suggestion]) {
        self.height.changed = bay_widgets::clock::now();
        self.fading_rows = rows
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(i, row)| (!self.items.contains(row)).then_some(i))
            .collect();
    }

    fn history_search(&self, row: &Suggestion) -> Option<&SearchGroup> {
        self.source.as_ref()?.1.search(row)
    }

    /// The field shows what was typed, then the completion selected.
    fn show_completion(&mut self, cx: &mut Context<Self>) {
        if self.completion.is_empty() {
            return;
        }
        self.field.update(cx, |field, cx| {
            field.set_completion(&self.typed, &self.completion, cx)
        });
    }

    fn restore_selection(
        &mut self,
        selected: Option<Suggestion>,
        late: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(selected) = selected
            && let Some(index) = self.items.iter().position(|row| {
                same_destination(
                    row,
                    &selected,
                    self.source.as_ref().map(|(_, s)| s.as_ref()),
                )
            })
        {
            self.selected = Some(index);
            if !late {
                self.show_keyboard_selection(index, cx);
            }
            return;
        }
        if self.keyboard_selection {
            self.keyboard_selection = false;
            self.selected = (!self.items.is_empty()).then_some(0);
            let text = self.typed.clone();
            let end = text.len();
            self.field
                .update(cx, |field, cx| field.set_text_selected(text, end..end, cx));
        }
        if !late {
            self.show_completion(cx);
        }
    }

    /// Search Tabs' rows: the window's tabs (every space's, a private window's own), most recent first, those whose
    /// name or address holds every word typed.
    fn tab_rows(&self, query: &str, cx: &App) -> Vec<Suggestion> {
        let b = self.host.store(cx);
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut tabs: Vec<&bay_state::model::Tab> = b
            .recent_tab_ids(&self.window_id)
            .iter()
            .chain(b.window_tab_ids(&self.window_id).iter())
            .filter_map(|id| b.tabs.get(id))
            .filter(|t| t.peek_of.is_none())
            .collect();
        let mut seen = std::collections::HashSet::new();
        tabs.retain(|t| seen.insert(t.id.clone()));
        tabs.into_iter()
            .filter(|t| {
                let hay = format!(
                    "{} {} {}",
                    bay_runtime::library::lists::tab_title(t),
                    t.title,
                    t.url
                )
                .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .take(40)
            .map(|t| Suggestion::Page {
                url: t.url.clone(),
                title: bay_runtime::library::lists::tab_title(t),
                favicon: t.favicon.clone(),
                tab_id: Some(t.id.clone()),
                cleaned_id: None,
                bookmarked: false,
                visited: false,
                location: None,
            })
            .collect()
    }

    // MARK: Menus

    /// The row's actions (⌘K, rowActions.ts rowMenuActions), in the palette's menu over Actions: open it as ↩ does,
    /// in a new tab, behind, copy its link, and close its tab or forget the page.
    /// With no row selected (the field holding the page's own address) it's the top row's, as the palette's selection
    /// starts there (CommandBar.tsx `items[selectedIndex]`).
    fn row_menu(&mut self, _: &RowMenu, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.current_row().or_else(|| self.items.first().cloned()) else {
            return;
        };
        self.row_menu_for(row, window, cx);
    }

    fn row_menu_for(&mut self, row: Suggestion, window: &mut Window, cx: &mut Context<Self>) {
        if self.synced_row(&row).is_some() {
            return self.synced_menu(row, window, cx);
        }
        let host = self
            .items
            .iter()
            .position(|r| r == &row)
            .and_then(|i| self.hosts.get(i)?.as_ref());
        let primary = self.submit_label(
            Some(&row),
            if self.new_tab {
                "Open in New Tab"
            } else {
                "Open"
            },
        );
        let icon = match (&row, self.action_of(&row)) {
            (_, Some(action)) => action.icon.clone(),
            (Suggestion::Emoji { .. }, _) => "doc.on.doc".to_owned(),
            _ => "arrow.up.right".to_owned(),
        };
        let mut actions = vec![PaletteAction::new("open", primary, &icon).hint("↩")];
        if let Some(_url) = row_url(&row) {
            if !self.new_tab {
                actions.push(
                    PaletteAction::new("newTab", "Open in New Tab", "plus.square.on.square")
                        .hint(bay_widgets::tokens::hint("⌘↩", "Ctrl+Enter")),
                );
            }
            let mut background = PaletteAction::new("background", "Open in Background Tab", "plus");
            if self.new_tab {
                background = background.hint(bay_widgets::tokens::hint("⌘↩", "Ctrl+Enter"));
            }
            actions.push(background);
            actions.push(
                PaletteAction::new("copy", "Copy Link", "link")
                    .hint(bay_widgets::tokens::hint("⇧⌘C", "Ctrl+Shift+C")),
            );
            if matches!(
                &row,
                Suggestion::Page {
                    tab_id: Some(_),
                    ..
                }
            ) {
                actions.push(PaletteAction::new("close", "Close Tab", "xmark").separator(true));
            } else if host.is_some() || forgettable(&row) {
                let title = if host.is_some() {
                    "Forget This Site"
                } else if self.history_search(&row).is_some() {
                    "Forget This Search"
                } else {
                    "Forget This Page"
                };
                actions.push(
                    PaletteAction::new("forget", title, "trash")
                        .hint(bay_widgets::tokens::hint("⇧⌫", "Shift+Backspace"))
                        .separator(true),
                );
            }
        }
        // An emoji's menu is titled with the emoji itself (CommandBar.tsx openRowMenu).
        let title = match &row {
            Suggestion::Emoji { value, .. } => value.clone(),
            _ => title_of(&row),
        };
        self.open_menu(Side::Right, title, actions, Some(row), window, cx);
    }

    /// The Bay menu (⌘/, appActions.ts appPaletteActions), in the palette's menu over the round button: feedback, the
    /// changelog, shortcuts, the default browser, setup, About and Settings.
    fn app_menu(&mut self, _: &AppMenu, window: &mut Window, cx: &mut Context<Self>) {
        let has_changelog = changelog_url().is_some();
        let is_default = desktop::is_default_browser();
        let mut actions = vec![PaletteAction::new(
            "sendFeedback",
            "Report a Problem",
            "text.bubble",
        )];
        if has_changelog {
            actions.push(PaletteAction::new("changelog", "Changelog", "doc.text"));
        }
        actions.push(PaletteAction::new(
            "keyboardShortcuts",
            "Keyboard Shortcuts",
            "command",
        ));
        if !is_default {
            actions.push(
                PaletteAction::new("defaultBrowser", "Make Bay the Default Browser", "globe")
                    .separator(true),
            );
        }
        actions.extend([
            PaletteAction::new("showOnboarding", "Set up Bay", "checklist").separator(is_default),
            PaletteAction::new("about", "About Bay", "info.circle").separator(true),
            PaletteAction::new("openSettings", "Settings", "gearshape")
                .hint(bay_widgets::tokens::hint("⌘,", "Ctrl+,")),
        ]);
        self.open_menu(Side::Left, "Bay".to_owned(), actions, None, window, cx);
    }

    /// Runs a menu's action; Err keeps the menu open, saying what went wrong.
    fn run_menu_action(
        &mut self,
        side: Side,
        id: &str,
        target: Option<Suggestion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if side == Side::Left {
            self.close_panel(cx);
            match id {
                "changelog" => {
                    if let Some(url) = changelog_url() {
                        self.go(&url, Disposition::NewTab, false, cx);
                    }
                }
                "about" => {
                    if bay_platform::capabilities::CURRENT.mac_integration {
                        dialogs::about_panel();
                    } else {
                        self.host.open_settings(Some("general"), None, cx);
                    }
                }
                "defaultBrowser" => desktop::set_default_browser(|_| {}),
                other => self.host.dispatch_menu(other, cx),
            }
            return Ok(());
        }
        let Some(row) = target else {
            return Ok(());
        };
        if id.starts_with("device:") || id.starts_with("resume:") || id.starts_with("behind:") {
            return self
                .open_synced(&row, id, Disposition::NewTab, cx)
                .then_some(())
                .ok_or_else(|| "This tab is no longer available.".to_owned());
        }
        let url = row_url(&row);
        match id {
            "open" => self.choose(Some(row), Disposition::Current, false, window, cx),
            "newTab" => self.choose(Some(row), Disposition::NewTab, false, window, cx),
            "background" => {
                if let Some(url) = url {
                    self.record_choice(&row, cx);
                    self.go(&url, Disposition::NewTab, true, cx);
                }
            }
            "copy" => {
                if let Some(url) = url {
                    bay_widgets::copy_text(&url, cx);
                }
            }
            "close" => {
                if let Suggestion::Page {
                    tab_id: Some(tab), ..
                } = &row
                {
                    let tab = tab.clone();
                    self.host.edit(cx, |b| b.close_tab(&tab));
                    self.refresh(cx);
                }
            }
            "forget" => self.forget(&row, cx),
            _ => {}
        }
        Ok(())
    }

    fn on_forget(&mut self, _: &Forget, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.selected_host();
        let can = !self.edited
            || self.selected.is_some_and(|i| i > 0)
            || self
                .current_row()
                .is_some_and(|row| self.history_search(&row).is_some());
        if let Some(row) = self
            .current_row()
            .filter(|row| can && (host.is_some() || forgettable(row)))
        {
            self.forget(&row, cx);
        } else {
            window.dispatch_action(Box::new(bay_widgets::text_input::Backspace), cx);
        }
    }

    /// ⇧⌫ on a visited page, or a frequent site: it leaves the space's history, and the rows.
    fn forget(&mut self, row: &Suggestion, cx: &mut Context<Self>) {
        let Some(url) = row_url(row) else {
            return;
        };
        let at = self.items.iter().position(|s| s == row);
        let host = at.and_then(|i| self.hosts.get(i).cloned().flatten());
        let group = self.history_search(row);
        let w = self.window_id.clone();
        self.host.edit(cx, |b| {
            let Some(space) = b
                .windows
                .get(&w)
                .filter(|w| !w.incognito)
                .map(|w| w.space_id.clone())
            else {
                return;
            };
            if let Some(host) = host {
                let urls: Vec<_> = b
                    .history
                    .get(&space)
                    .into_iter()
                    .flatten()
                    .filter(|h| bay_core::input::url::host_of(&h.url) == host)
                    .map(|h| h.url.clone())
                    .collect();
                b.remove_history(&space, &urls);
            } else {
                b.remove_history(
                    &space,
                    group.map_or(std::slice::from_ref(&url), |group| group.urls.as_slice()),
                );
            }
        });
        self.source = None;
        self.restore_typed(cx);
        self.refresh(cx);
        cx.notify();
    }

    /// ⇧⌘C: the page's link from its own actions (`page_action`, ⌥ for Markdown), else the selected row's.
    fn copy_link(&mut self, page_action: &str, cx: &mut Context<Self>) {
        if self.page_context {
            self.run_action(page_action, cx);
        } else if let Some(row) = self.current_row() {
            let text = if page_action == "copyUrlAsMarkdown" {
                row_markdown_link(&row)
            } else {
                row_url(&row)
            };
            if let Some(text) = text {
                bay_widgets::copy_text(&text, cx);
            }
        }
    }

    // MARK: Keys

    fn restore_typed(&mut self, cx: &mut Context<Self>) {
        self.keyboard_selection = false;
        self.selected = Some(0);
        self.suppress_completion = true;
        self.completion.clear();
        self.scroll.set_offset(Default::default());
        let end = self.typed.len();
        self.field.update(cx, |field, cx| {
            field.set_text_selected(self.typed.clone(), end..end, cx)
        });
    }

    // Backspace is handled inside TextInput. Observe its action before deletion so
    // pasting, undoing, or editing a different selection never counts as rejection.
    fn record_rejection(&self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::EntityInputHandler;
        if self.selected != Some(0) || self.completion.is_empty() || !self.regular_window(cx) {
            return;
        }
        let start = self.typed.encode_utf16().count();
        let suffix = start..start + self.completion.encode_utf16().count();
        if self.field.update(cx, |field, cx| {
            !field.is_composing()
                && field
                    .selected_text_range(false, window, cx)
                    .is_some_and(|s| s.reversed && s.range == suffix)
        }) {
            self.host.completion_rejected();
        }
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_presence.target() {
            return self.close_menu(window, cx);
        }
        if self.scope.is_some() {
            return self.leave_scope(false, cx);
        }
        if self.keyboard_selection || !self.completion.is_empty() {
            self.record_rejection(window, cx);
            self.restore_typed(cx);
            // Enter now submits the original text, even if the top row is a page.
            self.selected = self.items.iter().position(|row| {
                matches!(
                    row,
                    Suggestion::Search {
                        suggested: false,
                        ..
                    }
                )
            });
            if let Some(index) = self.selected {
                self.scroll.scroll_to_item(self.child_index(index));
            }
            cx.notify();
            return;
        }
        self.close_panel(cx);
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as isize;
        let at = self.selected.map_or(-1, |s| s as isize);
        let next = ((at + delta).max(-1) + len) % len;
        self.selected = Some(next as usize);
        self.keyboard_selection = true;
        self.scroll.scroll_to_item(self.child_index(next as usize));
        self.show_keyboard_selection(next as usize, cx);
        cx.notify();
    }

    fn show_keyboard_selection(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == 0 && !self.completion.is_empty() {
            return self.show_completion(cx);
        }
        // Arrowing through results fills the field with the row, as Chrome's omnibox. The top row keeps what was typed
        // unless it's a page the field doesn't spell out; the rows before anything is typed fill nothing.
        let idle = self.scope.is_none() && (!self.edited || self.typed.trim().is_empty());
        let top_fills = index == 0
            && matches!(self.items.first(), Some(Suggestion::Page { url, .. })
                if *url != resolve_input(&self.typed, &self.engine(cx).url));
        let row = &self.items[index];
        let fill = if matches!(
            row,
            Suggestion::Search {
                suggested: false,
                ..
            }
        ) {
            None
        } else if !idle && (index > 0 || top_fills) {
            fill_text(row, self.history_search(row))
        } else {
            None
        };
        let text = fill.unwrap_or_else(|| self.typed.clone());
        let end = text.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(text, end..end, cx));
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn previous(&mut self, _: &Previous, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    /// ⇥: into the site's search the text names, else the completion accepted, else the next row.
    fn tab_key(&mut self, _: &TabKey, _: &mut Window, cx: &mut Context<Self>) {
        if self.scope.is_none()
            && let Some(scope) = self.tab_scope(cx)
        {
            return self.enter_scope(scope, cx);
        }
        if self.selected == Some(0) && !self.completion.is_empty() {
            self.typed = format!("{}{}", self.typed, self.completion);
            self.completion.clear();
            self.suppress_completion = true;
            let text = self.typed.clone();
            let end = text.len();
            self.field
                .update(cx, |field, cx| field.set_text_selected(text, end..end, cx));
            return self.refresh(cx);
        }
        self.step(1, cx);
    }

    fn tab_scope(&self, cx: &App) -> Option<SearchScope> {
        let b = self.host.store(cx);
        if let Some(site) = self
            .host
            .discovered_scope(&self.window_id, &self.typed, false, cx)
        {
            return Some(site);
        }
        find_scope_with_host(&self.typed, &b.settings.search_engines(), |host| {
            self.source
                .as_ref()
                .is_some_and(|(_, source)| source.knows_host(host))
        })
    }

    fn enter_scope(&mut self, scope: SearchScope, cx: &mut Context<Self>) {
        self.scope_from = std::mem::take(&mut self.typed);
        self.scope = Some(scope);
        self.items.clear();
        self.completion.clear();
        self.selected = Some(0);
        self.keyboard_selection = false;
        self.field.update(cx, |field, cx| field.set_text("", cx));
        self.refresh(cx);
    }

    fn leave_scope(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.scope = None;
        self.keyboard_selection = false;
        self.selected = Some(0);
        if restore {
            self.typed = std::mem::take(&mut self.scope_from);
        }
        let text = self.typed.clone();
        let end = text.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(text, end..end, cx));
        self.suppress_completion = true;
        self.refresh(cx);
    }

    fn on_leave_scope(&mut self, _: &LeaveScope, _: &mut Window, cx: &mut Context<Self>) {
        if self.scope.is_some() && self.typed.is_empty() {
            self.leave_scope(true, cx);
        }
    }

    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_row();
        self.choose(current, Disposition::Current, false, window, cx);
    }

    fn open_new_tab(&mut self, _: &OpenNewTab, window: &mut Window, cx: &mut Context<Self>) {
        // From the new tab panel, ⌘↩ opens the row behind the current tab.
        let background = self.new_tab;
        let current = self.current_row();
        self.choose(current, Disposition::NewTab, background, window, cx);
    }

    fn open_alt_new_tab(&mut self, _: &OpenAltNewTab, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_row();
        self.choose(current, Disposition::NewTab, false, window, cx);
    }

    /// ⇧↩: a site search's top result, else the row in a new window.
    fn open_shift(&mut self, _: &OpenShift, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_row();
        if let Some(row @ Suggestion::Search { query, .. }) = &current
            && self.scope.is_none()
        {
            self.record_choice(row, cx);
            return self.go(&top_result_url(query), Disposition::Current, false, cx);
        }
        self.choose(current, Disposition::NewWindow, false, window, cx);
    }

    fn force_search(&mut self, _: &ForceSearch, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let engine = self.engine(cx);
        let url = match self.scope.clone() {
            Some(scope) => scoped_search_url(scope, text, engine.url),
            None => bay_core::input::url::search_url_for(&engine.url, &text),
        };
        self.go(&url, Disposition::Current, false, cx);
    }

    fn dot_com(&mut self, disposition: Disposition, cx: &mut Context<Self>) {
        let text = self.typed.trim().to_owned();
        if text.is_empty() || text.contains(|c: char| c.is_whitespace() || ".:/".contains(c)) {
            return;
        }
        self.go(&format!("https://www.{text}.com"), disposition, false, cx);
    }

    fn open_dot_com(&mut self, _: &OpenDotCom, _: &mut Window, cx: &mut Context<Self>) {
        self.dot_com(Disposition::Current, cx);
    }

    fn open_dot_com_window(
        &mut self,
        _: &OpenDotComWindow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dot_com(Disposition::NewWindow, cx);
    }

    fn current_row(&self) -> Option<Suggestion> {
        self.selected.and_then(|i| self.items.get(i)).cloned()
    }

    /// The command a row runs, when it's one.
    fn action_of(&self, row: &Suggestion) -> Option<&BarAction> {
        let Suggestion::Create { id, .. } = row else {
            return None;
        };
        let id = id.strip_prefix(ACTION)?;
        self.actions.iter().find(|a| a.id == id)
    }

    /// Runs a command in the bar's window, the bar closed (runBarAction).
    fn run_action(&mut self, id: &str, cx: &mut Context<Self>) {
        let (w, id) = (self.window_id.clone(), id.to_owned());
        let origin = self.addons.as_ref().and_then(|revision| {
            self.available_actions
                .iter()
                .any(|row| row.id == id)
                .then(|| revision.clone())
        });
        self.host.edit(cx, |b| {
            b.close_panel(&w);
            b.set_focused_window(&w);
        });
        let host = self.host.clone();
        cx.defer(move |cx| {
            if !addons::is_addon(&id)
                || origin.is_some_and(|revision| revision.allows(&id, &host.addon_revision(&w, cx)))
            {
                host.run_action(&w, &id, cx);
            }
        });
    }

    // MARK: Opening

    fn record_choice(&self, row: &Suggestion, cx: &App) {
        if !self.regular_window(cx) {
            return;
        }
        // Clicks and context-menu actions need not target the keyboard selection.
        let Some(rank) = self.items.iter().position(|item| item == row) else {
            return;
        };
        let past_search = self.history_search(row).is_some();
        let kind = match row {
            Suggestion::Page {
                tab_id: Some(_), ..
            } => RowKind::Tab,
            Suggestion::Page {
                cleaned_id: Some(_),
                ..
            } => RowKind::Archived,
            Suggestion::Page {
                bookmarked: true, ..
            } => RowKind::Bookmark,
            Suggestion::Page { .. } if past_search => RowKind::PastSearch,
            Suggestion::Page { visited: true, .. } => RowKind::History,
            Suggestion::Page { .. } => RowKind::Page,
            Suggestion::Search {
                suggested: true, ..
            } => RowKind::Prediction,
            Suggestion::Search { .. } => RowKind::Search,
            Suggestion::Create { id, .. } if id.starts_with(ACTION) => RowKind::Command,
            Suggestion::Create { .. } => RowKind::Create,
            Suggestion::Calc { .. } => RowKind::Calculator,
            Suggestion::Emoji { .. } => RowKind::Emoji,
            Suggestion::Scope { .. } => RowKind::Scope,
            Suggestion::Result { .. } => RowKind::Result,
        };
        self.host.row_chosen(kind, rank);
        if rank == 0 && self.selected == Some(0) && !self.completion.is_empty() {
            self.host.completion_opened();
        }
        if past_search {
            self.host.history_search_opened();
        }
    }

    fn choose(
        &mut self,
        row: Option<Suggestion>,
        disposition: Disposition,
        background: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine(cx);
        let Some(row) = row else {
            // The page's own address, unedited: ↩ reloads nothing, it just closes.
            let text = if self.edited {
                self.typed.clone()
            } else {
                self.initial.clone()
            };
            if let Some(scope) = self.scope.clone() {
                return self.go(
                    &scoped_search_url(scope, text.trim().to_owned(), engine.url),
                    disposition,
                    background,
                    cx,
                );
            }
            if text.trim().is_empty()
                || (!self.edited && Some(&text) == self.current_url(cx).as_ref())
            {
                return self.close_panel(cx);
            }
            return self.go(
                &resolve_input(&text, &engine.url),
                disposition,
                background,
                cx,
            );
        };
        if let Some(tab) = self.synced_row(&row) {
            let first = &tab.sources[0];
            if disposition == Disposition::Current && (tab.sources.len() > 1 || first.percent > 0) {
                return self.synced_menu(row, window, cx);
            }
            let verb = if background { "behind" } else { "device" };
            let action = format!("{verb}:{}", first.device_id);
            if !self.open_synced(&row, &action, disposition, cx) {
                self.refresh(cx);
            }
            return;
        }
        self.record_choice(&row, cx);
        if let Some(id) = self.action_of(&row).map(|a| a.id.clone()) {
            return self.run_action(&id, cx);
        }
        match row {
            Suggestion::Page {
                url,
                tab_id,
                cleaned_id,
                ..
            } => {
                if let Some(target) = tab_id
                    .filter(|_| disposition == Disposition::Current && !background && !self.new_tab)
                {
                    let w = self.window_id.clone();
                    return self.host.edit(cx, |b| {
                        b.close_panel(&w);
                        let window = b
                            .tabs
                            .get(&target)
                            .map(|t| t.window_id.clone())
                            .filter(|w| !w.is_empty());
                        b.activate(&target, window.as_deref());
                        if let Some(shown) = b.tabs.get(&target).map(|t| t.window_id.clone()) {
                            b.set_focused_window(&shown);
                        }
                    });
                }
                if let Some(entry) =
                    cleaned_id.filter(|_| disposition == Disposition::Current && !background)
                {
                    let w = self.window_id.clone();
                    return self.host.edit(cx, |b| {
                        b.close_panel(&w);
                        match b.restore_cleaned(Some(&entry), Some(&w)) {
                            Some(restored) => b.activate(&restored, Some(&w)),
                            None => {
                                if let Some(tab) = b.active_tab_id(&w, None) {
                                    b.navigate(&tab, &url, true);
                                }
                            }
                        }
                    });
                }
                self.go(&url, disposition, background, cx);
            }
            Suggestion::Search { url, .. }
            | Suggestion::Create { url, .. }
            | Suggestion::Result { url, .. } => self.go(&url, disposition, background, cx),
            Suggestion::Calc { value, url, .. } => {
                if disposition != Disposition::Current {
                    return self.go(&url, disposition, background, cx);
                }
                self.copy_into_field(value, cx);
            }
            Suggestion::Emoji { value, .. } => self.copy_into_field(value, cx),
            Suggestion::Scope { scope } => self.enter_scope(scope, cx),
        }
    }

    /// A calculation's answer or an emoji: copied, and in the field, selected.
    fn copy_into_field(&mut self, value: String, cx: &mut Context<Self>) {
        bay_widgets::copy_text(&value, cx);
        self.typed.clone_from(&value);
        self.suppress_completion = true;
        let end = value.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(value, 0..end, cx));
        cx.notify();
    }

    /// Where the address goes (runtime/locationCommands.ts openLocation, submitNewTab).
    fn go(
        &mut self,
        url: &str,
        disposition: Disposition,
        background: bool,
        cx: &mut Context<Self>,
    ) {
        if url.is_empty() {
            return;
        }
        if !self.typed.trim().is_empty()
            && let Some(scope) = self.scope.as_ref()
            && scope.engine_id.as_deref() == Some("opensearch")
            && url == scoped_search_url(scope.clone(), self.typed.clone(), String::new())
        {
            self.host.site_search_used(&self.window_id, cx);
        }
        let (w, url, new_tab) = (self.window_id.clone(), url.to_owned(), self.new_tab);
        self.host.edit(cx, |b| {
            let tab = b
                .active_tab_id(&w, None)
                .and_then(|id| b.tabs.get(&id))
                .cloned();
            let space = tab
                .as_ref()
                .map(|t| t.space_id.clone())
                .or_else(|| b.windows.get(&w).map(|win| win.space_id.clone()));
            if background {
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some(url),
                        space_id: space,
                        background: true,
                        ..Default::default()
                    },
                );
                return;
            }
            if new_tab && disposition != Disposition::NewWindow {
                b.submit_new_tab_panel(&w, &url);
                return;
            }
            match disposition {
                Disposition::Current => match tab {
                    Some(tab) => b.navigate(&tab.id, &url, true),
                    None => {
                        b.close_panel(&w);
                        b.new_tab(
                            &w,
                            NewTab {
                                url: Some(url),
                                space_id: space,
                                ..Default::default()
                            },
                        );
                    }
                },
                Disposition::NewTab => {
                    b.close_panel(&w);
                    let opener = tab.filter(|t| !t.url.is_empty()).map(|t| t.id);
                    b.new_tab(
                        &w,
                        NewTab {
                            url: Some(url),
                            space_id: space,
                            opener_id: opener,
                            ..Default::default()
                        },
                    );
                }
                Disposition::NewWindow => {
                    b.close_panel(&w);
                    let incognito = b.windows.get(&w).is_some_and(|win| win.incognito);
                    b.create_window(CreateWindow {
                        incognito,
                        space_id: (!incognito).then_some(space).flatten(),
                        url: Some(url),
                        ..Default::default()
                    });
                }
            }
        });
    }

    // MARK: Drawing

    /// The list's child at a row (titles come before their rows), for scrolling it into view.
    fn child_index(&self, row: usize) -> usize {
        let mut seen = 0;
        let mut children = 0;
        for (title, count) in &self.sections {
            let titled = title.is_some() && *count > 0;
            if row < seen + count {
                return children + usize::from(titled) + (row - seen);
            }
            seen += count;
            children += count + usize::from(titled);
        }
        children
    }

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
        b.history
            .get(space)?
            .iter()
            .take(32)
            .find(|h| h.url == url)
            .map(|h| h.last_visit.0)
    }

    fn other_space(&self, id: &str, cx: &App) -> Option<String> {
        let b = self.host.store(cx);
        let space = &b.tabs.get(id)?.space_id;
        if space == &b.windows.get(&self.window_id)?.space_id {
            return None;
        }
        Some(b.spaces.get(space)?.name.clone())
    }

    fn footer_detail(&self, theme: &bay_theme::Theme, cx: &App) -> Option<gpui::StyledText> {
        let index = self.selected?;
        let row = self.items.get(index)?;
        let detail = match row {
            Suggestion::Search { engine, .. } => format!("Search {engine}"),
            Suggestion::Page { url, tab_id, .. } => {
                if let Some(space) = tab_id.as_deref().and_then(|id| self.other_space(id, cx)) {
                    format!("Open in {space} · {}", host_of(url))
                } else if let Some(group) = self.history_search(row) {
                    let mut detail = format!("Searched {}", group.engine);
                    if let Some(at) = self.visit(url, cx) {
                        detail.push_str(" · ");
                        detail.push_str(&bay_runtime::site_previews::ago(
                            at,
                            self.host.store(cx).now(),
                        ));
                    }
                    detail
                } else {
                    let address = bay_runtime::command_bar::footer_address(url);
                    let end = address.find(['/', '?', '#']).unwrap_or(address.len());
                    let path = end..address.len();
                    return Some(gpui::StyledText::new(address).with_highlights([(
                        path,
                        gpui::HighlightStyle {
                            color: Some(color(&theme.text_tertiary).into()),
                            ..Default::default()
                        },
                    )]));
                }
            }
            Suggestion::Result { detail, .. } => detail.clone(),
            Suggestion::Scope { scope } => scope.host.clone(),
            Suggestion::Calc { expression, .. } => expression.clone(),
            _ => self.details.get(index)?.clone()?,
        };
        Some(gpui::StyledText::new(detail))
    }

    /// The selected row's colours in a site's search: its accent, with black or white text.
    fn scope_colors(&self) -> Option<(gpui::Rgba, gpui::Rgba)> {
        let accent = self.scope.as_ref()?.color.as_ref()?;
        let text = if bay_theme::is_light_color(accent) {
            "#000000"
        } else {
            "#FFFFFF"
        };
        Some((color(accent), color(text)))
    }

    fn row(
        &self,
        i: usize,
        s: &Suggestion,
        theme: &bay_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected == Some(i);
        let colors = self.scope_colors().filter(|_| selected);
        let tint = colors.map(|c| c.1);
        let secondary = tint.unwrap_or_else(|| color(&theme.text_secondary));
        let tertiary = tint.unwrap_or_else(|| color(&theme.text_tertiary));
        let action = self.action_of(s);
        let past = self.history_search(s);
        let search = past.is_some() || matches!(s, Suggestion::Search { .. });
        let mut title = title_of(s);
        let mut detail = String::new();
        let mut metadata = String::new();
        let mut symbol = None;
        let mut archived = false;
        let query = if self.edited || self.search_tabs {
            &self.typed[..]
        } else {
            ""
        };
        let start_state = self.scope.is_none()
            && !self.search_tabs
            && !self.page_context
            && (!self.edited || self.typed.trim().is_empty());
        let start_tab = start_state
            && matches!(
                s,
                Suggestion::Page {
                    tab_id: Some(_),
                    ..
                }
            )
            && !self.new_tab;
        let icon: AnyElement = match s {
            _ if action.is_some() => Icon::new(action.map_or("command", |a| a.icon.as_str()))
                .size(12.)
                .color(secondary)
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
                } else if navigating && !host.is_empty() {
                    let address = page_address(url);
                    if title != address && title != host {
                        detail = title;
                    }
                    title = if query.contains('/') { address } else { host };
                } else if (!start_tab
                    || !bay_runtime::palette_start::title_names_site(&title, &host))
                    && title != host
                {
                    detail = host;
                }
                if let Some(id) = tab_id {
                    metadata = self.other_space(id, cx).unwrap_or_default();
                    symbol = Some("square.on.square");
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
                    symbol = Some("bookmark");
                } else if *visited
                    && !navigating
                    && let Some(at) = self.visit(url, cx)
                {
                    metadata = age(at, now, false);
                }
                if past.is_some_and(|group| {
                    group.engine_url == self.engine(cx).url || group.filter.is_some()
                }) {
                    Icon::new("clock.arrow.circlepath")
                        .size(15.)
                        .color(secondary)
                        .into_any_element()
                } else {
                    self.favicon(url, favicon.as_deref(), 16., theme, cx)
                }
            }
            Suggestion::Create { site, .. } => {
                self.favicon(&format!("https://{site}"), None, 16., theme, cx)
            }
            Suggestion::Result {
                image,
                detail: text,
                ..
            } => {
                detail = text.clone();
                if let Some(image) = image {
                    img(image.clone())
                        .size(px(16.))
                        .rounded(px(3.))
                        .into_any_element()
                } else {
                    Icon::new(if self.synced_row(s).is_some() {
                        "desktopcomputer"
                    } else {
                        "doc.text.magnifyingglass"
                    })
                    .size(15.)
                    .color(secondary)
                    .into_any_element()
                }
            }
            Suggestion::Emoji { value, .. } => div()
                .text_size(px(17.))
                .child(SharedString::from(value.clone()))
                .into_any_element(),
            Suggestion::Scope { scope } => {
                detail = scope.host.clone();
                Icon::new("magnifyingglass.circle")
                    .size(15.)
                    .color(secondary)
                    .into_any_element()
            }
            _ => Icon::new("magnifyingglass")
                .size(15.)
                .color(secondary)
                .into_any_element(),
        };
        let icon = div()
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(action.is_some(), |d| {
                d.rounded(px(5.)).bg(color(&theme.toolbar_hover))
            })
            .when(archived, |d| d.opacity(0.6))
            .child(icon);
        let hint = action.and_then(|a| a.hint.as_deref());
        let label = self.submit_label(Some(s), "");
        let trailing = div()
            .flex()
            .items_center()
            .flex_none()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(tertiary)
            .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                "tnum".into(),
                1,
            )])))
            .when(!metadata.is_empty(), |d| {
                d.child(SharedString::from(metadata))
            })
            .when_some(symbol, |d, name| {
                d.child(Icon::new(name).size(12.).color(tertiary))
            })
            .when_some(hint, |d, hint| d.child(keycaps(theme, hint, tint)))
            .when(selected && !label.is_empty(), |d| {
                d.child(
                    div()
                        .truncate()
                        .max_w(px(168.))
                        .text_color(secondary)
                        .child(SharedString::from(label.clone())),
                )
            })
            .when(selected, |d| d.child(keycaps(theme, "↩", tint)));
        let fill = colors.map(|c| c.0).or_else(|| {
            if selected {
                Some(color(match (theme.dark, theme.glass) {
                    (false, _) => "#0000000D",
                    (true, true) => "#FFFFFF18",
                    _ => "#FFFFFF14",
                }))
            } else if self.hovered == Some(i) {
                Some(color(if theme.dark { "#FFFFFF0A" } else { "#00000006" }))
            } else {
                None
            }
        });
        let label = if let Some(group) = past {
            format!("{title}, searched {}", group.engine)
        } else if label.is_empty() {
            title.clone()
        } else {
            format!("{title}, {label}")
        };
        let bar = cx.entity();
        let (hover, menu_bar) = (bar.clone(), bar.clone());
        let row = s.clone();
        let height = if matches!(s, Suggestion::Calc { .. }) {
            CALCULATION_ROW_HEIGHT
        } else {
            PALETTE_ROW_HEIGHT
        };
        div()
            .id(("suggestion", i))
            .h(px(height))
            .flex_none()
            .pl(px(12.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(12.))
            .when(self.fading_rows.contains(&i) && !cx.reduce_motion(), |d| {
                d.opacity(
                    ((bay_widgets::clock::now() - self.height.changed) / 0.09).clamp(0., 1.) as f32,
                )
            })
            .when_some(fill, |r, fill| r.bg(fill))
            .role(Role::ListBoxOption)
            .aria_label(SharedString::from(label))
            .on_hover(move |hovered, _, cx| {
                hover.update(cx, |bar, cx| {
                    if bar.menu.is_none() && (*hovered || bar.hovered == Some(i)) {
                        bar.hovered = hovered.then_some(i);
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(gpui::MouseButton::Right, move |_, window, cx| {
                menu_bar.update(cx, |bar, cx| {
                    if let Some(row) = bar.items.get(i).cloned() {
                        bar.row_menu_for(row, window, cx);
                    }
                });
            })
            .on_click(move |event, window, cx| {
                let modifiers = event.modifiers();
                let disposition = if modifiers.platform || modifiers.alt {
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
            .map(|r| match s {
                Suggestion::Calc {
                    expression, value, ..
                } => r.child(view::calculation(theme, expression, value)),
                _ => r
                    .child(icon.mr(px(4.)))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(tint.unwrap_or_else(|| color(&theme.text_primary)))
                            .child(view::styled(title, query, search)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(secondary)
                            .when(!detail.is_empty(), |d| {
                                d.child(view::styled(
                                    detail,
                                    if search { "" } else { query },
                                    false,
                                ))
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
        size: f32,
        theme: &bay_theme::Theme,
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
            .or_else(|| self.host.bundled_icon(url, theme.dark));
        site_icon(image, url, size, theme)
    }

    fn leading_icon(&self, theme: &bay_theme::Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(scope) = &self.scope {
            return self.scope_chip(scope, theme, cx);
        }
        let page = if self.page_context {
            let b = self.host.store(cx);
            b.active_tab_id(&self.window_id, None)
                .and_then(|id| b.tabs.get(&id))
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
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(match page {
                Some((url, favicon)) => self.favicon(&url, favicon.as_deref(), 16., theme, cx),
                None => Icon::new("magnifyingglass")
                    .size(16.)
                    .color(color(&theme.text_secondary))
                    .into_any_element(),
            })
            .into_any_element()
    }

    /// A site's search as a chip before the field (ScopeChip, large): its icon and name, in its accent.
    fn scope_chip(
        &self,
        scope: &SearchScope,
        theme: &bay_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.scope_colors();
        let icon = self.favicon(&format!("https://{}", scope.host), None, 14., theme, cx);
        div()
            .h(px(28.))
            .flex_none()
            .rounded(px(8.))
            .pl(px(7.))
            .pr(px(9.))
            .gap(px(6.))
            .flex()
            .items_center()
            .bg(colors.map_or_else(|| color(&theme.row_selected), |c| c.0))
            .child(icon)
            .child(
                div()
                    .max_w(px(220.))
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(colors.map_or_else(|| color(&theme.text_primary), |c| c.1))
                    .child(SharedString::from(scope.name.clone())),
            )
            .into_any_element()
    }

    /// What ↩ does to a row, shown on the selection and atop the row menu.
    fn submit_label(&self, row: Option<&Suggestion>, open: &str) -> String {
        match row {
            Some(Suggestion::Page {
                tab_id: Some(_), ..
            }) if !self.new_tab => "Switch to Tab".to_owned(),
            Some(Suggestion::Page {
                cleaned_id: Some(_),
                ..
            }) => "Restore Tab".to_owned(),
            Some(Suggestion::Calc { .. }) => "Copy Answer".to_owned(),
            Some(Suggestion::Emoji { .. }) => "Copy Emoji".to_owned(),
            Some(row) => self
                .action_of(row)
                .map_or_else(|| open.to_owned(), |a| a.title.clone()),
            None => open.to_owned(),
        }
    }

    /// A search row's top result through DuckDuckGo (bangs.ts topResultUrl), as ⇧↩ opens it.
    fn top_result(&self) -> Option<String> {
        match self.current_row() {
            Some(Suggestion::Search { query, .. })
                if self.scope.is_none() && !query.trim().is_empty() =>
            {
                Some(top_result_url(&query))
            }
            _ => None,
        }
    }

    fn close_panel(&self, cx: &mut Context<Self>) {
        let w = self.window_id.clone();
        self.host.edit(cx, |b| b.close_panel(&w));
    }

    /// The selected row's frequent site, when it's one.
    fn selected_host(&self) -> Option<String> {
        self.selected
            .and_then(|i| self.hosts.get(i).cloned().flatten())
    }
}

impl Focusable for CommandBar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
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
        let mut theme = bay_pages::page_theme(self.host.store(cx), &self.window_id, window);
        if !cfg!(target_os = "macos") || !theme.glass {
            view::opaque_theme(&mut theme);
        }
        self.theme_placeholder.clone_from(&theme.placeholder);
        let placeholder = color(&theme.placeholder);
        let scope_name = self.scope.as_ref().map(|s| s.name.clone());
        let ink = (
            color(&theme.text_primary).into(),
            color(&theme.selection).into(),
        );
        self.field.update(cx, |field, cx| {
            field.style(placeholder.into(), 20., cx);
            field.set_ink(ink.0, ink.1, cx);
            field.set_placeholder(
                match &scope_name {
                    Some(name) => format!("Search {name}"),
                    None if self.search_tabs => "Search Tabs".to_owned(),
                    None => "Enter a web address".to_owned(),
                },
                cx,
            );
        });
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = PALETTE_MAX_WIDTH.min(vw - 32.).max(0.);
        let now = bay_widgets::clock::now();
        let reduced = cx.reduce_motion();
        let has_rows = !self.items.is_empty();
        let start_state = self.scope.is_none()
            && !self.search_tabs
            && !self.page_context
            && (!self.edited || self.typed.trim().is_empty());
        let hairline = 1. / window.scale_factor();
        let max_height = (vh - 56.).clamp(160., 620.);
        let base_height = PALETTE_FIELD_HEIGHT
            + PALETTE_FOOTER_HEIGHT
            + PALETTE_LIST_TOP * 2.
            + PALETTE_ROW_HEIGHT * PALETTE_VISIBLE_ROWS
            + hairline * 2.;
        let mut target_height = base_height.min(max_height);
        if let Some(menu) = self
            .menu
            .as_ref()
            .filter(|_| self.menu_presence.visible(now, reduced))
        {
            target_height = target_height
                .max(PALETTE_FIELD_HEIGHT + menu.natural_height(cx) + 16.)
                .min(max_height);
        }
        let (height, moving) = self.height.frame(target_height, false, now, reduced);
        let height = height.min(max_height);
        let left = (vw - width) / 2.;
        let top = ((vh - height) / 2.).max(16.);
        if moving || (!reduced && !self.fading_rows.is_empty() && now - self.height.changed < 0.09)
        {
            window.request_animation_frame();
        }
        // The sidebar (or the top strip) keeps its clicks: activating a tab also closes the palette.
        let (inset_left, inset_right, inset_top) = {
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

        let items = self.items.clone();
        let mut list: Vec<AnyElement> = Vec::new();
        let mut at = 0;
        for (index, (title, count)) in self.sections.clone().into_iter().enumerate() {
            if let Some(title) = title.filter(|_| count > 0) {
                list.push(section_title(&theme, title, index == 0));
            }
            for (i, item) in items.iter().enumerate().skip(at).take(count) {
                list.push(self.row(i, item, &theme, cx));
            }
            at += count;
        }
        let offer = (self.edited
            && self.scope.is_none()
            && !self.search_tabs
            && !self.field.read(cx).is_composing())
        .then(|| self.tab_scope(cx))
        .flatten();
        let field_row = div()
            .h(px(PALETTE_FIELD_HEIGHT))
            .flex_none()
            .pl(px(16.))
            .pr(px(if offer.is_some() { 8. } else { 16. }))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.leading_icon(&theme, cx))
            // The shared field pads its text by 4 pt; AppKit's by 1.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(-3.))
                    .text_color(color(&theme.text_primary))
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
                        .gap(px(6.))
                        .px(px(6.))
                        .h(px(28.))
                        .rounded(px(14.))
                        .bg(color(&theme.toolbar_hover))
                        .text_color(color(&theme.text_secondary))
                        .text_size(px(12.))
                        .child(
                            div()
                                .max_w(px(160.))
                                .truncate()
                                .child(SharedString::from(format!("Search {}", scope.name))),
                        )
                        .child(keycaps(&theme, "Tab", None)),
                )
            });
        let right_menu_fade = if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.side == Side::Right)
        {
            1. - self.menu_presence.value(now, reduced)
        } else {
            1.
        };
        let show_top_result = self.top_result().is_some();
        let footer = div()
            .h(px(PALETTE_FOOTER_HEIGHT))
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                footer_button(
                    "command-bar-menu",
                    &theme,
                    "Bay menu",
                    Some("line.3.horizontal"),
                    None,
                )
                .tooltip(bay_widgets::tooltip(bay_widgets::tokens::hint(
                    "Bay Menu  ⌘/",
                    "Bay Menu  Ctrl+/",
                )))
                .on_click(cx.listener(|this, _, window, cx| this.app_menu(&AppMenu, window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .children(self.footer_detail(&theme, cx)),
            )
            .when(!self.page_context && (show_top_result || has_rows), |d| {
                d.child(
                    footer_group(&theme)
                        .opacity(right_menu_fade)
                        .gap(px(4.))
                        .when(show_top_result, |g| {
                            g.child(
                                footer_button(
                                    "command-bar-top-result",
                                    &theme,
                                    "Top Result",
                                    None,
                                    Some(bay_widgets::tokens::hint("⇧↩", "Shift+Enter")),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| this.open_shift(&OpenShift, window, cx),
                                )),
                            )
                        })
                        .when(has_rows, |g| {
                            g.child(
                                footer_button(
                                    "command-bar-actions",
                                    &theme,
                                    "Actions",
                                    None,
                                    Some(bay_widgets::tokens::hint("⌘K", "Ctrl+K")),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| this.row_menu(&RowMenu, window, cx),
                                )),
                            )
                        }),
                )
            });
        let rule = || div().h(px(hairline)).flex_none().bg(color(&theme.divider));
        let menu = self.render_menu(&theme, width, height, window, cx);
        let progress = self.presence.value(now, cx.reduce_motion());
        let closing = !self.presence.target();
        if self.presence.moving(now, cx.reduce_motion()) {
            window.request_animation_frame();
        }
        let empty = (!has_rows).then(|| {
            div()
                .px(px(12.))
                .py(px(10.))
                .text_size(px(13.))
                .text_color(color(&theme.text_tertiary))
                .child("Type an address or search.")
        });
        let palette = div()
            .id("command-bar")
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(width))
            .h(px(height))
            .key_context("CommandBar")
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
            .on_action(cx.listener(Self::row_menu))
            .on_action(cx.listener(Self::app_menu))
            .on_action(cx.listener(Self::on_forget))
            .on_action(cx.listener(|this, _: &CopyLink, _, cx| this.copy_link("copyUrl", cx)))
            .on_action(cx.listener(|this, _: &CopyMarkdownLink, _, cx| {
                this.copy_link("copyUrlAsMarkdown", cx)
            }))
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .role(Role::Dialog)
            .aria_label(if self.new_tab {
                "New Tab"
            } else {
                "Command bar"
            })
            .child(
                PaletteSurface::new(&theme, 20., false).child(
                    div()
                        .h(px(height))
                        .flex()
                        .flex_col()
                        .text_color(color(&theme.text_primary))
                        .child(field_row)
                        .when(!start_state, |d| d.child(rule()))
                        .child(
                            div()
                                .id("command-bar-rows")
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .px(px(8.))
                                .my(px(PALETTE_LIST_TOP))
                                .role(Role::ListBox)
                                .children(list)
                                .children(empty),
                        )
                        .child(rule())
                        .child(footer),
                ),
            )
            .children(menu)
            .opacity(progress)
            .mt(px((1. - progress) * 6.));
        deferred(
            div()
                .absolute()
                .inset_0()
                .when(closing, |d| d.pointer_events_none())
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(if closing { progress } else { 1. })
                        .bg(color(if theme.dark { "#00000012" } else { "#00000006" })),
                )
                .child(
                    div()
                        .id("command-bar-dismiss")
                        .absolute()
                        .top(px(inset_top))
                        .left(px(inset_left))
                        .right(px(inset_right))
                        .bottom_0()
                        .occlude()
                        .aria_label("Dismiss search")
                        .on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))),
                )
                .child(palette),
        )
        .with_priority(1)
    }
}

/// The release notes page for this version, when the build names one (releaseNotesUrl).
fn changelog_url() -> Option<String> {
    let page = about::release_notes_url()
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))?;
    Some(match about::version() {
        Some(version) => format!("{page}#{version}"),
        None => page,
    })
}
