//! Find in a tab's page: its bar over the page, and what its fields and buttons do.

use bay_runtime::find_bar::{self, MARGIN};
use bay_state::store::FindState;
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::Icon;
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    Button, ButtonSize, IconButton, IconButtonSize, Surface, even_digits, ink, picture_button,
    style_field, surface_presence, text, typed,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, Focusable, KeyBinding, Role, SharedString,
    Window, actions, div, prelude::*, px,
};

use super::BrowserWindow;
use crate::app::update_store;

actions!(
    bay_window,
    [CloseFind, FindNext, FindPrevious, ReplaceMatch]
);

/// Return belongs to the fields, so on a button it still presses the button.
pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseFind, Some("FindBar")),
        KeyBinding::new("enter", FindNext, Some("FindField")),
        KeyBinding::new("shift-enter", FindPrevious, Some("FindField")),
        KeyBinding::new("enter", ReplaceMatch, Some("ReplaceField")),
    ]);
}

impl BrowserWindow {
    pub(super) fn shown_find_tab(&self, cx: &App) -> Option<String> {
        let shell = self.shell.read(cx);
        let id = shell.find_target(&self.id)?;
        shell
            .store
            .find
            .get(id)
            .filter(|f| f.open)
            .map(|_| id.to_owned())
    }

    /// The query changed: the page looks for it as it's typed.
    pub(super) fn find_changed(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(tab) = self.shown_find_tab(cx) else {
            return;
        };
        // A batch of edits can deliver multiple notifications for the same
        // final field text. Repeating a search advances the engine's selection.
        if self.shell.read(cx).store.find[&tab].query == query {
            return;
        }
        let shell = self.shell.clone();
        shell.update(cx, |shell, cx| {
            shell.store.set_find(&tab, |find| {
                find.query.clone_from(&query);
                find.count = None;
                find.active = 0;
            });
            if let Some(live) = shell.live(&tab) {
                live.page().find(&query, true, false);
            }
            shell.changed(cx);
        });
    }

    pub fn find_step(&mut self, tab: &str, forward: bool, cx: &mut Context<Self>) {
        let shell = self.shell.read(cx);
        let query = shell
            .store
            .find
            .get(tab)
            .map(|f| f.query.clone())
            .unwrap_or_default();
        if let Some(live) = shell.live(tab) {
            live.page().find(&query, forward, true);
        }
    }

    pub fn close_find(&mut self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.let_go_of_find(tab, cx);
        let shell = self.shell.clone();
        shell.update(cx, |shell, cx| {
            shell.finish_find(tab);
            if let Some(live) = shell.live(tab) {
                let native = live.native.clone();
                window.focus(&native.focus_handle(cx), cx);
            }
            shell.changed(cx);
        });
    }

    /// What the window held for the tab's Find goes, and so do the page's highlights.
    fn let_go_of_find(&mut self, tab: &str, cx: &App) {
        if self
            .find_request
            .take_if(|(owner, _)| owner == tab)
            .is_some()
        {
            self.outline = None;
        }
        self.find_note.take_if(|(owner, _)| owner == tab);
        if let Some(live) = self.shell.read(cx).live(tab) {
            live.page().stop_finding(false);
        }
    }

