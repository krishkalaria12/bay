//! Ask on Page's card, at the page's top right like Find: a question, and the Mac's
//! on-device answer (bay_runtime::ask_page, the Swift service askPage.ask). Opened by the askPage command (⌥⌘A).

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::platform::services::{self, Verb};
use bay_runtime::ask_page::{self, AskState, FOOTER, PLACEHOLDER};
use bay_state::Browser;
use bay_theme::Theme;
use bay_theme::design::{TextRole, space};
use bay_widgets::Icon;
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    IconButton, IconButtonSize, Popover, Side, SurfaceRole, ink, solid_look, style_field, text,
};
use gpui::{
    AnyElement, App, AppContext, AsyncApp, Context, Entity, Focusable, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, actions, div, px,
};
use serde_json::json;

use crate::app::Shell;
use crate::window::BrowserWindow;

actions!(bay_ask, [AskSubmit, AskClose]);

/// How long the model's status is trusted: Apple Intelligence can be turned on, or finish downloading, while Bay runs.
const STATUS_FOR: Duration = Duration::from_secs(3);
/// How long a page has to give its text.
const READ_FOR: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    /// Each tab's card.
    asks: HashMap<String, AskState>,
    /// Each tab's question field.
    fields: HashMap<String, Entity<TextInput>>,
    /// Cards just opened, whose field takes the keyboard on the window's next look: (window, tab).
    focus: Vec<(String, String)>,
    next: u64,
    pending: HashMap<String, u64>,
    status: Option<(Instant, String)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

impl State {
    fn close(&mut self, tab: &str) {
        self.asks.remove(tab);
        self.fields.remove(tab);
        self.pending.remove(tab);
        self.focus.retain(|(_, id)| id != tab);
    }
}

pub fn forget_closed(shell: &Shell) {
    STATE.with_borrow_mut(|s| {
        let stale: Vec<_> = s
            .asks
            .iter()
            .filter(|(tab, ask)| {
                shell
                    .store
                    .tabs
                    .get(*tab)
                    .is_none_or(|t| !shell.store.windows.contains_key(&t.window_id))
                    || ask
                        .document
                        .is_some_and(|doc| shell.live(tab).map(|l| l.document_stamp()) != Some(doc))
            })
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab in stale {
            s.close(&tab);
        }
        s.focus.retain(|(w, _)| shell.store.windows.contains_key(w));
    });
}

pub fn bind_keys(cx: &mut App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("enter", AskSubmit, Some("AskPage")),
        KeyBinding::new("escape", AskClose, Some("AskPage")),
    ]);
}

/// Where the Mac's model stands ("available", "off", …), read again every few seconds.
fn model_status() -> String {
    STATE.with_borrow_mut(|s| {
        if let Some((at, status)) = &s.status
            && at.elapsed() < STATUS_FOR
        {
            return status.clone();
        }
        let status = services::ask(Verb::AskPageStatus, &json!({}))
            .as_str()
            .unwrap_or("unavailable")
            .to_owned();
        s.status = Some((Instant::now(), status.clone()));
        status
    })
}

/// Whether the tab's page can be asked about now (canAskPage, with a web page in front).
pub fn can_ask(b: &Browser, tab_id: &str) -> bool {
    crate::platform::capabilities::CURRENT.on_device_model
        && !crate::kill_switches::off("askPage")
        && b.tabs.get(tab_id).is_some_and(|t| {
            let internal = bay_state::model::internal_page_of(t.destination()).is_some();
            ask_page::can_ask(&t.url, internal, &model_status())
        })
}

/// The askPage command: opens the card on the window's page, its field taking the keyboard.
pub fn open(b: &Browser, window_id: &str) {
    let Some(tab) = b.active_tab_id(window_id, None) else {
        return;
    };
    if !can_ask(b, &tab) {
        return;
    }
    STATE.with_borrow_mut(|s| {
        s.asks.entry(tab.clone()).or_default().open = true;
        s.focus.push((window_id.to_owned(), tab));
    });
}

pub fn is_open(tab_id: &str) -> bool {
    STATE.with_borrow(|s| s.asks.get(tab_id).is_some_and(|a| a.open))
}

