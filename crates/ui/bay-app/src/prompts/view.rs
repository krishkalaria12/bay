//! What a page's prompts look like: a question under the address, one at a time, whoever asks it — the page (a
//! permission, another app, a device, pop-ups) or Chrome (passwords, addresses, cards).

use bay_runtime::prompts::permission::describe;
use bay_runtime::prompts::{
    AutofillAnswer, AutofillPrompt, ChooserBody, ChooserState, DeviceOption, ExternalAppState,
    PasswordState, PermissionRequest, PermissionResult, PopupsState, PromptKind,
    chooser::option_detail, forms::PromptLines,
};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, Checkbox, MenuRow, Popover, Question, Side, Spinner,
    SurfaceLook, SurfaceRole, icon_tile, ink, separator, solid_look, text, typed, well,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Role, SharedString, Window, div, img, prelude::*, px,
};

use super::PromptState;
use crate::card::ToolbarGeometry;
use crate::window::BrowserWindow;

/// Every prompt's width, and the room it keeps from its pane's edges.
const WIDTH: f32 = 360.;
const MARGIN: f32 = space::SMALL;
/// The tallest a list in a prompt gets before it scrolls.
const LIST_HEIGHT: f32 = 200.;

/// The tab's prompt over its page, in a pane `width` wide.
pub fn overlay(
    theme: &Theme,
    tab_id: &str,
    geometry: &ToolbarGeometry,
    width: f32,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let state = cx.try_global::<PromptState>()?;
    let prompts = &state.prompts;
    let look = &solid_look(SurfaceRole::Popover, theme);
    let kind = prompts.showing(tab_id)?;
    let (key, body) = match kind {
        PromptKind::Popups => (
            format!("popups:{tab_id}"),
            popups(look, tab_id, prompts.popups.get(tab_id)?),
        ),
        PromptKind::Chooser => {
            let state = prompts.choosers.get(tab_id)?;
            (
                format!("chooser:{}", state.chooser.id),
                device_chooser(look, tab_id, state),
            )
        }
        PromptKind::Permission => {
            let request = prompts.permissions.showing(tab_id)?;
            (
                format!("permission:{}", request.id),
                permission(look, tab_id, request),
            )
        }
        PromptKind::ExternalApp => {
            let state = prompts.external.get(tab_id)?.clone();
            let icon = super::icon(&state.request, cx);
            (
                format!("external:{}", state.request.id),
                external_app(look, tab_id, &state, icon),
            )
        }
        PromptKind::Password => {
            let state = prompts.passwords.get(tab_id)?;
            let prompt = &state.prompt;
            (
                format!(
                    "password:{}|{}|{}",
                    prompt.origin, prompt.username, prompt.state
                ),
                password(look, tab_id, state),
            )
        }
        PromptKind::Autofill => {
            let prompt = prompts.autofill.get(tab_id)?;
            (
                format!("autofill:{}", prompt.id),
                autofill(look, tab_id, prompt),
            )
        }
    };
    let tab = tab_id.to_owned();
    let close = move |cx: &mut App| super::dismiss(&tab, kind, cx);
    Some(under_address(
        look,
        key,
        geometry.url_left,
        width,
        close,
        body,
    ))
}

/// A prompt's frame, under the address in a pane `width` wide; `key` names what it asks, so another one opens afresh.
/// `close` is what its corner's button does, which Esc does too.
pub fn under_address(
    look: &SurfaceLook,
    key: String,
    address_left: f32,
    width: f32,
    close: impl Fn(&mut App) + 'static,
    body: impl IntoElement,
) -> AnyElement {
    let prompt_width = WIDTH.min(width - 2. * MARGIN);
    let left = address_left.min(width - prompt_width - MARGIN).max(MARGIN);
    let key = SharedString::from(key);
    Popover::new(key, "Site prompt", look, Side::Left(left), space::TIGHT)
        .width(prompt_width)
        .on_escape(move |_, cx| close(cx))
        .child(body)
        .into_any_element()
}