    /// ⌘W and the page's Escape put Find away in the store alone: its page still gets the keyboard back.
    pub(super) fn follow_closed_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.shell.read(cx).store;
        let Some((tab, _)) = &self.find_request else {
            return;
        };
        if b.find.get(tab).is_some_and(|find| find.open) {
            return;
        }
        let tab = tab.clone();
        let active = self.shell.read(cx).find_target(&self.id) == Some(&tab);
        self.let_go_of_find(&tab, cx);
        if active {
            window.focus(&self.focus_handle_for_page(cx), cx);
        }
    }

    /// Find in a split's other pane was clicked: that pane is the one in use, and its field takes the keyboard (`follow`).
    fn move_find(&self, tab: &str, cx: &mut Context<Self>) {
        update_store(&self.shell, cx, |b| {
            let at = b.now() as u64;
            if b.tabs.get(tab).is_some_and(|t| t.peek_of.is_none()) {
                b.activate(tab, None);
            }
            b.set_find(tab, |find| find.focus_request = Some(at));
        });
    }

    /// Replace (or Replace All) in the page's focused field (site/selection.ts replaceInField).
    pub fn replace_in_page(&mut self, tab: &str, all: bool, cx: &mut Context<Self>) {
        let shell = self.shell.read(cx);
        let Some(query) = shell
            .store
            .find
            .get(tab)
            .map(|f| f.query.clone())
            .filter(|q| !q.is_empty())
        else {
            return;
        };
        let Some(live) = shell.live(tab) else {
            return;
        };
        let replacement = shell.store.find[tab].replacement.clone();
        let args = serde_json::to_string(&(query.clone(), replacement, all)).unwrap_or_default();
        let code = format!(
            "({})({})",
            include_str!(concat!(env!("OUT_DIR"), "/replace.js")),
            &args[1..args.len() - 1]
        );
        let view = cx.entity().downgrade();
        let tab = tab.to_owned();
        let stamp = live.document_stamp();
        let async_cx = cx.to_async();
        live.page().evaluate(&code, move |answer| {
            let result: Option<serde_json::Value> =
                answer.and_then(|a| serde_json::from_str(&a).ok());
            let field = result
                .as_ref()
                .and_then(|r| r["field"].as_bool())
                .unwrap_or(false);
            let count = result
                .as_ref()
                .and_then(|r| r["count"].as_u64())
                .unwrap_or(0);
            let note = if !field {
                Some("Not in a text field".to_owned())
            } else if count == 0 {
                Some("No matches".to_owned())
            } else {
                all.then(|| format!("{count} replaced"))
            };
            let _ = view.update(&mut async_cx.clone(), |this, cx| {
                let shell = this.shell.read(cx);
                if this.shown_find_tab(cx).as_ref() != Some(&tab)
                    || !shell
                        .live(&tab)
                        .is_some_and(|l| l.document_stamp() == stamp)
                    || !shell.store.find.get(&tab).is_some_and(|f| f.query == query)
                {
                    return;
                }
                this.find_note = note.map(|note| (tab.clone(), note));
                this.find_note_version += 1;
                let version = this.find_note_version;
                if this.find_note.is_some() {
                    cx.spawn(async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(2200))
                            .await;
                        let _ = view.update(cx, |this, cx| {
                            if this.find_note_version == version {
                                this.find_note = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                if let Some(live) = this.shell.read(cx).live(&tab) {
                    live.page().find(&query, true, false);
                }
                cx.notify();
            });
        });
    }
}

/// The bar as it was last open, which is what fades out once Find has let go of its count and outline.
#[derive(Clone)]
struct Shown {
    find: FindState,
    outline: bool,
    note: Option<String>,
}

/// Find in the page, and Replace under it, for as long as any of it shows. `pane` is its pane's width.
pub(crate) fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    pane: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.read(cx);
    if shell
        .store
        .shown_peek(&view.id)
        .is_some_and(|p| p.from_id == tab_id)
        && !shell.pages_fullscreen(tab_id)
    {
        return None;
    }
    let find = shell.store.find.get(tab_id)?.clone();
    let open = find.open;
    let look = view.tools_look(theme);
    let r = look.roles;
    let key = SharedString::from(format!("find-shown:{tab_id}"));
    let shown = surface_presence(key, look.role, open, window, cx)?;

    // The window has one of each field: they're live in the pane in use, once they hold its words.
    let live = view.shown_find_tab(cx).as_deref() == Some(tab_id)
        && (view.find_request.as_ref()).is_some_and(|(owner, _)| owner == tab_id);
    let now = Shown {
        find,
        outline: live && view.has_outline(tab_id, cx),
        note: (view.find_note.as_ref())
            .filter(|(owner, _)| owner == tab_id)
            .map(|(_, note)| note.clone()),
    };
    let key = SharedString::from(format!("find-last:{tab_id}"));
    let last = window.use_keyed_state(key, cx, |_, _| now.clone());
    let Shown {
        find,
        outline,
        note,
    } = if open {
        last.update(cx, |last, _| last.clone_from(&now));
        now
    } else {
        last.read(cx).clone()
    };

    let fit = find_bar::fit(pane);
    let searching = !find.query.is_empty();
    let has_matches = find.count.is_some_and(|count| count > 0);
    let note = note.map(|note| status(note.clone(), note, &r));
    let (note_above, note_below) = if fit.replace_beside {
        (note, None)
    } else {
        (None, note)
    };
    let count = note_above.or_else(|| {
        let count = find.count.filter(|_| searching)?;
        Some(status(
            find_bar::count(find.active, count, fit.words),
            find_bar::count(find.active, count, true),
            &r,
        ))
    });
    let icon = |id, symbol, name| IconButton::new(id, symbol, name, &r).size(IconButtonSize::Small);
    let buttons = div()
        .flex_none()
        .flex()
        .gap(px(space::HAIR))
        .capture_any_mouse_down(keep_keyboard)
        .when(outline && fit.outline, |d| {
            d.child(
                icon("find-outline", "text.alignleft", "Page outline").on_click(
                    cx.listener(|view, _: &ClickEvent, window, cx| view.show_outline(window, cx)),
                ),
            )
        })
        .child(
            icon("find-up", "chevron.up", "Previous match")
                .disabled(!has_matches)
                .on_click(on(tab_id, |v, tab, _, cx| v.find_step(tab, false, cx), cx)),
        )
        .child(
            icon("find-down", "chevron.down", "Next match")
                .disabled(!has_matches)
                .on_click(on(tab_id, |v, tab, _, cx| v.find_step(tab, true, cx), cx)),
        )
        .child(icon("find-close", "xmark", "Close Find").on_click(on(
            tab_id,
            BrowserWindow::close_find,
            cx,
        )));
    let query = field(&QUERY, &view.find_field, live, find.query, tab_id, &r, cx);
    let find_line = line()
        .when(fit.magnifier, |d| d.child(mark("magnifyingglass", &r)))
        .child(query)
        .children(count)
        .child(buttons);

    let replace = find.replace.unwrap_or(false).then(|| {
        let words = find.replacement.clone();
        let words = field(
            &REPLACEMENT,
            &view.replace_field,
            live,
            words,
            tab_id,
            &r,
            cx,
        );
        let button = |id, title| {
            Button::new(id, title, &r)
                .size(ButtonSize::Small)
                .disabled(!searching)
        };
        let buttons = div()
            .flex_none()
            .flex()
            .gap(px(space::TIGHT))
            .capture_any_mouse_down(keep_keyboard)
            .child(button("replace-one", "Replace").on_click(on(
                tab_id,
                |v, tab, _, cx| v.replace_in_page(tab, false, cx),
                cx,
            )))
            .child(button("replace-all", "Replace All").on_click(on(
                tab_id,
                |v, tab, _, cx| v.replace_in_page(tab, true, cx),
                cx,
            )));
        let (beside, under) = if fit.replace_beside {
            (Some(buttons), None)
        } else {
            (None, Some(buttons))
        };
        div()
            .border_t(px(1.))
            .border_color(ink(r.separator))
            .child(
                line()
                    .when(fit.magnifier, |d| d.child(mark("arrow.triangle.swap", &r)))
                    .child(words)
                    .children(note_below)
                    .children(beside),
            )
            // In the tiniest window they don't fit side by side either.
            .children(under.map(|buttons| {
                line()
                    .pt_0()
                    .child(buttons.flex_1().min_w_0().flex_wrap().justify_end())
            }))
    });

    let bar = div()
        .id("find-bar")
        .absolute()
        .top(px(MARGIN - space::TIGHT * (1. - shown)))
        .right(px(MARGIN))
        .w(px(fit.width))
        .when(!open, |d| d.pointer_events_none())
        .key_context("FindBar")
        .on_action(on::<CloseFind>(tab_id, BrowserWindow::close_find, cx))
        .on_action(on::<FindNext>(
            tab_id,
            |v, tab, _, cx| v.find_step(tab, true, cx),
            cx,
        ))
        .on_action(on::<FindPrevious>(
            tab_id,
            |v, tab, _, cx| v.find_step(tab, false, cx),
            cx,
        ))
        .on_action(on::<ReplaceMatch>(
            tab_id,
            |v, tab, _, cx| v.replace_in_page(tab, false, cx),
            cx,
        ))
        .occlude()
        .role(Role::Search)
        .aria_label("Find on Page")
        .child(
            Surface::new(format!("find-surface:{tab_id}"), &look)
                .shown(shown)
                .child(find_line)
                .children(replace),
        );
    Some(bar.into_any_element())
}

/// What a click or a key does to the tab's Find.
fn on<E: 'static>(
    tab_id: &str,
    act: impl Fn(&mut BrowserWindow, &str, &mut Window, &mut Context<BrowserWindow>) + 'static,
    cx: &Context<BrowserWindow>,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let tab = tab_id.to_owned();
    cx.listener(move |view, _: &E, window, cx| act(view, &tab, window, cx))
}

/// A press on a button leaves the keyboard where it was: in the field, or in the page.
fn keep_keyboard(_: &gpui::MouseDownEvent, window: &mut Window, _: &mut App) {
    window.prevent_default();
}

fn line() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::LABEL))
        .py(px(space::SMALL))
        .pl(px(space::ITEM))
        .pr(px(space::SMALL))
}

