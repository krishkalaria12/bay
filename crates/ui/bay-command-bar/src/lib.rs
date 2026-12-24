//! The command bar (components/commandBar/CommandBar.tsx, open.ts): ⌘L navigates the shown tab, ⌘T opens a new one.
//! Open-tab results switch in place in either panel unless a modifier requests a new tab or window.
//! Rows come from bay-core's suggestions over the space's tabs, history, bookmarks and cleaned-up tabs, with the search
//! engine's own. The field completes addresses and previous searches. ↑↓ (and ⌃N/⌃P) move through the rows,
//! ⇥ fills in the completion or searches the site the text names, ↩ opens the row, ⌘↩ and ⌥↩ in a new tab, ⇧↩ in a new
//! window (or the top result of a site search), ⌘⇧↩ searches what was typed, ⌃↩ adds www. and .com.

use bay_core::input::engines::{SearchEngine, suggest_request_url};
use bay_core::input::scope_suggest::scope_suggest_request;
use bay_core::input::site_search::{SearchScope, find_scope_with_host, scoped_search_url};
use bay_core::input::suggest::{SuggestEngine, SuggestOptions, Suggestion};
use bay_core::input::url::resolve_input;
use bay_platform::net;
use bay_runtime::bar_actions::{BarAction, addons, bar_actions, shown_actions};
use bay_runtime::command_bar::{
    ACTION, Asked, CommandBarSource, Disposition, Message, Place, ROW_LIMIT, SearchGroup,
    SuggestionRequests, action_row, fill_text, forgettable, keep_selected, kept_row,
    offers_web_search, page_address, row_markdown_link, row_url, scoped_rows, strip_scheme,
    suggestion_source, switch_to_tab, title_of, top_result_url, typed_row, web_search_title,
};
use bay_state::store::{CreateWindow, NewTab};
use bay_widgets::Icon;
use bay_widgets::text_input::{CompositionCommitted, TextChanged, TextInput};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, Role, SharedString,
    Window, actions, deferred, div, prelude::*, px,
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
    fn new_tab_panel_switched(&self);
    /// A site's or a plugin's suggestions couldn't load.
    fn suggestions_failed(&self);
    fn tabs_searched_web(&self);
    fn revision(&self, cx: &App) -> u64;
    fn runs(&self, command: &str) -> bool;
    fn plugin_provider(&self, window: &str, query: &str, cx: &App)
    -> Option<(String, u64, String)>;
    fn plugin_suggestions(
        &self,
        request: (String, u64, String),
        cx: &mut App,
    ) -> gpui::Task<Result<Vec<Suggestion>, String>>;
    fn addon_revision(&self, window: &str, cx: &App) -> addons::Revision;
    fn addon_actions(&self, window: &str, cx: &App) -> Vec<BarAction>;
    fn run_action(&self, window: &str, id: &str, cx: &mut App);
}

mod draw;
mod network;
mod synced;
mod view;

use bay_core::input::url::host_of;
use bay_runtime::command_bar::presentation::{BarHeight, age};
pub use view::tab_icon;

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
        Forget,
        CopyLink,
        CopyMarkdownLink,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(key_bindings(cfg!(target_os = "macos")));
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
            KeyBinding::new("shift-cmd-c", CopyLink, c),
            KeyBinding::new("alt-shift-cmd-c", CopyMarkdownLink, c),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-enter", OpenNewTab, c),
            KeyBinding::new("ctrl-shift-enter", ForceSearch, c),
            KeyBinding::new("shift-ctrl-c", CopyLink, c),
            KeyBinding::new("alt-shift-ctrl-c", CopyMarkdownLink, c),
        ]);
    }
    keys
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
    /// The plugin the typed text asks ("!name words"): its name, its run and the words.
    plugin: Option<(String, u64, String)>,
    /// How the suggestions of the site or plugin being searched are doing.
    asked: Asked,
    height: BarHeight,
    fading_rows: Vec<usize>,
    scope: Option<SearchScope>,
    /// What was typed before a scope was entered (Backspace on its chip puts it back).
    scope_from: String,
    sidebar_width: f32,
    /// The rows' sections: each one's title and how many rows it holds.
    sections: Vec<(Option<&'static str>, usize)>,
    /// A frequent site's host, by row: forgetting it forgets the whole site.
    hosts: Vec<Option<String>>,
    /// ⌘L on a page, nothing typed: the rows are that page's actions.
    page_context: bool,
    scroll: gpui::ScrollHandle,
    drawn: draw::Drawn,
    /// The tabs, history and bookmarks suggestions are drawn from, and the store revision they were read at.
    source: Option<(u64, Rc<CommandBarSource>)>,
}

