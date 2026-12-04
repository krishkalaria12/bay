//! The command bar (components/commandBar/CommandBar.tsx, open.ts): ⌘L navigates the shown tab, ⌘T opens a new one.
//! Rows come from bay-core's suggestions over the space's tabs, history, bookmarks and cleaned-up tabs, with the search
//! engine's own; the field fills in the top page's address after what was typed. ↑↓ (and ⌃N/⌃P) move through the rows,
//! ⇥ fills in the completion or searches the site the text names, ↩ opens the row, ⌘↩ and ⌥↩ in a new tab, ⇧↩ in a new
//! window (or the top result of a site search), ⌘⇧↩ searches what was typed, ⌃↩ adds www. and .com.

use std::ops::Range;

use bay_core::input::engines::{SearchEngine, parse_suggestions_body, suggest_request_url};
use bay_core::input::scope_suggest::{parse_scope_suggestions, scope_suggest_request};
use bay_core::input::site_search::{SearchScope, find_scope, scoped_search_url};
use bay_core::input::suggest::{
    SuggestArchived, SuggestBookmark, SuggestEngine, SuggestHistory, SuggestOptions, SuggestTab,
    Suggestion, SuggestionSource, build_suggestions, display_url,
};
use bay_core::input::url::resolve_input;
use bay_engine::macos::shell;
use bay_runtime::bar_actions::{BarAction, bar_actions, shown_actions};
use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{GlassPanel, Icon, color};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyBinding, Role,
    SharedString, Window, actions, deferred, div, img, prelude::*, px,
};

use crate::app::{Shell, update_store};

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
    ]
);

const PALETTE_FIELD_HEIGHT: f32 = 58.;
const PALETTE_FOOTER_HEIGHT: f32 = 44.;
const PALETTE_ROW_HEIGHT: f32 = 38.;
const PALETTE_HEIGHT: f32 = 470.;
const PANEL_MAX_WIDTH: f32 = 720.;
const PANEL_MIN_WIDTH: f32 = 420.;
const ROW_LIMIT: u32 = 9;

pub fn bind_keys(cx: &mut App) {
    let c = Some("CommandBar");
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, c),
        KeyBinding::new("enter", Open, c),
        KeyBinding::new("cmd-enter", OpenNewTab, c),
        KeyBinding::new("alt-enter", OpenAltNewTab, c),
        KeyBinding::new("shift-enter", OpenShift, c),
        KeyBinding::new("cmd-shift-enter", ForceSearch, c),
        KeyBinding::new("ctrl-enter", OpenDotCom, c),
        KeyBinding::new("ctrl-shift-enter", OpenDotComWindow, c),
        KeyBinding::new("down", Next, c),
        KeyBinding::new("ctrl-n", Next, c),
        KeyBinding::new("up", Previous, c),
        KeyBinding::new("ctrl-p", Previous, c),
        KeyBinding::new("tab", TabKey, c),
        KeyBinding::new("shift-tab", Previous, c),
        KeyBinding::new("backspace", LeaveScope, c),
        KeyBinding::new("cmd-k", RowMenu, c),
        KeyBinding::new("cmd-/", AppMenu, c),
        KeyBinding::new("shift-backspace", Forget, c),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Disposition {
    Current,
    NewTab,
    NewWindow,
}

pub struct CommandBar {
    shell: Entity<Shell>,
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
    completion: String,
    /// The selected row; None while the field holds the page's own address unedited.
    selected: Option<usize>,
    /// The engine's suggestions and what they were for.
    remote: (String, Vec<String>),
    scope: Option<SearchScope>,
    /// What was typed before a scope was entered (Backspace on its chip puts it back).
    scope_from: String,
    scoped_results: (String, Vec<Suggestion>),
    sidebar_width: f32,
}