/// The symbol before a field.
fn mark(symbol: &str, r: &Roles) -> Icon {
    Icon::new(symbol)
        .size(TextRole::Support.size())
        .color(ink(r.icon))
}

/// The count, or what Replace did. A screen reader says `spoken` each time it changes.
fn status(words: String, spoken: String, r: &Roles) -> impl IntoElement + use<> {
    let count = text(TextRole::Support, r.text_second, words)
        .id("find-count")
        .flex_none()
        .whitespace_nowrap()
        .font_features(even_digits());
    bay_widgets::a11y::spoken(count, spoken)
}

/// One of the bar's two fields.
pub(super) struct Entry {
    id: &'static str,
    context: &'static str,
    pub(super) name: &'static str,
}

pub(super) const QUERY: Entry = Entry {
    id: "find-query",
    context: "FindField",
    name: "Find on page",
};
pub(super) const REPLACEMENT: Entry = Entry {
    id: "find-replacement",
    context: "ReplaceField",
    name: "Replace with",
};

/// The window's field where it's `live`. Elsewhere its words, which move Find to their pane when they're clicked.
fn field(
    entry: &Entry,
    input: &Entity<TextInput>,
    live: bool,
    words: String,
    tab_id: &str,
    r: &Roles,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    if live {
        style_field(input, r, cx);
        return div()
            .flex_1()
            .min_w_0()
            .key_context(entry.context)
            .text_size(px(TextRole::Body.size()))
            .child(input.clone())
            .into_any_element();
    }
    let (words, color) = if words.is_empty() {
        (entry.name.into(), r.text_faint)
    } else {
        (SharedString::from(words), r.text)
    };
    picture_button(
        typed(div().id(entry.id), TextRole::Body)
            .flex_1()
            .min_w_0()
            .truncate()
            .cursor_text()
            .text_color(ink(color))
            .child(words),
        entry.name,
        corner::MARK,
        r,
        on(tab_id, |v, tab, _, cx| v.move_find(tab, cx), cx),
    )
    .into_any_element()
}