/// The window looked at the store: a card just opened in it gets its field, with its question, and the keyboard.
pub fn follow(view: &BrowserWindow, window: &mut Window, cx: &mut Context<BrowserWindow>) {
    let window_id = view.id.clone();
    let opened = STATE.with_borrow_mut(|s| {
        let at = s.focus.iter().position(|(w, _)| *w == window_id)?;
        Some(s.focus.remove(at).1)
    });
    let Some(tab) = opened else {
        return;
    };
    let field = field(&tab, cx);
    window.focus(&field.focus_handle(cx), cx);
}

fn field(tab_id: &str, cx: &mut Context<BrowserWindow>) -> Entity<TextInput> {
    if let Some(field) = STATE.with_borrow(|s| s.fields.get(tab_id).cloned()) {
        return field;
    }
    let question = STATE.with_borrow(|s| {
        s.asks
            .get(tab_id)
            .map(|a| a.question.clone())
            .unwrap_or_default()
    });
    let field = cx.new(|cx| {
        let mut field = TextInput::new(PLACEHOLDER, cx);
        field.set_text(question, cx);
        field.move_to_end(cx);
        field
    });
    STATE.with_borrow_mut(|s| s.fields.insert(tab_id.to_owned(), field.clone()));
    field
}

/// Closes the tab's card, and the page takes the keyboard back.
fn close(shell: &Entity<Shell>, tab_id: &str, window: &mut Window, cx: &mut App) {
    STATE.with_borrow_mut(|s| s.close(tab_id));
    if let Some(live) = shell.read(cx).live(tab_id) {
        let native = live.native.clone();
        window.focus(&native.focus_handle(cx), cx);
    }
    cx.refresh_windows();
}