impl CommandBar {
    pub fn new(
        shell: Entity<Shell>,
        window_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextInput::new("Search or enter address", cx));
        cx.subscribe_in(&field, window, |this, field, _: &TextChanged, _, cx| {
            let text = field.read(cx).text().to_owned();
            this.typed_changed(text, cx);
        })
        .detach();
        cx.observe_in(&shell, window, |this, _, window, cx| {
            this.follow(window, cx)
        })
        .detach();
        Self {
            shell,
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
            completion: String::new(),
            selected: None,
            remote: (String::new(), Vec::new()),
            scope: None,
            scope_from: String::new(),
            scoped_results: (String::new(), Vec::new()),
            sidebar_width: 0.,
        }
    }

    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = width;
    }

    /// A new panel session (⌘L, ⌘T): the field holds its text, all selected, and takes the keyboard.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.shell.read(cx).store;
        let panel = b
            .window_ui
            .get(&self.window_id)
            .map(|ui| ui.panel.clone())
            .unwrap_or_default();
        if !panel.open {
            self.session = None;
            return;
        }
        if self.session == panel.session_id {
            return;
        }
        self.session.clone_from(&panel.session_id);
        self.new_tab = panel.mode.as_deref() == Some("newTab");
        self.search_tabs = panel.mode.as_deref() == Some("searchTabs");
        self.initial.clone_from(&panel.initial_text);
        self.typed.clone_from(&panel.initial_text);
        self.edited = false;
        self.suppress_completion = false;
        self.scope = None;
        self.items.clear();
        self.completion.clear();
        self.remote = (String::new(), Vec::new());
        let current = self.current_url(cx);
        self.selected =
            (self.initial.is_empty() || Some(&self.initial) != current.as_ref()).then_some(0);
        let text = self.initial.clone();
        self.field.update(cx, |field, cx| field.set_text(text, cx));
        window.focus(&self.field.focus_handle(cx), cx);
        if self.search_tabs || (!self.initial.is_empty() && Some(&self.initial) != current.as_ref())
        {
            self.refresh(cx);
        }
    }

    fn current_url(&self, cx: &App) -> Option<String> {
        let b = &self.shell.read(cx).store;
        b.active_tab_id(&self.window_id, None)
            .and_then(|id| b.tabs.get(&id))
            .map(|t| t.url.clone())
            .filter(|u| !u.is_empty())
    }

    /// The field changed: what was typed is what's before the selected completion.
    fn typed_changed(&mut self, text: String, cx: &mut Context<Self>) {
        // A deletion turns the completion off until the next character typed (CommandBar.tsx suppressCompletion).
        self.suppress_completion = text.len() < self.typed.len() || !text.starts_with(&self.typed);
        self.typed = text;
        self.edited = true;
        self.selected = Some(0);
        self.refresh(cx);
    }

    fn engine(&self, cx: &App) -> SearchEngine {
        self.shell.read(cx).store.settings.search_engine()
    }

    /// The rows for what's typed now, and the engine's suggestions asked for.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.typed.trim().to_owned();
        if self.search_tabs {
            self.items = self.tab_rows(&query, cx);
            self.completion.clear();
            self.selected = Some(0);
            cx.notify();
            return;
        }
        if let Some(scope) = self.scope.clone() {
            self.items = if self.scoped_results.0 == query {
                self.scoped_results.1.clone()
            } else {
                Vec::new()
            };
            self.completion.clear();
            self.fetch_scoped(scope, query, cx);
            cx.notify();
            return;
        }
        let engine = self.engine(cx);
        let b = &self.shell.read(cx).store;
        let source = suggestion_source(b, &self.window_id);
        let remote = if self.remote.0 == query {
            self.remote.1.clone()
        } else if !self.remote.0.is_empty()
            && query
                .to_lowercase()
                .starts_with(&self.remote.0.to_lowercase())
        {
            self.remote
                .1
                .iter()
                .filter(|s| s.to_lowercase().starts_with(&query.to_lowercase()))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let active = b.active_tab_id(&self.window_id, None);
        let options = SuggestOptions {
            limit: ROW_LIMIT,
            remote_limit: 4,
            pages_ahead: 3,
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
        let suggestions_on = b
            .settings
            .value("searchSuggestions")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let private = b.windows.get(&self.window_id).is_some_and(|w| w.incognito);
        let result = build_suggestions(&self.typed, &source, &options);
        let url = b
            .active_tab_id(&self.window_id, None)
            .and_then(|id| b.tabs.get(&id))
            .map_or("", |tab| tab.url.as_str());
        let mut actions = bar_actions(
            b,
            &self.window_id,
            crate::boosts::available(url),
            crate::commands::runs,
        );
        actions.extend(
            crate::plugins::bar_commands(!url.is_empty())
                .into_iter()
                .map(|(id, title, icon, keywords)| BarAction {
                    id,
                    title,
                    icon,
                    hint: None,
                    keywords,
                }),
        );
        let (lead, after) = shown_actions(&query, &actions);
        self.items = with_actions(result.items, lead.as_ref(), &after);
        self.actions = lead.into_iter().chain(after).collect();
        self.completion = if self.suppress_completion {
            String::new()
        } else {
            result.completion
        };
        self.show_completion(cx);
        if suggestions_on && !private && self.remote.0 != query {
            self.fetch_remote(engine, query, cx);
        }
        cx.notify();
    }

    /// The field shows what was typed, then the completion selected.
    fn show_completion(&mut self, cx: &mut Context<Self>) {
        if self.completion.is_empty() {
            return;
        }
        let shown = format!("{}{}", self.typed, self.completion);
        let range: Range<usize> = self.typed.len()..shown.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(shown, range, cx));
    }

    fn fetch_remote(&mut self, engine: SearchEngine, query: String, cx: &mut Context<Self>) {
        let Some(url) = suggest_request_url(&engine, &query) else {
            return;
        };
        let bar = cx.entity().downgrade();
        let mut async_cx = cx.to_async();
        shell::fetch(&url, move |body| {
            let list = body.map(parse_suggestions_body).unwrap_or_default();
            let _ = bar.update(&mut async_cx, |bar, cx| {
                // An answer for text no longer typed is dropped.
                if bar.typed.trim() != query || bar.scope.is_some() {
                    return;
                }
                bar.remote = (query, list);
                bar.refresh(cx);
            });
        });
    }

    fn fetch_scoped(&mut self, scope: SearchScope, query: String, cx: &mut Context<Self>) {
        if self.scoped_results.0 == query {
            return;
        }
        let Some(url) = scope_suggest_request(scope.clone(), query.clone()) else {
            return;
        };
        let bar = cx.entity().downgrade();
        let mut async_cx = cx.to_async();
        shell::fetch(&url, move |body| {
            let rows = body
                .map(|body| parse_scope_suggestions(scope, body))
                .unwrap_or_default();
            let _ = bar.update(&mut async_cx, |bar, cx| {
                if bar.typed.trim() != query || bar.scope.is_none() {
                    return;
                }
                bar.scoped_results = (query, rows);
                bar.refresh(cx);
            });
        });
    }

    /// Search Tabs' rows: the window's tabs (every space's, a private window's own), most recent first, those whose
    /// name or address holds every word typed.
    fn tab_rows(&self, query: &str, cx: &App) -> Vec<Suggestion> {
        let b = &self.shell.read(cx).store;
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
                let hay = format!("{} {} {}", crate::sidebar::tab_title(t), t.title, t.url)
                    .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .take(40)
            .map(|t| Suggestion::Page {
                url: t.url.clone(),
                title: crate::sidebar::tab_title(t),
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

    /// The row's actions (⌘K, rowActions.ts rowMenuActions): open it as ↩ does, in a new tab, behind, copy its link,
    /// and close its tab or forget the page.
    fn row_menu(&mut self, _: &RowMenu, window: &mut Window, cx: &mut Context<Self>) {
        use bay_widgets::{MenuItem, show_menu};
        let Some(row) = self.current_row() else {
            return;
        };
        let primary = match &row {
            Suggestion::Page {
                tab_id: Some(_), ..
            } => "Switch to Tab",
            Suggestion::Page {
                cleaned_id: Some(_),
                ..
            } => "Restore Tab",
            Suggestion::Calc { .. } => "Copy Answer",
            Suggestion::Emoji { .. } => "Copy Emoji",
            _ if self.new_tab => "Open in New Tab",
            _ => "Open",
        };
        let mut items = vec![match self.action_of(&row) {
            Some(action) => MenuItem::action("open", &action.title).symbol(&action.icon),
            None => MenuItem::action("open", primary).symbol("arrow.up.right"),
        }];
        let url = row_url(&row);
        let tab = match &row {
            Suggestion::Page { tab_id, .. } => tab_id.clone(),
            _ => None,
        };
        if url.is_some() {
            if !self.new_tab {
                items.push(
                    MenuItem::action("newTab", "Open in New Tab").symbol("plus.square.on.square"),
                );
            }
            items.push(MenuItem::action("background", "Open in Background Tab").symbol("plus"));
            items.push(MenuItem::action("copy", "Copy Link").symbol("link"));
            if tab.is_some() {
                items.push(MenuItem::separator());
                items.push(MenuItem::action("close", "Close Tab").symbol("xmark"));
            } else if forgettable(&row) {
                items.push(MenuItem::separator());
                items.push(MenuItem::action("forget", "Forget This Page").symbol("trash"));
            }
        }
        let Some(choice) = show_menu(&items) else {
            return;
        };
        match choice.as_str() {
            "open" => self.choose(Some(row), Disposition::Current, false, window, cx),
            "newTab" => self.choose(Some(row), Disposition::NewTab, false, window, cx),
            "background" => {
                if let Some(url) = url {
                    self.go(&url, Disposition::NewTab, true, cx);
                }
            }
            "copy" => {
                if let Some(url) = url {
                    crate::site::copy_text(&url, cx);
                }
            }
            "close" => {
                if let Some(tab) = tab {
                    update_store(&self.shell, cx, |b| b.close_tab(&tab));
                }
            }
            "forget" => self.forget(&row, cx),
            _ => {}
        }
    }

    fn on_forget(&mut self, _: &Forget, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.current_row().filter(forgettable) {
            self.forget(&row, cx);
        }
    }

    /// ⇧⌫ on a visited page: it leaves the space's history, and the rows.
    fn forget(&mut self, row: &Suggestion, cx: &mut Context<Self>) {
        let Some(url) = row_url(row) else {
            return;
        };
        let w = self.window_id.clone();
        update_store(&self.shell, cx, |b| {
            let space = b
                .active_tab_id(&w, None)
                .and_then(|id| b.tabs.get(&id))
                .map(|t| t.space_id.clone())
                .or_else(|| b.windows.get(&w).map(|win| win.space_id.clone()));
            if let Some(space) = space {
                b.remove_history(&space, &[url]);
            }
        });
        if let Some(at) = self.items.iter().position(|s| s == row) {
            self.items.remove(at);
            self.selected = self
                .selected
                .filter(|_| !self.items.is_empty())
                .map(|s| s.min(self.items.len() - 1));
        }
        cx.notify();
    }

    /// The Bay menu (⌘/, appActions.ts): feedback, the changelog, shortcuts, About and Settings. The items the app
    /// doesn't run yet are off.
    fn app_menu(&mut self, _: &AppMenu, _: &mut Window, cx: &mut Context<Self>) {
        use bay_widgets::{MenuItem, show_menu};
        let command = |id: &str, title: &str, symbol: &str| {
            MenuItem::action(id, title)
                .symbol(symbol)
                .enabled(crate::commands::runs(id))
        };
        let changelog = shell::info_string("NNReleaseNotesURL")
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .map(
                |page| match shell::info_string("CFBundleShortVersionString") {
                    Some(version) => format!("{page}#{version}"),
                    None => page,
                },
            );
        let mut items = vec![command("sendFeedback", "Send Feedback", "text.bubble")];
        if changelog.is_some() {
            items.push(MenuItem::action("changelog", "Changelog").symbol("doc.text"));
        }
        let is_default = shell::is_default_browser();
        items.push(command(
            "keyboardShortcuts",
            "Keyboard Shortcuts",
            "command",
        ));
        if !is_default {
            items.extend([
                MenuItem::separator(),
                MenuItem::action("defaultBrowser", "Make Bay the Default Browser").symbol("globe"),
            ]);
        }
        items.extend([
            MenuItem::separator(),
            command("showOnboarding", "Set up Bay", "checklist"),
            MenuItem::separator(),
            MenuItem::action("about", "About Bay").symbol("info.circle"),
            command("openSettings", "Settings", "gearshape"),
        ]);
        let Some(choice) = show_menu(&items) else {
            return;
        };
        let w = self.window_id.clone();
        update_store(&self.shell, cx, |b| b.close_panel(&w));
        match choice.as_str() {
            "changelog" => {
                if let Some(url) = changelog {
                    self.go(&url, Disposition::NewTab, false, cx);
                }
            }
            "about" => shell::about_panel(),
            "defaultBrowser" => shell::set_default_browser(|_| {}),
            other => {
                let _ = self
                    .shell
                    .read(cx)
                    .queue()
                    .unbounded_send(crate::app::Inbound::Menu(other.to_owned()));
            }
        }
    }

    // MARK: Keys

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        if self.scope.is_some() {
            return self.leave_scope(false, cx);
        }
        let w = self.window_id.clone();
        update_store(&self.shell, cx, |b| b.close_panel(&w));
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as isize;
        let at = self.selected.map_or(-1, |s| s as isize);
        let next = ((at + delta).max(-1) + len) % len;
        self.selected = Some(next as usize);
        // Arrowing through rows fills the field with the row, as Chrome's omnibox; the top row keeps what was typed.
        let fill = if next > 0 {
            fill_text(&self.items[next as usize])
        } else {
            None
        };
        let text = fill.unwrap_or_else(|| format!("{}{}", self.typed, self.completion));
        let end = text.len();
        self.field
            .update(cx, |field, cx| field.set_text_selected(text, end..end, cx));
        cx.notify();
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
        if !self.completion.is_empty() {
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
        let b = &self.shell.read(cx).store;
        let space = b
            .windows
            .get(&self.window_id)
            .map(|w| w.space_id.clone())
            .unwrap_or_default();
        find_scope(&self.typed, &b.settings.search_engines(), || {
            let mut hosts: Vec<String> = b
                .tabs
                .values()
                .filter(|t| t.space_id == space && !t.url.is_empty())
                .map(|t| bay_core::input::url::host_of(&t.url))
                .collect();
            hosts.extend(
                b.history
                    .get(&space)
                    .into_iter()
                    .flatten()
                    .map(|h| bay_core::input::url::host_of(&h.url)),
            );
            hosts
        })
    }

    fn enter_scope(&mut self, scope: SearchScope, cx: &mut Context<Self>) {
        self.scope_from = std::mem::take(&mut self.typed);
        self.scope = Some(scope);
        self.scoped_results = (String::new(), Vec::new());
        self.items.clear();
        self.completion.clear();
        self.selected = Some(0);
        self.field.update(cx, |field, cx| field.set_text("", cx));
        cx.notify();
    }

    fn leave_scope(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.scope = None;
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
        if let Some(Suggestion::Search { query, .. }) = &current
            && self.scope.is_none()
        {
            let url = format!(
                "https://duckduckgo.com/?q={}",
                urlencoding(&format!("\\{}", query.trim()))
            );
            return self.go(&url, Disposition::Current, false, cx);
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
        update_store(&self.shell, cx, |b| {
            b.close_panel(&w);
            b.set_focused_window(&w);
        });
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            if id.starts_with("plugin:") {
                let tab = shell.read(cx).store.active_tab_id(&w, None);
                crate::plugins::run_choice(
                    &w,
                    &id,
                    crate::plugins::Source::CommandBar,
                    tab.as_deref(),
                    cx,
                );
                return;
            }
            shell.update(cx, |shell, cx| {
                crate::commands::run(shell, &id, cx);
                shell.changed(cx);
            });
        });
    }

    // MARK: Opening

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
            if self.scope.is_some() {
                return;
            }
            if text.trim().is_empty()
                || (!self.edited && Some(&text) == self.current_url(cx).as_ref())
            {
                let w = self.window_id.clone();
                return update_store(&self.shell, cx, |b| b.close_panel(&w));
            }
            return self.go(
                &resolve_input(&text, &engine.url),
                disposition,
                background,
                cx,
            );
        };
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
                    return update_store(&self.shell, cx, |b| {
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
                    return update_store(&self.shell, cx, |b| {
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
        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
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
        update_store(&self.shell, cx, |b| {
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

    fn row(
        &self,
        i: usize,
        s: &Suggestion,
        theme: &bay_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected == Some(i);
        let (title, mut accessory) = labels(s);
        let action = self.action_of(s);
        if let Some(hint) = action.and_then(|a| a.hint.clone()) {
            accessory = Some(hint);
        }
        let icon: AnyElement = match s {
            _ if action.is_some() => Icon::new(action.map_or("", |a| a.icon.as_str()))
                .size(13.)
                .color(color(&theme.text_secondary))
                .into_any_element(),
            Suggestion::Page { url, favicon, .. } => {
                self.favicon(url, favicon.as_deref(), theme, cx)
            }
            Suggestion::Create { site, .. } => {
                self.favicon(&format!("https://{site}"), None, theme, cx)
            }
            Suggestion::Result {
                image: Some(image), ..
            } => img(image.clone())
                .size(px(16.))
                .rounded(px(3.))
                .into_any_element(),
            Suggestion::Emoji { value, .. } => div()
                .w(px(20.))
                .text_size(px(17.))
                .child(SharedString::from(value.clone()))
                .into_any_element(),
            other => Icon::new(match other {
                Suggestion::Calc { .. } => "equal.circle",
                Suggestion::Scope { .. } => "magnifyingglass.circle",
                Suggestion::Result { .. } => "doc.text.magnifyingglass",
                _ => "magnifyingglass",
            })
            .size(13.)
            .color(color(&theme.text_secondary))
            .into_any_element(),
        };
        let bar = cx.entity();
        let hover = cx.entity();
        let row = s.clone();
        div()
            .id(("suggestion", i))
            .h(px(PALETTE_ROW_HEIGHT))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .when(selected, |r| r.bg(color(&theme.row_selected)))
            .role(Role::ListBoxOption)
            .aria_label(SharedString::from(title.clone()))
            .on_hover(move |hovered, _, cx| {
                if *hovered {
                    hover.update(cx, |bar, cx| {
                        if bar.selected != Some(i) {
                            bar.selected = Some(i);
                            cx.notify();
                        }
                    });
                }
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
            .child(
                div()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(14.))
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(title)),
            )
            .when_some(accessory, |r, a| {
                r.child(
                    div()
                        .flex_none()
                        .max_w(px(260.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(a)),
                )
            })
            .into_any_element()
    }

    /// Site Controls beside the page's address, as the field's dropdown has it.
    fn site_controls_button(
        &self,
        theme: &bay_theme::Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.new_tab || self.search_tabs || self.scope.is_some() {
            return None;
        }
        self.current_url(cx).filter(|url| !url.is_empty())?;
        let (bar, hover) = (cx.entity(), color(&theme.toolbar_hover));
        Some(
            div()
                .id("command-bar-site-controls")
                .flex_none()
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .hover(move |s| s.bg(hover))
                .role(Role::Button)
                .aria_label("Site Controls")
                .tooltip(bay_widgets::tooltip("Site Controls"))
                .on_click(move |_, _, cx| {
                    bar.update(cx, |bar, cx| bar.run_action("siteControls", cx));
                })
                .child(
                    Icon::new("slider.horizontal.3")
                        .size(15.)
                        .color(color(&theme.text_secondary)),
                )
                .into_any_element(),
        )
    }

    fn favicon(
        &self,
        url: &str,
        icon: Option<&str>,
        theme: &bay_theme::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let profile = {
            let b = &self.shell.read(cx).store;
            b.windows
                .get(&self.window_id)
                .map(|w| b.engine_profile(&w.space_id))
                .unwrap_or_default()
        };
        let image = self
            .shell
            .update(cx, |shell, _| shell.engine.favicon(&profile, url, icon));
        match image {
            Some(image) => img(image).size(px(16.)).rounded(px(3.)).into_any_element(),
            None => Icon::new("globe")
                .size(14.)
                .color(color(&theme.text_secondary))
                .into_any_element(),
        }
    }
}

impl Focusable for CommandBar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CommandBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = {
            let shell = self.shell.read(cx);
            let dark = matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            );
            let look = bay_theme::LookInputs {
                app_dark: dark,
                ..Default::default()
            };
            bay_theme::theme_for(&bay_theme::theme_key(
                &shell.store,
                Some(&self.window_id),
                None,
                &look,
            ))
        };
        let placeholder = color(&theme.placeholder);
        let scope_name = self.scope.as_ref().map(|s| s.name.clone());
        self.field.update(cx, |field, cx| {
            field.style(placeholder.into(), 17., cx);
            field.set_placeholder(
                match &scope_name {
                    Some(name) => format!("Search {name}"),
                    None if self.search_tabs => "Search Tabs".to_owned(),
                    None if self.new_tab => "Search or enter address".to_owned(),
                    None => "Search or enter address".to_owned(),
                },
                cx,
            );
        });
        let viewport = window.viewport_size();
        let page_width = f32::from(viewport.width) - self.sidebar_width;
        let width = (page_width - 48.).clamp(PANEL_MIN_WIDTH, PANEL_MAX_WIDTH);
        let left = self.sidebar_width + (page_width - width) / 2.;
        let height = PALETTE_HEIGHT.min(f32::from(viewport.height) - 80.);
        let items = self.items.clone();
        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(i, s)| self.row(i, s, &theme, cx))
            .collect();
        let tab_scope = self.scope.is_none().then(|| self.tab_scope(cx)).flatten();
        let hint = match (&self.scope, &tab_scope) {
            _ if self.search_tabs => "↩ Switch to Tab   esc Close",
            (Some(_), _) => "↩ Search   ⌫ Leave",
            (None, Some(_)) => "⇥ Search the site   ↩ Open   ⌘↩ New Tab",
            _ if self.new_tab => "↩ Open   ⌘↩ Open Behind   ⌘K Actions",
            _ => "↩ Open   ⌘↩ New Tab   ⌘K Actions",
        };
        deferred(
            div()
                .id("command-bar")
                .absolute()
                .top(px(72.))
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
                .occlude()
                .role(Role::Dialog)
                .aria_label(if self.new_tab {
                    "New Tab"
                } else {
                    "Command bar"
                })
                .child(
                    GlassPanel::new(&theme).radius(14.).child(
                        div()
                            .h(px(height))
                            .flex()
                            .flex_col()
                            .text_color(color(&theme.text_primary))
                            .child(
                                div()
                                    .h(px(PALETTE_FIELD_HEIGHT))
                                    .flex_none()
                                    .px(px(18.))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .border_b(px(0.5))
                                    .border_color(color(&theme.divider))
                                    .when_some(self.scope.clone(), |row, scope| {
                                        row.child(
                                            div()
                                                .px(px(8.))
                                                .h(px(24.))
                                                .flex()
                                                .items_center()
                                                .rounded(px(6.))
                                                .text_size(px(13.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .bg(scope
                                                    .color
                                                    .as_deref()
                                                    .map_or(color(&theme.chip_border), color))
                                                .text_color(gpui::white())
                                                .child(SharedString::from(scope.name)),
                                        )
                                    })
                                    .when(self.scope.is_none(), |row| {
                                        row.child(
                                            Icon::new("magnifyingglass")
                                                .size(15.)
                                                .color(color(&theme.text_secondary)),
                                        )
                                    })
                                    .child(div().flex_1().child(self.field.clone()))
                                    .children(self.site_controls_button(&theme, cx)),
                            )
                            .child(
                                div()
                                    .id("command-bar-rows")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p(px(6.))
                                    .role(Role::ListBox)
                                    .children(rows),
                            )
                            .child(
                                div()
                                    .h(px(PALETTE_FOOTER_HEIGHT))
                                    .flex_none()
                                    .px(px(18.))
                                    .flex()
                                    .items_center()
                                    .border_t(px(0.5))
                                    .border_color(color(&theme.divider))
                                    .text_size(px(12.))
                                    .text_color(color(&theme.text_tertiary))
                                    .child(hint),
                            ),
                    ),
                ),
        )
        .with_priority(1)
    }
}

/// A row's title and what's beside it (SuggestionRow.tsx labels).
fn labels(s: &Suggestion) -> (String, Option<String>) {
    match s {
        Suggestion::Page {
            url,
            title,
            tab_id,
            cleaned_id,
            ..
        } => {
            let name = if title.is_empty() {
                display_url(url)
            } else {
                title.clone()
            };
            if tab_id.is_some() {
                (name, Some("Switch to Tab".to_owned()))
            } else if cleaned_id.is_some() {
                (name, Some("Restore Tab".to_owned()))
            } else if title.is_empty() {
                (name, None)
            } else {
                (name, Some(display_url(url)))
            }
        }
        Suggestion::Search {
            query,
            engine,
            suggested,
            ..
        } => (
            query.clone(),
            (!suggested).then(|| format!("Search {engine}")),
        ),
        Suggestion::Calc {
            value, expression, ..
        } => (value.clone(), Some(expression.clone())),
        Suggestion::Emoji { name, .. } => (name.clone(), None),
        Suggestion::Create { title, .. } => (title.clone(), None),
        Suggestion::Scope { scope } => (format!("Search {}", scope.name), Some("⇥".to_owned())),
        Suggestion::Result { title, detail, .. } => {
            (title.clone(), (!detail.is_empty()).then(|| detail.clone()))
        }
    }
}

/// What the field shows for an arrowed-to row (CommandBar.tsx fillText).
fn fill_text(s: &Suggestion) -> Option<String> {
    match s {
        Suggestion::Page { url, .. } | Suggestion::Result { url, .. } => Some(display_url(url)),
        Suggestion::Search { query, .. } => Some(query.clone()),
        Suggestion::Calc { value, .. } | Suggestion::Emoji { value, .. } => Some(value.clone()),
        _ => None,
    }
}

fn urlencoding(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What the bar searches: the window's space's tabs, its history, its profile's bookmarks, its cleaned-up tabs.
fn suggestion_source(b: &Browser, window_id: &str) -> SuggestionSource {
    let Some(w) = b.windows.get(window_id) else {
        return SuggestionSource::default();
    };
    let space = w.space_id.clone();
    // A peek's page isn't a tab to switch to.
    let tabs = b
        .tabs
        .values()
        .filter(|t| t.space_id == space && t.peek_of.is_none())
        .map(|t| SuggestTab {
            id: t.id.clone(),
            url: t.url.clone(),
            title: t.title.clone(),
            favicon: t.favicon.clone(),
            custom_title: t.custom_title.clone(),
            pinned_url: t.pinned_url.clone(),
            last_active_at: Some(t.last_active_at.0),
        })
        .collect();
    let history = b
        .history
        .get(&space)
        .into_iter()
        .flatten()
        .map(|h| SuggestHistory {
            url: h.url.clone(),
            title: h.title.clone(),
            favicon: h.favicon.clone(),
            visits: h.visits.0,
            last_visit: h.last_visit.0,
        })
        .collect();
    let bookmark_space = if w.incognito {
        b.settings.default_space_id().to_owned()
    } else {
        space.clone()
    };
    let bookmarks = b
        .bookmarks
        .by_url(&bookmark_space)
        .into_iter()
        .filter_map(|(url, ids)| match b.bookmarks.nodes.get(*ids.first()?)? {
            bay_state::store::BookmarkNode::Url { title, favicon, .. } => Some(SuggestBookmark {
                url: url.to_owned(),
                title: title.clone(),
                favicon: favicon.clone(),
            }),
            _ => None,
        })
        .collect();
    let cleaned = b
        .cleaned_tabs_for(window_id)
        .iter()
        .rev()
        .filter(|c| c.tab.space_id == space && !c.tab.url.is_empty())
        .map(|c| SuggestArchived {
            id: c.id.clone(),
            url: c.tab.url.clone(),
            title: c
                .tab
                .custom_title
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| c.tab.title.clone()),
            favicon: c.tab.favicon.clone(),
            closed_at: c.closed_at.0,
        })
        .collect();
    SuggestionSource {
        tabs,
        history,
        bookmarks,
        cleaned,
    }
}

/// What the id of a command's row starts with: bay-core's rows have no kind for one.
const ACTION: &str = "action:";

fn action_row(action: &BarAction) -> Suggestion {
    Suggestion::Create {
        id: format!("{ACTION}{}", action.id),
        title: action.title.clone(),
        url: String::new(),
        site: String::new(),
    }
}

/// The rows with the commands that match (suggest.ts): the one named exactly ahead of the pages, the others after the
/// search.
fn with_actions(
    mut items: Vec<Suggestion>,
    lead: Option<&BarAction>,
    after: &[BarAction],
) -> Vec<Suggestion> {
    let first = items
        .iter()
        .position(|s| !matches!(s, Suggestion::Emoji { .. } | Suggestion::Calc { .. }))
        .unwrap_or(items.len());
    let search = items[first..]
        .iter()
        .position(|s| {
            matches!(
                s,
                Suggestion::Search {
                    suggested: false,
                    ..
                }
            )
        })
        .map_or(first, |i| first + i + 1);
    items.splice(search..search, after.iter().map(action_row));
    items.splice(first..first, lead.map(action_row));
    items.truncate(ROW_LIMIT as usize);
    items
}

/// The address a row opens, when it has one.
fn row_url(row: &Suggestion) -> Option<String> {
    match row {
        Suggestion::Create { id, .. } if id.starts_with(ACTION) => None,
        Suggestion::Page { url, .. }
        | Suggestion::Search { url, .. }
        | Suggestion::Create { url, .. }
        | Suggestion::Result { url, .. } => Some(url.clone()),
        _ => None,
    }
}

/// A visited page the bar can forget (rowActions.ts forgettable): open tabs close instead, cleaned up ones restore.
fn forgettable(row: &Suggestion) -> bool {
    matches!(
        row,
        Suggestion::Page {
            tab_id: None,
            cleaned_id: None,
            visited: true,
            ..
        }
    )
}