/// One of a prompt's answers.
pub fn answer(
    id: impl Into<gpui::ElementId>,
    title: impl Into<SharedString>,
    look: &SurfaceLook,
    press: impl Fn(&mut App) + 'static,
) -> Button {
    Button::new(id, title, &look.roles).on_click(clicked(press))
}

/// The answer a prompt is for.
pub fn main_answer(
    id: impl Into<gpui::ElementId>,
    title: impl Into<SharedString>,
    look: &SurfaceLook,
    press: impl Fn(&mut App) + 'static,
) -> Button {
    answer(id, title, look, press).kind(ButtonKind::Main)
}

pub fn clicked(press: impl Fn(&mut App) + 'static) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |_, _, cx| {
        cx.stop_propagation();
        press(cx);
    }
}

/// Puts the tab's prompt away without an answer.
fn closes(tab_id: &str, kind: PromptKind) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let tab = tab_id.to_owned();
    clicked(move |cx| super::dismiss(&tab, kind, cx))
}

/// A prompt's list, which scrolls when it's long.
fn list(id: &'static str, rows: impl IntoIterator<Item = AnyElement>) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .max_h(px(LIST_HEIGHT))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(rows)
}

fn tick(roles: &Roles) -> Icon {
    Icon::new("checkmark")
        .size(TextRole::Badge.size())
        .weight(600)
        .color(ink(roles.accent))
}

fn permission(look: &SurfaceLook, tab_id: &str, request: &PermissionRequest) -> AnyElement {
    let description = describe(request);
    let send = |result: PermissionResult| {
        let (tab, id) = (tab_id.to_owned(), request.id.clone());
        move |cx: &mut App| super::answer_permission(&tab, &id, result, cx)
    };
    let mut question = Question::new(description.question, look)
        .message("You can change this in Site Controls.")
        .answer(answer(
            "permission-deny",
            "Don’t Allow",
            look,
            send(PermissionResult::Deny),
        ))
        .answer(main_answer(
            "permission-allow",
            "Allow",
            look,
            send(PermissionResult::Accept),
        ))
        .on_close(closes(tab_id, PromptKind::Permission));
    for icon in description.icons {
        question = question.icon(icon_tile(&look.roles, icon));
    }
    question.into_any_element()
}

fn password(look: &SurfaceLook, tab_id: &str, state: &PasswordState) -> AnyElement {
    let r = &look.roles;
    let prompt = &state.prompt;
    let choices = prompt.choices();
    let detail = if choices.is_empty() {
        let dots = prompt.dots();
        well(r)
            .px(px(space::ROW))
            .py(px(space::SMALL))
            .gap(px(space::HAIR))
            .child(text(TextRole::Label, r.text, state.shown_username()).truncate())
            .when(!dots.is_empty(), |d| {
                d.child(text(TextRole::Support, r.text_second, dots).truncate())
            })
    } else {
        let rows = choices.iter().enumerate().map(|(index, name)| {
            let (tab, choice) = (tab_id.to_owned(), name.clone());
            let chosen = name == state.username();
            let title = if name.is_empty() {
                "No username"
            } else {
                name.as_str()
            };
            MenuRow::new(("username", index), title.to_owned(), r)
                .role(Role::RadioButton)
                .selected(chosen)
                .when(chosen, |row| row.control(tick(r)))
                .on_click(clicked(move |cx| super::choose_username(&tab, &choice, cx)))
                .into_any_element()
        });
        well(r)
            .p(px(space::TIGHT))
            .child(list("password-usernames", rows))
    };
    let send = |answer| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_password(&tab, answer, cx)
    };
    let answers = prompt.buttons();
    let last = answers.len() - 1;
    let question = Question::new(prompt.title(), look)
        .icon(icon_tile(r, "key.fill"))
        .message(prompt.message())
        .detail(detail)
        .on_close(closes(tab_id, PromptKind::Password));
    answers
        .into_iter()
        .enumerate()
        .fold(question, |question, (index, (title, value))| {
            let id = ("password-answer", index);
            question.answer(if index == last {
                main_answer(id, title, look, send(value))
            } else {
                answer(id, title, look, send(value))
            })
        })
        .into_any_element()
}

