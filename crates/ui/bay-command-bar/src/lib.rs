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
use bay_runtime::bar_actions::{BarAction, bar_actions, shown_actions};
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
    fn plugin_actions(&self, has_page: bool) -> Vec<BarAction>;
    fn run_action(&self, window: &str, id: &str, cx: &mut App);
    fn dispatch_menu(&self, command: &str, cx: &App);
}

mod menu;
mod network;
mod view;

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

const PALETTE_FIELD_HEIGHT: f32 = 58.;
const PALETTE_FOOTER_HEIGHT: f32 = 44.;
const PALETTE_ROW_HEIGHT: f32 = 38.;
const CALCULATION_ROW_HEIGHT: f32 = 72.;
const PALETTE_HEIGHT: f32 = 470.;
const PALETTE_LIST_TOP: f32 = 6.;
const PALETTE_MAX_WIDTH: f32 = 760.;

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
        KeyBinding::new("ctrl-enter", OpenDotCom, c),
    ];
    if macos {
        keys.extend([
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
    /// The commands among the rows (`action_row`), by what `action_of` finds them.
    actions: Vec<BarAction>,
    available_actions: Vec<BarAction>,
    completion: String,
    /// The selected row; None while the field holds the page's own address unedited.
    selected: Option<usize>,
    keyboard_selection: bool,
    requests: SuggestionRequests,
    network: network::Network,
    hovered: Option<usize>,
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
            actions: Vec::new(),
            available_actions: Vec::new(),
            completion: String::new(),
            selected: None,
            keyboard_selection: false,
            requests: SuggestionRequests::default(),
            network: Default::default(),
            hovered: None,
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
                0.120,
                bay_runtime::overlay_motion::Curve::PageSwitch,
                bay_widgets::clock::now(),
            );
            self.session = None;
            self.sync_requests(cx);
            if closing {
                cx.notify();
            }
            return;
        }
        self.presence.set(
            true,
            0.150,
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
            if requests_changed || removed {
                self.refresh(cx);
            }
            return;
        }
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
        use bay_runtime::palette_start::{PaletteRow, current_page_actions, palette_start};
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
                palette_start(&tabs, history, active.as_deref().unwrap_or(""), |t| {
                    bay_runtime::library::lists::tab_title(t)
                })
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
        self.refresh_rows(false, cx);
    }

    fn refresh_rows(&mut self, late: bool, cx: &mut Context<Self>) {
        self.sync_requests(cx);
        self.hovered = None;
        let selected = (self.keyboard_selection || late)
            .then(|| self.current_row())
            .flatten();
        let query = self.typed.trim().to_owned();
        if self.search_tabs {
            self.items = self.tab_rows(&query, cx);
            self.one_section();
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
            self.items = scoped_rows(&scope, &query, &self.engine(cx).url, results);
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
                let mut actions = bar_actions(
                    b,
                    &self.window_id,
                    bay_library::boosts::available(url),
                    |id| self.host.runs(id),
                );
                actions.extend(self.host.plugin_actions(!url.is_empty()));
                self.available_actions = actions;
                let source = std::rc::Rc::new(suggestion_source(b, &self.window_id));
                self.source = Some((current_revision, source.clone()));
                source
            }
        };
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
        let result = source.suggest(&self.typed, &options);
        let mut rows = source.with_commands(result, lead.as_ref(), &after);
        if late {
            if let Some(first) = self.items.first() {
                source.preserve_rows(&mut rows.items, first, selected.as_ref());
            }
        } else {
            self.completion = if self.suppress_completion || self.field.read(cx).is_composing() {
                String::new()
            } else {
                rows.completion
            };
        }
        self.items = rows.items;
        self.one_section();
        self.actions = lead.into_iter().chain(after).collect();
        self.restore_selection(selected, late, cx);
        cx.notify();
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

    fn dot_com(&mut self, disposition: Disposition, cx: &mut Context<Self>) -> bool {
        let text = self.typed.trim().to_owned();
        if text.is_empty() || text.contains(|c: char| c.is_whitespace() || ".:/".contains(c)) {
            return false;
        }
        self.go(&format!("https://www.{text}.com"), disposition, false, cx);
        true
    }

    fn open_dot_com(&mut self, _: &OpenDotCom, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dot_com(Disposition::Current, cx) && !cfg!(target_os = "macos") {
            self.open_new_tab(&OpenNewTab, window, cx);
        }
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
        self.host.edit(cx, |b| {
            b.close_panel(&w);
            b.set_focused_window(&w);
        });
        let host = self.host.clone();
        cx.defer(move |cx| host.run_action(&w, &id, cx));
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
        _: &mut Window,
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

    /// What's beside a row's title (PaletteResultRow detail): a page's address when it isn't the title, the engine a
    /// typed search goes to, a calculation's sum; nothing for an open tab.
    fn detail_of(&self, i: usize, s: &Suggestion, title: &str) -> Option<String> {
        if let Some(Some(detail)) = self.details.get(i) {
            return Some(detail.clone());
        }
        if let Some(search) = self.history_search(s) {
            return Some(search.detail.clone());
        }
        let detail = match s {
            Suggestion::Page {
                tab_id: Some(_), ..
            } => String::new(),
            Suggestion::Page { url, .. } | Suggestion::Create { url, .. } => {
                if self.action_of(s).is_some() {
                    String::new()
                } else {
                    let shown = page_address(url);
                    if shown == title { String::new() } else { shown }
                }
            }
            Suggestion::Search {
                engine, suggested, ..
            } if !suggested => engine.clone(),
            Suggestion::Calc { expression, .. } => expression.clone(),
            Suggestion::Result { detail, .. } => detail.clone(),
            _ => String::new(),
        };
        (!detail.is_empty()).then_some(detail)
    }

    /// The selected row's colours in a site's search: its accent, with black or white text (scopeColors.ts).
    fn scope_colors(&self) -> Option<(gpui::Rgba, gpui::Rgba)> {
        let accent = self.scope.as_ref()?.color.clone()?;
        let text = if bay_theme::is_light_color(&accent) {
            "#000000"
        } else {
            "#FFFFFF"
        };
        Some((color(&accent), color(text)))
    }

    /// A result row (PaletteResultRow): its icon, title, what's beside it, and its keycaps at the end.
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
        let title = title_of(s);
        let action = self.action_of(s);
        let switches = matches!(
            s,
            Suggestion::Page {
                tab_id: Some(_),
                ..
            }
        );
        let detail = self.detail_of(i, s, &title);
        let history_search = self.history_search(s).is_some();
        let secondary = tint.unwrap_or_else(|| color(&theme.text_secondary));
        let icon: AnyElement = match s {
            _ if action.is_some() => Icon::new(action.map_or("command", |a| a.icon.as_str()))
                .size(13.)
                .color(secondary)
                .into_any_element(),
            Suggestion::Page { url, favicon, .. } => {
                self.favicon(url, favicon.as_deref(), 16., theme, cx)
            }
            Suggestion::Create { site, .. } => {
                self.favicon(&format!("https://{site}"), None, 16., theme, cx)
            }
            Suggestion::Result {
                image: Some(image), ..
            } => img(image.clone())
                .size(px(16.))
                .rounded(px(3.))
                .into_any_element(),
            Suggestion::Emoji { value, .. } => div()
                .w(px(20.))
                .flex()
                .justify_center()
                .text_size(px(17.))
                .child(SharedString::from(value.clone()))
                .into_any_element(),
            other => Icon::new(match other {
                Suggestion::Scope { .. } => "magnifyingglass.circle",
                Suggestion::Result { .. } => "doc.text.magnifyingglass",
                _ => "magnifyingglass",
            })
            .size(13.)
            .color(secondary)
            .into_any_element(),
        };
        let icon = if self.page_context {
            div()
                .size(px(20.))
                .flex_none()
                .rounded(px(5.))
                .bg(color(&theme.toolbar_hover))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
                .into_any_element()
        } else {
            div()
                .min_w(px(16.))
                .h(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
                .into_any_element()
        };
        let hint = action.and_then(|a| a.hint.clone());
        let trailing: Option<AnyElement> = if switches {
            Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(secondary)
                            .child("Switch to Tab"),
                    )
                    .child(keycaps(theme, "→", tint))
                    .into_any_element(),
            )
        } else if let (Some(hint), true) = (&hint, self.page_context) {
            Some(keycaps(theme, hint, None))
        } else if selected {
            Some(keycaps(theme, "↩", tint))
        } else if let Suggestion::Scope { .. } = s {
            Some(keycaps(theme, "⇥", None))
        } else {
            hint.map(|hint| keycaps(theme, &hint, None))
        };
        let fill = colors.map(|c| c.0).or_else(|| {
            selected.then(|| color(if theme.dark { "#FFFFFF10" } else { "#0000000B" }))
        });
        let fill = fill.or_else(|| {
            (self.hovered == Some(i))
                .then(|| color(if theme.dark { "#FFFFFF0A" } else { "#00000006" }))
        });
        let label = match s {
            Suggestion::Page {
                tab_id: Some(_), ..
            } => format!("{title}, switch to tab"),
            Suggestion::Page {
                cleaned_id: Some(_),
                ..
            } => format!("{title}, restore tab"),
            Suggestion::Emoji { .. } => format!("{title}, copy emoji"),
            Suggestion::Calc { expression, .. } => format!("{title}, {expression}, copy answer"),
            _ if self.history_search(s).is_some() => {
                format!("{title}, {}", detail.as_deref().unwrap_or_default())
            }
            _ => title.clone(),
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
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(11.))
            .rounded(px(9.))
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
                } => r.child(view::calculation(theme, expression, value, selected)),
                _ => r
                    .child(icon)
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .max_w(gpui::relative(if history_search {
                                0.66
                            } else if detail.is_some() {
                                0.53
                            } else {
                                0.85
                            }))
                            .truncate()
                            .text_size(px(13.))
                            .text_color(tint.unwrap_or_else(|| color(&theme.text_primary)))
                            .child(SharedString::from(title)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(secondary)
                            .children(detail.map(SharedString::from)),
                    )
                    .children(trailing),
            })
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

    /// The field's icon (PaletteContent leadingIcon): the page's own on ⌘L, the tab a typed row switches to, else
    /// a magnifying glass.
    fn leading_icon(&self, theme: &bay_theme::Theme, cx: &mut Context<Self>) -> AnyElement {
        let page = if self.page_context {
            let b = self.host.store(cx);
            b.active_tab_id(&self.window_id, None)
                .and_then(|id| b.tabs.get(&id))
                .map(|t| (t.url.clone(), t.favicon.clone()))
        } else {
            match self.current_row() {
                Some(Suggestion::Page {
                    url,
                    favicon,
                    tab_id: Some(_),
                    ..
                }) if !self.typed.trim().is_empty() => Some((url, favicon)),
                _ => None,
            }
        };
        match page {
            Some((url, favicon)) => self.favicon(&url, favicon.as_deref(), 20., theme, cx),
            None => div()
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("magnifyingglass")
                        .size(16.)
                        .color(color(&theme.text_secondary)),
                )
                .into_any_element(),
        }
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

    /// What ↩ does to a row, on the footer's first button and atop its menu; `open` for a plain one.
    fn submit_label(&self, row: Option<&Suggestion>, open: &str) -> String {
        match row {
            Some(Suggestion::Page {
                tab_id: Some(_), ..
            }) => "Switch to Tab".to_owned(),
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
        let theme = bay_pages::page_theme(self.host.store(cx), &self.window_id, window);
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
        // Centred in the window (CenteredPalette): 760 wide at most, one height whatever it lists.
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = PALETTE_MAX_WIDTH.min(vw - 32.);
        let max_height = (vh - 56.).clamp(160., 620.);
        let height = PALETTE_HEIGHT.min(max_height);
        let left = (vw - width) / 2.;
        let top = ((vh - height) / 2.).max(16.);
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
        let empty = items.is_empty().then(|| {
            div()
                .px(px(10.))
                .py(px(10.))
                .text_size(px(13.))
                .text_color(color(&theme.text_secondary))
                .child("Type an address or search.")
        });

        let field_row = div()
            .h(px(PALETTE_FIELD_HEIGHT))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.leading_icon(&theme, cx))
            .when_some(self.scope.clone(), |row, scope| {
                row.child(self.scope_chip(&scope, &theme, cx))
            })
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
            );

        let label = self.submit_label(self.current_row().as_ref(), "Open");
        let top_result = self.top_result();
        let has_rows = !self.items.is_empty();
        let footer = div()
            .h(px(PALETTE_FOOTER_HEIGHT))
            .flex_none()
            .px(px(7.))
            .pb(px(7.))
            .flex()
            .items_center()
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
            .child(div().flex_1())
            .when(!self.page_context, |f| {
                f.child(
                    footer_group(&theme)
                        .child(
                            footer_button("command-bar-submit", &theme, &label, None, Some("↩"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open(&Open, window, cx)),
                                ),
                        )
                        .when(top_result.is_some(), |g| {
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
                        // ⌘K acts on a row: with none there's nothing for it to open.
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

        let menu = self.render_menu(&theme, width, height, window, cx);
        let now = bay_widgets::clock::now();
        let progress = self.presence.value(now, cx.reduce_motion());
        let closing = !self.presence.target();
        if self.presence.moving(now, cx.reduce_motion()) {
            window.request_animation_frame();
        }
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
                PaletteSurface::new(&theme, 22., false).child(
                    div()
                        .h(px(height))
                        .flex()
                        .flex_col()
                        .text_color(color(&theme.text_primary))
                        .child(field_row)
                        .child(
                            div()
                                .id("command-bar-rows")
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .px(px(7.))
                                .pt(px(PALETTE_LIST_TOP))
                                .pb(px(6.))
                                .role(Role::ListBox)
                                .children(list)
                                .children(empty),
                        )
                        .child(footer),
                ),
            )
            .children(menu)
            .opacity(progress)
            .when(!closing, |d| d.mt(px((1. - progress) * 6.)));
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