/// Asks the model about the tab's page; the answer lands in the tab's card unless the question changed meanwhile.
fn ask(shell: Entity<Shell>, tab_id: &str, question: &str, cx: &mut App) {
    let Some(document) = shell.read(cx).live(tab_id).map(|l| l.document_stamp()) else {
        return;
    };
    let Some((asked, request)) = STATE.with_borrow_mut(|s| {
        let asked = s.asks.get_mut(tab_id)?.ask(question, document)?;
        s.next += 1;
        s.pending.insert(tab_id.to_owned(), s.next);
        Some((asked, s.next))
    }) else {
        return;
    };
    let (title, url) = match shell.read(cx).store.tabs.get(tab_id) {
        Some(t) => (
            t.custom_title
                .clone()
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| t.title.clone()),
            t.url.clone(),
        ),
        None => return,
    };
    cx.refresh_windows();
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    shell
        .read(cx)
        .evaluate_in(tab_id, ask_page::READ_TEXT, move |answer| {
            let _ = tx.send(answer);
        });
    let tab = tab_id.to_owned();
    cx.spawn(async move |cx: &mut AsyncApp| {
        // A page that never answers is asked about from its title and address alone.
        let timer = Box::pin(cx.background_executor().timer(READ_FOR));
        let read = match futures::future::select(rx, timer).await {
            futures::future::Either::Left((answer, _)) => answer.ok().flatten(),
            futures::future::Either::Right(_) => None,
        };
        let current = |cx: &App| {
            shell
                .read(cx)
                .live(&tab)
                .is_some_and(|l| l.document_stamp() == document)
                && STATE.with_borrow(|s| s.pending.get(&tab) == Some(&request))
        };
        if !cx.update(|cx| current(cx)) {
            return;
        }
        let text = ask_page::page_text(read.as_deref());
        let args = json!({ "title": title, "url": url, "text": text, "question": asked });
        let answer = services::answer(Verb::AskPageAsk, args).await;
        let answer = answer.as_str().map(str::to_owned);
        cx.update(|cx| {
            if !current(cx) {
                return;
            }
            STATE.with_borrow_mut(|s| {
                s.pending.remove(&tab);
                if let Some(a) = s.asks.get_mut(&tab) {
                    a.answered(&asked, document, answer);
                }
            });
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The card over the tab's page, when it's open.
pub fn card(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    if !is_open(tab_id) {
        return None;
    }
    let state = STATE
        .with_borrow(|s| s.asks.get(tab_id).cloned())
        .unwrap_or_default();
    let look = solid_look(SurfaceRole::Popover, theme);
    let r = &look.roles;
    let field = field(tab_id, cx);
    style_field(&field, r, cx);
    let shell = view.shell.clone();
    let (submit_shell, submit_tab, submit_field) =
        (shell.clone(), tab_id.to_owned(), field.clone());
    let (close_shell, close_tab) = (shell.clone(), tab_id.to_owned());
    let (button_shell, button_tab) = (shell, tab_id.to_owned());
    let foot = match state.body() {
        Some((words, answer)) => {
            let ink = if answer { r.text } else { r.text_second };
            text(TextRole::Body, ink, words.to_owned())
                .id("ask-body")
                .max_h(px(260.))
                .overflow_y_scroll()
                .into_any_element()
        }
        None => text(TextRole::Support, r.text_second, FOOTER).into_any_element(),
    };
    let done = IconButton::new("ask-close", "xmark", "Done (Esc)", r)
        .size(IconButtonSize::Small)
        .on_click(move |_, window, cx| close(&button_shell, &button_tab, window, cx));
    let margin = bay_runtime::find_bar::MARGIN;
    let card = Popover::new(
        "ask-page",
        "Ask About This Page",
        &look,
        Side::Right(margin),
        margin,
    )
    .width(380.)
    .child(
        div()
            .p(px(space::ROW))
            .flex()
            .flex_col()
            .gap(px(space::SMALL))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(
                        Icon::new("sparkles")
                            .size(TextRole::Body.size())
                            .color(ink(r.icon)),
                    )
                    .child(div().flex_1().min_w_0().child(field))
                    .child(done),
            )
            .child(foot),
    );
    Some(
        div()
            .absolute()
            .inset_0()
            .key_context("AskPage")
            .on_action(move |_: &AskSubmit, _, cx| {
                let question = submit_field.read(cx).text().to_owned();
                ask(submit_shell.clone(), &submit_tab, &question, cx);
            })
            .on_action(move |_: &AskClose, window, cx| close(&close_shell, &close_tab, window, cx))
            .child(card)
            .into_any_element(),
    )
}

/// The harness's ask commands: `{"app": "ask", "do": "open" | "ask" | "close", "window": id, "question": …}`.
#[cfg(feature = "harness")]
pub fn dev(command: &serde_json::Value, shell: &Entity<Shell>, cx: &mut App) {
    let text = |k: &str| {
        command
            .get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let window = text("window");
    let Some(tab) = shell.read(cx).store.active_tab_id(&window, None) else {
        return;
    };
    match text("do").as_str() {
        "fixture" if std::env::var_os("BAY_BACKGROUND").is_some() => {
            let data = &command["state"];
            STATE.with_borrow_mut(|s| {
                s.close(&tab);
                s.asks.insert(
                    tab.clone(),
                    AskState {
                        open: true,
                        document: None,
                        question: data["question"].as_str().unwrap_or_default().to_owned(),
                        answer: data["answer"].as_str().map(str::to_owned),
                        asking: data["asking"] == true,
                        failed: data["failed"] == true,
                    },
                );
                s.focus.push((window, tab));
            });
            cx.refresh_windows();
        }
        "open" => {
            open(&shell.read(cx).store, &window);
            crate::app::update_store(shell, cx, |_| {});
        }
        "ask" => ask(shell.clone(), &tab, &text("question"), cx),
        "close" => {
            STATE.with_borrow_mut(|s| s.close(&tab));
            cx.refresh_windows();
        }
        _ => {}
    }
}

/// What the harness reads: each open card's state.
#[cfg(feature = "harness")]
pub fn describe() -> serde_json::Value {
    STATE.with_borrow(|s| {
        let asks: serde_json::Map<String, serde_json::Value> = s
            .asks
            .iter()
            .filter(|(_, a)| a.open)
            .map(|(tab, a)| {
                (
                    tab.clone(),
                    json!({
                        "question": a.question,
                        "asking": a.asking,
                        "failed": a.failed,
                        "answer": a.answer,
                        "status": s.status.as_ref().map(|(_, st)| st.clone()),
                    }),
                )
            })
            .collect();
        serde_json::Value::Object(asks)
    })
}