fn autofill(look: &SurfaceLook, tab_id: &str, prompt: &AutofillPrompt) -> AnyElement {
    let r = &look.roles;
    let send = |answer: AutofillAnswer| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_autofill(&tab, answer, cx)
    };
    let sections = prompt.sections();
    let detail = well(r)
        .px(px(space::ROW))
        .py(px(space::SMALL))
        .gap(px(space::SMALL))
        .children(sections.iter().map(|section| lines(r, section)));
    let mut question = Question::new(prompt.title.clone(), look)
        .icon(icon_tile(r, prompt.icon()))
        .message(prompt.message.clone())
        .detail(detail);
    if !prompt.footer.is_empty() {
        question = question.detail(text(
            TextRole::Support,
            r.text_second,
            prompt.footer.clone(),
        ));
    }
    question
        .answer(answer(
            "autofill-decline",
            prompt.decline.clone(),
            look,
            send(AutofillAnswer::Decline),
        ))
        .answer(main_answer(
            "autofill-accept",
            prompt.accept.clone(),
            look,
            send(AutofillAnswer::Accept),
        ))
        .on_close(closes(tab_id, PromptKind::Autofill))
        .into_any_element()
}

/// A part of what's saved: its first line stands out, or all of a labelled one.
fn lines(r: &Roles, section: &PromptLines) -> Div {
    let labelled = section.label.is_some();
    let label = section
        .label
        .clone()
        .map(|label| text(TextRole::Badge, r.text_second, label));
    let lines = section.lines.iter().enumerate().map(|(index, line)| {
        let (role, color) = if labelled {
            (TextRole::Support, r.text)
        } else if index == 0 {
            (TextRole::Label, r.text)
        } else {
            (TextRole::Support, r.text_second)
        };
        text(role, color, line.clone()).line_clamp(2)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(space::HAIR))
        .children(label)
        .children(lines)
}

fn external_app(
    look: &SurfaceLook,
    tab_id: &str,
    state: &ExternalAppState,
    icon: Option<std::sync::Arc<gpui::Image>>,
) -> AnyElement {
    let r = &look.roles;
    let request = &state.request;
    let send = |open: bool| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_external_app(&tab, open, cx)
    };
    let icon = match icon {
        Some(image) => img(image).size(px(space::WIDE)).into_any_element(),
        None => {
            let symbol = if request.app.is_some() {
                "app"
            } else {
                "questionmark.app.dashed"
            };
            icon_tile(r, symbol).into_any_element()
        }
    };
    let mut question = Question::new(request.title.clone(), look)
        .icon(icon)
        .message(request.message.clone().unwrap_or_default())
        .on_close(closes(tab_id, PromptKind::ExternalApp));
    if let Some(label) = &request.remember {
        let tab = tab_id.to_owned();
        question = question.detail(
            Checkbox::new("external-always", label.clone(), state.always, r)
                .on_click(clicked(move |cx| super::toggle_external_always(&tab, cx))),
        );
    }
    if request.app.is_some() {
        question
            .answer(answer("external-cancel", "Cancel", look, send(false)))
            .answer(main_answer("external-open", "Open", look, send(true)))
    } else {
        question.answer(answer("external-close", "Close", look, send(false)))
    }
    .into_any_element()
}