impl CommandBar {
    /// The background replay's field, rows and selection, and where the bar was last drawn.
    pub fn dev_state(&self, cx: &App) -> serde_json::Value {
        let (open, shown) = (self.is_open(cx), self.drawn.shown);
        serde_json::json!({
            "typed": self.typed, "completion": self.completion, "selected": self.selected,
            "scope": self.scope, "rows": self.items, "sections": self.sections,
            "pageContext": self.page_context, "newTab": self.new_tab,
            "open": open, "progress": shown, "moving": if open { shown < 1. } else { shown > 0. },
            "top": self.drawn.top, "height": self.drawn.height,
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
                this.refresh_typed(cx);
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
            plugin: None,
            asked: Asked::Nothing,
            height: Default::default(),
            fading_rows: Vec::new(),
            scope: None,
            scope_from: String::new(),
            sidebar_width: 0.,
            sections: Vec::new(),
            hosts: Vec::new(),
            page_context: false,
            scroll: gpui::ScrollHandle::new(),
            drawn: Default::default(),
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
            // Only a bar that was open (or is still fading) has anything to redraw.
            let closing = self.drawn.shown > 0. || self.session.is_some();
            self.session = None;
            self.addons = None;
            self.sync_requests(cx);
            if closing {
                cx.notify();
            }
            return;
        }
        let requests_changed = self.sync_requests(cx);
        if self.session == panel.session_id {
            if requests_changed
                || self.history_cleared(cx)
                || (self.sync_revision != self.host.sync_revision()
                    && (self.search_tabs || self.edited)
                    && self.scope.is_none()
                    && !self.typed.trim().is_empty())
            {
                self.refresh(cx);
            }
            return;
        }
        self.addons = None;
        self.height = BarHeight::default();
        self.drawn.opened += 1;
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
        self.items.clear();
        self.completion.clear();
        let current = self.current_url(cx);
        let on_page = !self.initial.is_empty() && Some(&self.initial) == current.as_ref();
        self.selected = (self.new_tab || !on_page).then_some(0);
        self.keyboard_selection = false;
        let text = self.typed.clone();
        let end = text.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(text, 0..end, cx));
        window.focus(&self.field.focus_handle(cx), cx);
        self.refresh_typed(cx);
    }

    fn is_open(&self, cx: &App) -> bool {
        self.host
            .store(cx)
            .window_ui
            .get(&self.window_id)
            .is_some_and(|ui| ui.panel.open)
    }

    /// Keep typing in the existing search after using a title bar control.
    pub fn input_focus_if_open(&self, cx: &App) -> Option<FocusHandle> {
        self.is_open(cx).then(|| self.field.focus_handle(cx))
    }

    /// The closing palette remains mounted until its page-switch fade ends.
    pub fn visible(&self, cx: &App) -> bool {
        self.is_open(cx) || self.drawn.shown > 0.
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
                            self.hosts.push(host);
                        }
                        PaletteRow::Action { action, .. } => {
                            self.items.push(action_row(&action));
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
        self.refresh_typed(cx);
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

    /// The rows for what the person just typed or chose to search.
    fn refresh_typed(&mut self, cx: &mut Context<Self>) {
        self.settle_rows();
        self.refresh_rows(false, cx);
    }

    /// The rows again because something else changed: other devices' tabs, commands, cleared history. Return keeps
    /// doing what it did.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.settle_rows();
        self.refresh_rows(true, cx);
    }

    fn settle_rows(&mut self) {
        self.height.changed = bay_widgets::clock::now();
        self.fading_rows.clear();
    }

    fn history_cleared(&self, cx: &App) -> bool {
        self.source
            .as_ref()
            .is_some_and(|(_, source)| source.history_shrank(self.host.store(cx), &self.window_id))
    }

    fn refresh_rows(&mut self, late: bool, cx: &mut Context<Self>) {
        self.sync_requests(cx);
        let selected = (self.keyboard_selection || late)
            .then(|| self.current_row())
            .flatten();
        let cleared = self.history_cleared(cx);
        if cleared {
            self.source = None;
        }
        if !late {
            self.plugin = None;
            self.asked = Asked::Nothing;
        }
        self.synced_tabs.clear();
        self.sync_revision = self.host.sync_revision();
        let query = self.typed.trim().to_owned();
        if self.search_tabs {
            self.show_tabs(&query, selected.as_ref().filter(|_| late), cx);
            self.completion.clear();
            if late {
                self.keep_selection(selected, cx);
            } else {
                self.selected = Some(0);
            }
            cx.notify();
            return;
        }
        if self.scope.is_none() && (!self.edited || query.is_empty()) {
            self.show_start(cx);
            if late {
                self.keep_selection(selected, cx);
            }
            return;
        }
        if let Some(scope) = self.scope.clone() {
            let url = scope_suggest_request(scope.clone(), self.typed.clone());
            let reply = self.predictions(url, cx);
            self.asked = match reply {
                Some(_) => Asked::Answered,
                None if self.network.failed => Asked::Failed,
                None if self.waiting() => Asked::Loading,
                None => Asked::Nothing,
            };
            if late && reply.is_none() {
                // The rows still belong to these words.
                cx.notify();
                return;
            }
            let results = match reply {
                Some(network::Reply::Site(rows)) => rows,
                _ => Vec::new(),
            };
            let mut rows = scoped_rows(&scope, &query, &self.engine(cx).url, results);
            if late {
                keep_selected(&mut rows, selected.as_ref(), None);
                self.note_arrival(&rows);
            }
            self.items = rows;
            self.one_section();
            self.completion.clear();
            if late {
                self.keep_selection(selected, cx);
            } else {
                self.restore_selection(selected, cx);
            }
            cx.notify();
            return;
        }
        if late && self.plugin.is_some() {
            // Its rows stay until something is typed. A request dropped meanwhile is sent again.
            if self.asked == Asked::Loading && !self.waiting() {
                self.ask_plugin(cx);
            }
            cx.notify();
            return;
        }
        // A plugin that starts after the words were typed doesn't take their rows over.
        if !late
            && self.suggestions_allowed(cx)
            && !self.field.read(cx).is_composing()
            && let Some(provider) = self.host.plugin_provider(&self.window_id, &query, cx)
        {
            self.items.clear();
            self.completion.clear();
            self.actions.clear();
            self.addons = None;
            self.one_section();
            self.plugin = Some(provider);
            self.ask_plugin(cx);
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
                    bay_platform::boosts::available(url),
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
        self.synced_tabs = self.host.synced_tabs(&self.window_id, &query, cx);
        if late {
            let kept = |row: &Suggestion| source.still_offered(row, &rows.items, cleared);
            let first = self.items.first().and_then(kept);
            // Another device's tab is listed in its own section while that device has it.
            let local = selected
                .as_ref()
                .filter(|row| self.synced_row(row).is_none())
                .and_then(kept);
            source.preserve_rows(&mut rows.items, first.as_ref(), local.as_ref());
            if first.is_none() {
                self.completion.clear();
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
        self.add_synced_tabs(cx);
        self.actions = lead.into_iter().chain(after).collect();
        if late {
            self.keep_selection(selected, cx);
        } else {
            self.restore_selection(selected, cx);
        }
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

    /// Where a row is among the rows now.
    fn index_of(&self, row: Option<&Suggestion>) -> Option<usize> {
        kept_row(
            &self.items,
            row,
            self.source.as_ref().map(|(_, source)| source.as_ref()),
        )
    }

    fn restore_selection(&mut self, selected: Option<Suggestion>, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(selected.as_ref()) {
            self.selected = Some(index);
            return self.show_keyboard_selection(index, cx);
        }
        if self.keyboard_selection {
            self.keyboard_selection = false;
            self.selected = (!self.items.is_empty()).then_some(0);
            self.show_typed(cx);
        }
        self.show_completion(cx);
    }

    /// The selection after rows changed that nobody typed for. A row that's gone leaves the typed words, never the row
    /// that took its place.
    fn keep_selection(&mut self, selected: Option<Suggestion>, cx: &mut Context<Self>) {
        self.selected = self.index_of(selected.as_ref());
        if self.selected.is_some() || selected.is_none() {
            return;
        }
        self.keyboard_selection = false;
        if !self.search_tabs {
            self.selected = typed_row(&self.items);
        }
        if self.field.read(cx).text() != self.typed {
            self.show_typed(cx);
        }
    }

    /// The field shows only what was typed, the caret after it.
    fn show_typed(&self, cx: &mut Context<Self>) {
        let end = self.typed.len();
        self.field.update(cx, |field, cx| {
            field.set_text_selected(self.typed.clone(), end..end, cx)
        });
    }

    /// Search Tabs' rows: matching tabs, other devices' after them, or a search of the web when there are none. `kept`
    /// is the row Return leads to when only the rows changed; it stays while it leads somewhere.
    fn show_tabs(&mut self, query: &str, kept: Option<&Suggestion>, cx: &App) {
        if !query.is_empty() {
            self.synced_tabs = self.host.synced_tabs(&self.window_id, query, cx);
        }
        let mut rows = self.tab_rows(query, cx);
        if let Some(row) = kept
            && kept_row(&rows, kept, None).is_none()
            && match row {
                Suggestion::Page {
                    tab_id: Some(id), ..
                } => self.host.store(cx).tabs.contains_key(id),
                Suggestion::Result { .. } => self.synced_row(row).is_none(),
                _ => false,
            }
        {
            rows.push(row.clone());
        }
        let chosen = matches!(kept, Some(Suggestion::Search { .. }));
        if offers_web_search(query, rows.len(), self.synced_tabs.len(), chosen) {
            let engine = self.engine(cx);
            rows.insert(
                0,
                Suggestion::Search {
                    query: query.to_owned(),
                    url: bay_core::input::url::search_url_for(&engine.url, query),
                    engine: engine.name,
                    suggested: false,
                },
            );
        }
        self.items = rows;
        self.one_section();
        self.add_synced_tabs(cx);
    }

    /// Search Tabs' row that searches the web.
    fn searches_web(&self, row: &Suggestion) -> bool {
        self.search_tabs && matches!(row, Suggestion::Search { .. })
    }

    fn row_title(&self, row: &Suggestion) -> String {
        match row {
            Suggestion::Search { query, .. } if self.search_tabs => web_search_title(query),
            _ => title_of(row),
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
        fn contains_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
            if needle_lower.is_empty() {
                return true;
            }
            if haystack.is_ascii() && needle_lower.is_ascii() {
                let h = haystack.as_bytes();
                let n = needle_lower.as_bytes();
                if n.len() > h.len() {
                    return false;
                }
                let first = n[0];
                let limit = h.len() - n.len();
                for i in 0..=limit {
                    if h[i].to_ascii_lowercase() == first
                        && h[i..i + n.len()]
                            .iter()
                            .zip(n.iter())
                            .all(|(a, b)| a.to_ascii_lowercase() == *b)
                    {
                        return true;
                    }
                }
                return false;
            }
            haystack.to_lowercase().contains(needle_lower)
        }
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        tabs.retain(|t| seen.insert(t.id.as_str()));
        tabs.into_iter()
            .filter(|t| {
                let display = bay_runtime::library::lists::tab_title(t);
                words.iter().all(|w| {
                    contains_case_insensitive(&display, w)
                        || contains_case_insensitive(&t.title, w)
                        || contains_case_insensitive(&t.url, w)
                })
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
        self.refresh_typed(cx);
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
        self.show_typed(cx);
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
        if self.scope.is_some() {
            return self.leave_scope(false, cx);
        }
        if self.keyboard_selection || !self.completion.is_empty() {
            self.record_rejection(window, cx);
            self.restore_typed(cx);
            // Enter now submits the original text, even if the top row is a page. Search Tabs and plugins only open
            // what they found, so their first row stays selected.
            if !self.search_tabs && self.plugin.is_none() {
                self.selected = typed_row(&self.items);
            }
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
            self.show_typed(cx);
            return self.refresh_typed(cx);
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
        self.refresh_typed(cx);
    }

    fn leave_scope(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.scope = None;
        self.keyboard_selection = false;
        self.selected = Some(0);
        if restore {
            self.typed = std::mem::take(&mut self.scope_from);
        }
        self.show_typed(cx);
        self.suppress_completion = true;
        self.refresh_typed(cx);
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
        // Clicks need not target the keyboard selection.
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
        if self.searches_web(row) {
            self.host.tabs_searched_web();
        }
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
        let Some(row) = row else {
            if self.plugin.is_some() {
                // Return opens the plugin's first suggestion, so one pressed early waits for it.
                self.requests.hold(disposition, background);
                return;
            }
            if self.search_tabs && !self.typed.trim().is_empty() {
                return;
            }
            let engine = self.engine(cx);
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
        // Looking for a tab shouldn't cost the page that's showing.
        let disposition = if self.searches_web(&row) && disposition == Disposition::Current {
            Disposition::NewTab
        } else {
            disposition
        };
        self.open_row(row, disposition, background, cx);
    }

    fn open_row(
        &mut self,
        row: Suggestion,
        disposition: Disposition,
        background: bool,
        cx: &mut Context<Self>,
    ) {
        self.record_choice(&row, cx);
        if let Some(id) = self.action_of(&row).map(|a| a.id.clone()) {
            return self.run_action(&id, cx);
        }
        if let Some(target) = disposition.tab_target(&row) {
            let switched = self
                .host
                .edit(cx, |b| switch_to_tab(b, &self.window_id, target));
            if switched && self.new_tab && self.regular_window(cx) {
                self.host.new_tab_panel_switched();
            }
            return;
        }
        match row {
            Suggestion::Page {
                url, cleaned_id, ..
            } => {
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

    /// What the bar says when it found nothing, beside the row that searches for what's typed if there is one.
    fn message(&self) -> Option<String> {
        let place = if self.search_tabs {
            Place::Tabs
        } else if let Some(scope) = &self.scope {
            Place::Site(&scope.name)
        } else if let Some((plugin, ..)) = &self.plugin {
            Place::Plugin(plugin)
        } else {
            Place::Web
        };
        let typed = if self.edited { self.typed.trim() } else { "" };
        Message::of(place, typed, &self.items, self.asked).map(|message| message.text())
    }

    /// Whether more rows may come for what's typed, so the bar shouldn't shrink yet.
    fn waiting(&self) -> bool {
        self.requests.pending().is_some()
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