/// Whether the site may open pop-ups, over the ones it was stopped from opening.
fn popups(look: &SurfaceLook, tab_id: &str, state: &PopupsState) -> AnyElement {
    let r = &look.roles;
    let site = state.site();
    let send = |choice: &'static str| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_popups(&tab, choice, cx)
    };
    let (shown, more) = state.rows();
    let rows = shown.iter().enumerate().map(|(index, popup)| {
        let (tab, id) = (tab_id.to_owned(), popup.id.clone());
        MenuRow::new(("popup", index), popup.title(), r)
            .role(Role::Button)
            .icon("arrow.up.forward.app")
            .on_click(clicked(move |cx| super::open_popup(&tab, &id, cx)))
    });
    let question = Question::new(format!("Always allow pop-ups from {site}?"), look)
        .icon(icon_tile(r, "macwindow.badge.plus"))
        .message("You can also open one of the pop-ups Bay blocked, below.")
        .answer(answer("popups-deny", "Always Deny", look, send("deny")))
        .answer(answer("popups-once", "Only Once", look, send("once")))
        .answer(main_answer(
            "popups-always",
            "Always Allow",
            look,
            send("always"),
        ))
        .on_close(closes(tab_id, PromptKind::Popups));
    div()
        .child(question)
        .child(rows_under(r).children(rows).when(more > 0, |d| {
            d.child(
                text(TextRole::Support, r.text_second, format!("and {more} more"))
                    .px(px(space::SMALL))
                    .py(px(space::TIGHT)),
            )
        }))
        .into_any_element()
}

/// The rows a prompt offers under its answers.
pub fn rows_under(r: &Roles) -> Div {
    div()
        .px(px(space::SMALL))
        .pb(px(space::SMALL))
        .flex()
        .flex_col()
        .child(separator(r))
}

// MARK: Device chooser

fn device_chooser(look: &SurfaceLook, tab_id: &str, state: &ChooserState) -> AnyElement {
    let r = &look.roles;
    let act = |action: &'static str| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::chooser_action(&tab, action, cx)
    };
    let link = |id: &'static str, title: &'static str, action: &'static str| {
        Button::new(id, title, r)
            .size(ButtonSize::Small)
            .on_click(clicked(act(action)))
    };
    let connect_tab = tab_id.to_owned();
    let mut question = Question::new(state.chooser.title.clone(), look)
        .icon(icon_tile(r, state.icon()))
        .answer(answer(
            "chooser-cancel",
            state.cancel_label().to_owned(),
            look,
            act("cancel"),
        ))
        .answer(
            main_answer(
                "chooser-connect",
                state.ok_label().to_owned(),
                look,
                move |cx| super::choose_device(&connect_tab, None, cx),
            )
            .disabled(!state.can_connect()),
        )
        .on_close(closes(tab_id, PromptKind::Chooser));
    match state.body() {
        ChooserBody::Unauthorized => {
            question = question
                .message("Bay needs access to Bluetooth to find devices.")
                .detail(div().flex().child(link(
                    "chooser-settings",
                    "Open Bluetooth Settings",
                    "settings",
                )));
        }
        ChooserBody::AdapterOff => {
            question = question.message("Bluetooth is turned off. Turn it on to find devices.");
        }
        ChooserBody::Scanning => {}
        ChooserBody::Options => {
            if !state.chooser.options.is_empty() {
                question = question.detail(devices(r, tab_id, state));
            }
            question = question.detail(device_status(
                r,
                state,
                link("chooser-refresh", "Scan Again", "refresh"),
            ));
        }
    }
    question.into_any_element()
}

fn devices(r: &Roles, tab_id: &str, state: &ChooserState) -> Div {
    let chooser = &state.chooser;
    let rows = chooser.options.iter().enumerate().map(|(index, option)| {
        let tab = tab_id.to_owned();
        let chosen = state.selected == Some(index);
        let mut row = MenuRow::new(("device", index), option.name.clone(), r)
            .role(Role::ListBoxOption)
            .selected(chosen)
            .when(chosen, |row| row.control(tick(r)))
            // A click picks it, a double click connects it.
            .on_click(move |event, _, cx| {
                cx.stop_propagation();
                if event.click_count() > 1 {
                    super::choose_device(&tab, Some(index), cx);
                } else {
                    super::select_device(&tab, index, cx);
                }
            });
        if chooser.show_signal && option.signal >= 0 {
            row = row.lead(signal(r, option));
        }
        if let Some(detail) = option_detail(option) {
            row = row.detail(detail);
        }
        row.into_any_element()
    });
    well(r)
        .p(px(space::TIGHT))
        .child(list("chooser-options", rows))
}

/// How strong a device's signal is, as four bars.
fn signal(r: &Roles, option: &DeviceOption) -> Div {
    div()
        .w(px(space::BLOCK))
        .h(px(space::ROW))
        .flex()
        .items_end()
        .justify_center()
        .gap(px(1.))
        .children((0..4).map(|bar: i32| {
            div()
                .w(px(space::HAIR))
                .h(px((bar + 1) as f32 * (space::ROW / 4.)))
                .rounded(px(1.))
                .bg(ink(if bar < option.signal { r.icon } else { r.track }))
        }))
}

/// The line under the devices: still looking, or what was found and Scan Again.
fn device_status(r: &Roles, state: &ChooserState, scan_again: Button) -> Div {
    let chooser = &state.chooser;
    let note = |words: &str| {
        typed(div(), TextRole::Support)
            .flex_1()
            .min_w_0()
            .text_color(ink(r.text_second))
            .child(SharedString::from(words.to_owned()))
    };
    let line = div()
        .min_h(px(ButtonSize::Small.height()))
        .flex()
        .items_center()
        .gap(px(space::SMALL));
    if chooser.refreshing {
        return line
            .child(Spinner::new(r.icon))
            .child(note(&chooser.scanning_text));
    }
    line.when(chooser.options.is_empty(), |d| {
        d.child(note(&chooser.no_options_text))
    })
    .when(chooser.can_refresh, |d| d.child(scan_again))
}

/// Every kind of prompt with something made up in it, for `bay://design`.
#[cfg(debug_assertions)]
pub fn samples(look: &SurfaceLook) -> Vec<(&'static str, AnyElement)> {
    use bay_runtime::prompts::{forms::parse_autofill_event, read};
    use serde_json::json;
    let mut prompts = bay_runtime::prompts::PagePrompts::default();
    const TAB: &str = "design";
    prompts.external_app(
        TAB,
        read(&json!({
            "id": "dev-design", "app": "Codex", "title": "Open “Codex”?",
            "message": "example.com wants to open this app.",
            "remember": "Always allow example.com to open links of this type",
        })),
    );
    prompts.password_prompt(
        TAB,
        read(&json!({
            "state": "save", "origin": "https://example.com", "username": "sam@example.com", "password_length": 12,
        })),
    );
    let (offer, id) = parse_autofill_event(&json!({
        "id": -1, "kind": "address", "open": true, "title": "Save address?",
        "message": "Bay fills it in on other sites.", "accept": "Save", "decline": "No Thanks",
        "lines": ["Sam Doe", "1 Market Street, San Francisco"],
    }));
    prompts.autofill_prompt(TAB, offer, id);
    prompts.popup_blocked(
        TAB,
        read(
            &json!({"id": "dev-design", "url": "https://ads.example.com/one", "origin": "https://example.com"}),
        ),
    );
    prompts.choosers.event(
        Some(TAB),
        read(&json!({
            "id": -1, "open": true, "title": "example.com wants to connect", "showSignal": true,
            "canRefresh": true, "options": [{"name": "Heart Monitor", "signal": 3}, {"name": "Keyboard", "signal": 1, "paired": true}],
        })),
    );
    let request: PermissionRequest = read(
        &json!({"id": "dev-design", "origin": "https://example.com", "permissions": ["camera", "microphone"]}),
    );
    let mut samples = vec![("Permission", permission(look, TAB, &request))];
    if let Some(state) = prompts.external.get(TAB) {
        samples.push(("Another app", external_app(look, TAB, state, None)));
    }
    if let Some(state) = prompts.passwords.get(TAB) {
        samples.push(("Password", password(look, TAB, state)));
    }
    if let Some(prompt) = prompts.autofill.get(TAB) {
        samples.push(("Address", autofill(look, TAB, prompt)));
    }
    if let Some(state) = prompts.popups.get(TAB) {
        samples.push(("Pop-ups", popups(look, TAB, state)));
    }
    if let Some(state) = prompts.choosers.get(TAB) {
        samples.push(("Device", device_chooser(look, TAB, state)));
    }
    samples
}
