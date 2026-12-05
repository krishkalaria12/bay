//! What a page's prompts look like, over the top of its pane (components/site/PermissionPrompts.tsx, DeviceChooser.tsx,
//! toolbar/buttons.tsx Popover): a small popover under the address for what the page asks (permissions, another app,
//! devices), and under the toolbar's end for what Chrome offers (passwords, addresses, cards) and blocked pop-ups.

use std::time::Duration;

use bay_runtime::prompts::permission::describe;
use bay_runtime::prompts::{
    AutofillAnswer, AutofillPrompt, ChooserBody, ChooserState, DeviceOption, ExternalAppState,
    PasswordState, PermissionRequest, PermissionResult, PopupsState, chooser::option_detail,
    forms::PromptLines,
};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color, tooltip};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, ElementId, FontWeight, Role,
    SharedString, Stateful, Window, div, img, prelude::*, px,
};

use super::PromptState;
use crate::card::ToolbarGeometry;
use crate::window::BrowserWindow;

/// What the sidebar's button takes at the toolbar's end (window/constants.ts SIDEBAR_BUTTON_END_ROOM).
const SIDEBAR_BUTTON_END_ROOM: f32 = 32.;

/// Where a popover hangs: from the pane's left or right.
#[derive(Clone, Copy)]
pub enum Side {
    Left(f32),
    Right(f32),
}

/// The tab's prompts over its page, in a pane `width` wide.
pub fn overlays(
    theme: &Theme,
    tab_id: &str,
    geometry: &ToolbarGeometry,
    width: f32,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let Some(state) = cx
        .try_global::<PromptState>()
        .filter(|s| s.prompts.has_any(tab_id))
    else {
        return Vec::new();
    };
    let prompts = &state.prompts;
    let permission = prompts.permissions.showing(tab_id).cloned();
    let password = prompts.passwords.get(tab_id).cloned();
    let autofill = prompts.autofill.get(tab_id).cloned();
    let external = prompts.external.get(tab_id).cloned();
    let popups = prompts.popups.get(tab_id).filter(|p| p.open).cloned();
    let chooser = prompts.choosers.get(tab_id).cloned();
    let chooser_focus = state.chooser_focus.clone();

    let under_address =
        |popover: f32| Side::Left(geometry.url_left.min(width - popover - 8.).max(8.));
    let toolbar_end = Side::Right(if geometry.sidebar_button_end {
        8. + SIDEBAR_BUTTON_END_ROOM
    } else {
        8.
    });
    let popups_side = if geometry.toolbar {
        toolbar_end
    } else {
        Side::Left(geometry.url_left)
    };

    let mut shown = Vec::new();
    if let Some(request) = permission {
        shown.push(permission_prompt(
            theme,
            tab_id,
            &request,
            under_address(300.),
        ));
    }
    if let Some(state) = password {
        shown.push(password_prompt(theme, tab_id, &state, toolbar_end));
    }
    if let Some(prompt) = autofill {
        shown.push(autofill_prompt(theme, tab_id, &prompt, toolbar_end));
    }
    if let Some(state) = external {
        let icon = super::icon(&state.request, cx);
        shown.push(external_prompt(
            theme,
            tab_id,
            &state,
            icon,
            under_address(340.),
        ));
    }
    if let Some(state) = popups {
        shown.push(popups_prompt(theme, tab_id, &state, popups_side));
    }
    if let Some(state) = chooser {
        let mut chooser = device_chooser(theme, tab_id, &state);
        if let Some(focus) = chooser_focus {
            chooser = chooser.track_focus(&focus);
        }
        shown.push(popover(
            theme,
            format!("chooser:{}", state.chooser.id),
            340.,
            under_address(340.),
            4.,
            chooser,
        ));
    }
    shown
}

// MARK: Parts (toolbar/buttons.tsx)

fn shade(theme: &Theme, dark: f32, light: f32) -> gpui::Hsla {
    if theme.dark {
        gpui::hsla(0., 0., 1., dark)
    } else {
        gpui::hsla(0., 0., 0., light)
    }
}

/// A popover's surface, growing in from its corner as it appears (Popover); `key` names what it shows.
pub fn popover(
    theme: &Theme,
    key: String,
    width: f32,
    side: Side,
    top: f32,
    body: impl IntoElement,
) -> AnyElement {
    let key = SharedString::from(key);
    gpui::visual_effect(gpui::VisualEffectMaterial::Menu)
        .blending(gpui::VisualEffectBlending::WithinWindow)
        .state(gpui::VisualEffectState::Active)
        .id(ElementId::from(key.clone()))
        .absolute()
        .w(px(width))
        .line_height(gpui::relative(1.2))
        .map(|p| match side {
            Side::Left(x) => p.left(px(x)),
            Side::Right(x) => p.right(px(x)),
        })
        .rounded(px(12.))
        .border(px(0.5))
        .border_color(shade(theme, 0.14, 0.12))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.45 } else { 0.16 }),
            offset: gpui::point(px(0.), px(8.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .role(Role::Dialog)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(12.))
                .bg(color(if theme.dark {
                    "rgba(38,36,37,0.72)"
                } else {
                    "rgba(252,251,252,0.7)"
                }))
                .pointer_events_none(),
        )
        .child(body)
        .with_animation(
            SharedString::from(format!("in:{key}")),
            Animation::new(Duration::from_millis(170)).with_easing(|t| 1. - (1. - t).powi(3)),
            move |p, t| {
                p.opacity(t)
                    .scale(0.94 + 0.06 * t)
                    .transform_origin(gpui::point(
                        if matches!(side, Side::Right(_)) {
                            1.
                        } else {
                            0.
                        },
                        0.,
                    ))
                    .top(px(top - 4. * (1. - t)))
            },
        )
        .into_any_element()
}

/// The rounded tile a prompt's icon sits in.
pub fn icon_tile(theme: &Theme, symbol: &str) -> Div {
    div()
        .size(px(30.))
        .flex_none()
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .bg(shade(theme, 0.1, 0.06))
        .child(
            div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(symbol).size(14.).color(color(&theme.icon))),
        )
}

/// A prompt's icons, title, message, detail and buttons (PromptBody).
pub fn prompt_body(
    theme: &Theme,
    icons: Vec<AnyElement>,
    title: &str,
    message: Option<&str>,
    detail: Option<AnyElement>,
    buttons: Vec<Stateful<Div>>,
) -> Div {
    let message = message.filter(|m| !m.is_empty()).map(|m| {
        div()
            .text_size(px(12.))
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(m.to_owned()))
    });
    div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(div().flex().gap(px(6.)).children(icons))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(title.to_owned())),
                )
                .children(message),
        )
        .children(detail)
        .child(
            div()
                .mt(px(2.))
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(8.))
                .children(buttons),
        )
}

/// A prompt's button (PromptButton): what it does runs on a click.
pub fn prompt_button(
    theme: &Theme,
    id: impl Into<ElementId>,
    title: &str,
    primary: bool,
    press: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    let (rest, hover, pressed, ink) = match (primary, theme.dark) {
        (true, true) => (
            color(&theme.go_button).into(),
            color("#E6D8E2").into(),
            color("#C9B8C5").into(),
            &theme.go_button_text,
        ),
        (true, false) => (
            color(&theme.go_button).into(),
            color("#1B2640").into(),
            color("#26314A").into(),
            &theme.go_button_text,
        ),
        (false, _) => (
            shade(theme, 0.1, 0.06),
            shade(theme, 0.14, 0.09),
            shade(theme, 0.18, 0.12),
            &theme.text_primary,
        ),
    };
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .bg(rest)
        .hover(move |b| b.bg(hover))
        .active(move |b| b.bg(pressed))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(ink))
        .role(Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .child(SharedString::from(title.to_owned()))
        .on_click(move |_, _, cx| press(cx))
}

/// The ✕ at a prompt's top right.
fn close_button(theme: &Theme, press: impl Fn(&mut App) + 'static) -> Stateful<Div> {
    let hover = color(&theme.toolbar_hover);
    div()
        .id("prompt-close")
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .size(px(22.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |b| b.bg(hover))
        .role(Role::Button)
        .aria_label("Dismiss")
        .tooltip(tooltip("Dismiss"))
        .child(
            Icon::new("xmark")
                .size(9.)
                .weight(600)
                .color(color(&theme.text_secondary)),
        )
        .on_click(move |_, _, cx| press(cx))
}

/// The sunken block a prompt shows what it saves in.
fn well(theme: &Theme) -> Div {
    div()
        .rounded(px(8.))
        .flex()
        .flex_col()
        .bg(shade(theme, 0.06, 0.04))
}

fn one_line(text: &str) -> Div {
    div()
        .min_w_0()
        .truncate()
        .child(SharedString::from(text.to_owned()))
}

// MARK: Prompts

fn permission_prompt(
    theme: &Theme,
    tab_id: &str,
    request: &PermissionRequest,
    side: Side,
) -> AnyElement {
    let description = describe(request);
    let answer = |result: PermissionResult| {
        let (tab, id) = (tab_id.to_owned(), request.id.clone());
        move |cx: &mut App| super::answer_permission(&tab, &id, result, cx)
    };
    let icons = description
        .icons
        .iter()
        .map(|i| icon_tile(theme, i).into_any_element())
        .collect();
    let body = prompt_body(
        theme,
        icons,
        &description.question,
        Some("Click the lock to change this any time"),
        None,
        vec![
            prompt_button(
                theme,
                "permission-deny",
                "Don't Allow",
                false,
                answer(PermissionResult::Deny),
            ),
            prompt_button(
                theme,
                "permission-allow",
                "Allow",
                true,
                answer(PermissionResult::Accept),
            ),
        ],
    )
    .child(close_button(theme, answer(PermissionResult::Dismiss)));
    popover(
        theme,
        format!("permission:{}", request.id),
        300.,
        side,
        4.,
        body,
    )
}

fn password_prompt(theme: &Theme, tab_id: &str, state: &PasswordState, side: Side) -> AnyElement {
    let prompt = &state.prompt;
    let choices = prompt.choices();
    let detail = if choices.is_empty() {
        let dots = prompt.dots();
        well(theme)
            .px(px(10.))
            .py(px(8.))
            .gap(px(3.))
            .text_size(px(12.))
            .child(
                one_line(&state.shown_username())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color(&theme.text_primary)),
            )
            .when(!dots.is_empty(), |w| {
                w.child(one_line(&dots).text_color(color(&theme.text_secondary)))
            })
    } else {
        let rows = choices
            .iter()
            .enumerate()
            .map(|(i, name)| username_choice(theme, tab_id, i, name, name == state.username()));
        well(theme).py(px(3.)).children(rows)
    };
    let buttons = prompt.buttons();
    let last = buttons.len() - 1;
    let buttons = buttons
        .into_iter()
        .enumerate()
        .map(|(i, (title, answer))| {
            let tab = tab_id.to_owned();
            prompt_button(theme, ("password-answer", i), title, i == last, move |cx| {
                super::answer_password(&tab, answer, cx)
            })
        })
        .collect();
    let tab = tab_id.to_owned();
    let body = prompt_body(
        theme,
        vec![icon_tile(theme, "key.fill").into_any_element()],
        &prompt.title(),
        Some(&prompt.message()),
        Some(detail.into_any_element()),
        buttons,
    )
    .child(close_button(theme, move |cx| {
        super::answer_password(&tab, super::PasswordAnswer::Dismiss, cx)
    }));
    let key = format!(
        "password:{}|{}|{}",
        prompt.origin, prompt.username, prompt.state
    );
    popover(theme, key, prompt.width(), side, 4., body)
}

/// One of an update's usernames (UsernameChoice).
fn username_choice(
    theme: &Theme,
    tab_id: &str,
    index: usize,
    name: &str,
    selected: bool,
) -> Stateful<Div> {
    let (tab, choice) = (tab_id.to_owned(), name.to_owned());
    let hover = color(&theme.row_hover);
    let check = selected.then(|| {
        Icon::new("checkmark")
            .size(10.)
            .weight(600)
            .color(color(&theme.text_primary))
    });
    div()
        .id(("username", index))
        .h(px(28.))
        .mx(px(3.))
        .px(px(7.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .hover(move |r| r.bg(hover))
        .text_size(px(12.))
        .text_color(color(&theme.text_primary))
        .role(Role::RadioButton)
        .child(
            div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .children(check),
        )
        .child(one_line(if name.is_empty() { "No username" } else { name }).flex_1())
        .on_click(move |_, _, cx| super::choose_username(&tab, &choice, cx))
}

fn autofill_prompt(theme: &Theme, tab_id: &str, prompt: &AutofillPrompt, side: Side) -> AnyElement {
    let answer = |answer: AutofillAnswer| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_autofill(&tab, answer, cx)
    };
    let sections = prompt.sections();
    let detail = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            well(theme)
                .px(px(10.))
                .py(px(8.))
                .gap(px(8.))
                .children(sections.iter().map(|s| prompt_lines(theme, s))),
        )
        .when(!prompt.footer.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(11.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(prompt.footer.clone())),
            )
        });
    let body = prompt_body(
        theme,
        vec![icon_tile(theme, prompt.icon()).into_any_element()],
        &prompt.title,
        Some(&prompt.message),
        Some(detail.into_any_element()),
        vec![
            prompt_button(
                theme,
                "autofill-decline",
                &prompt.decline,
                false,
                answer(AutofillAnswer::Decline),
            ),
            prompt_button(
                theme,
                "autofill-accept",
                &prompt.accept,
                true,
                answer(AutofillAnswer::Accept),
            ),
        ],
    )
    .child(close_button(theme, answer(AutofillAnswer::Dismiss)));
    popover(
        theme,
        format!("autofill:{}", prompt.id),
        350.,
        side,
        4.,
        body,
    )
}

/// A block of the well (PromptLines): its first line stands out, or all of a labelled one.
fn prompt_lines(theme: &Theme, section: &PromptLines) -> Div {
    let labelled = section.label.is_some();
    let label = section.label.clone().map(|label| {
        div()
            .text_size(px(11.))
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(label))
    });
    let lines = section.lines.iter().enumerate().map(|(i, line)| {
        div()
            .text_size(px(12.))
            .line_clamp(2)
            .when(i == 0 && !labelled, |l| l.font_weight(FontWeight::MEDIUM))
            .text_color(color(if i == 0 || labelled {
                &theme.text_primary
            } else {
                &theme.text_secondary
            }))
            .child(SharedString::from(line.clone()))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .children(label)
        .children(lines)
}

fn external_prompt(
    theme: &Theme,
    tab_id: &str,
    state: &ExternalAppState,
    icon: Option<std::sync::Arc<gpui::Image>>,
    side: Side,
) -> AnyElement {
    let request = &state.request;
    let answer = |open: bool| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_external_app(&tab, open, cx)
    };
    let icon = match icon {
        Some(image) => img(image).size(px(32.)).m(px(-1.)).into_any_element(),
        None if request.app.is_some() => icon_tile(theme, "app").into_any_element(),
        None => icon_tile(theme, "questionmark.app.dashed").into_any_element(),
    };
    let always = request.remember.as_ref().map(|label| {
        let tab = tab_id.to_owned();
        div()
            .id("external-always")
            .flex()
            .items_start()
            .gap(px(7.))
            .role(Role::CheckBox)
            .aria_label(SharedString::from(label.clone()))
            .child(div().mt(px(1.)).child(checkbox(theme, state.always)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(label.clone())),
            )
            .on_click(move |_, _, cx| super::toggle_external_always(&tab, cx))
            .into_any_element()
    });
    let buttons = if request.app.is_some() {
        vec![
            prompt_button(theme, "external-cancel", "Cancel", false, answer(false)),
            prompt_button(theme, "external-open", "Open", true, answer(true)),
        ]
    } else {
        vec![prompt_button(
            theme,
            "external-ok",
            "OK",
            true,
            answer(false),
        )]
    };
    let body = prompt_body(
        theme,
        vec![icon],
        &request.title,
        request.message.as_deref(),
        always,
        buttons,
    )
    .child(close_button(theme, answer(false)));
    popover(
        theme,
        format!("external:{}", request.id),
        340.,
        side,
        4.,
        body,
    )
}

/// A form's check box (settings/controls.tsx Checkbox).
fn checkbox(theme: &Theme, on: bool) -> Div {
    let form = form_colors(theme.dark);
    div()
        .size(px(14.))
        .flex_none()
        .rounded(px(3.5))
        .flex()
        .items_center()
        .justify_center()
        .map(|b| {
            if on {
                b.bg(color(form.accent)).child(
                    Icon::new("checkmark")
                        .size(9.)
                        .weight(700)
                        .color(color("#FFFFFF")),
                )
            } else {
                b.bg(color(form.control))
                    .border_1()
                    .border_color(color(form.control_border))
            }
        })
}

/// "Always allow pop-ups from …?" and the pop-ups the page had blocked (BlockedPopupsPrompt). A click outside closes it.
fn popups_prompt(theme: &Theme, tab_id: &str, state: &PopupsState, side: Side) -> AnyElement {
    let site = state.site();
    let answer = |choice: &'static str| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::answer_popups(&tab, choice, cx)
    };
    let (rows, more) = state.rows();
    let rows = rows.iter().enumerate().map(|(i, popup)| {
        let (tab, id) = (tab_id.to_owned(), popup.id.clone());
        popover_row(
            theme,
            i,
            "arrow.up.forward.app",
            &popup.title(),
            move |cx| super::open_popup(&tab, &id, cx),
        )
    });
    let body = div()
        .pb(px(6.))
        .child(prompt_body(
            theme,
            vec![icon_tile(theme, "macwindow.badge.plus").into_any_element()],
            &format!("Always allow pop-ups from {site}?"),
            Some(&format!(
                "Allow {site} to always open pop-up windows, choose every time, or always deny pop-ups."
            )),
            None,
            vec![
                prompt_button(theme, "popups-deny", "Always Deny", false, answer("deny")),
                prompt_button(theme, "popups-once", "Only Once", false, answer("once")),
                prompt_button(theme, "popups-always", "Always Allow", true, answer("always")),
            ],
        ))
        .child(
            div()
                .h(px(0.5))
                .my(px(5.))
                .mx(px(13.))
                .bg(shade(theme, 0.12, 0.1)),
        )
        .children(rows)
        .when(more > 0, |b| {
            b.child(
                div()
                    .px(px(18.))
                    .pt(px(2.))
                    .text_size(px(11.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(format!("and {more} more"))),
            )
        });
    let tab = tab_id.to_owned();
    div()
        .id("popups-outside")
        .absolute()
        .inset_0()
        .occlude()
        .on_click(move |_, _, cx| super::close_popups(&tab, cx))
        .child(popover(
            theme,
            format!("popups:{tab_id}"),
            360.,
            side,
            2.,
            div()
                .id("popups-body")
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(body),
        ))
        .into_any_element()
}

/// A popover's row (PopoverRow).
pub fn popover_row(
    theme: &Theme,
    index: usize,
    symbol: &str,
    title: &str,
    press: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    let (hover, pressed) = (shade(theme, 0.07, 0.06), shade(theme, 0.12, 0.1));
    div()
        .id(("popover-row", index))
        .min_h(px(32.))
        .mx(px(5.))
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(9.))
        .hover(move |r| r.bg(hover))
        .active(move |r| r.bg(pressed))
        .role(Role::Button)
        .child(
            div()
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(symbol).size(13.).color(color(&theme.icon))),
        )
        .child(
            one_line(title)
                .flex_1()
                .text_size(px(13.))
                .text_color(color(&theme.text_primary)),
        )
        .on_click(move |_, _, cx| press(cx))
}

// MARK: Device chooser (DeviceChooser.tsx)

fn device_chooser(theme: &Theme, tab_id: &str, state: &ChooserState) -> Div {
    let chooser = &state.chooser;
    let can_connect = state.can_connect();
    let act = |action: &'static str| {
        let tab = tab_id.to_owned();
        move |cx: &mut App| super::chooser_action(&tab, action, cx)
    };
    let body: Vec<AnyElement> = match state.body() {
        ChooserBody::Unauthorized => vec![notice(
            theme,
            "lock",
            "Bay needs access to Bluetooth to find devices.",
            Some(text_link(
                theme,
                "chooser-settings",
                "Open Bluetooth Settings",
                act("settings"),
            )),
        )],
        ChooserBody::AdapterOff => vec![notice(
            theme,
            "antenna.radiowaves.left.and.right.slash",
            "Bluetooth is turned off. Turn it on to find devices.",
            None,
        )],
        ChooserBody::Scanning => Vec::new(),
        ChooserBody::Options => vec![
            device_options(theme, tab_id, state),
            device_status(theme, state, act("refresh")),
        ],
    };
    let (key_tab, connect_tab) = (tab_id.to_owned(), tab_id.to_owned());
    let connect = prompt_button(
        theme,
        "chooser-connect",
        state.ok_label(),
        true,
        move |cx| super::choose_device(&connect_tab, None, cx),
    )
    .when(!can_connect, |b| b.opacity(0.4));
    div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .on_key_down(
            move |event, _: &mut Window, cx| match event.keystroke.key.as_str() {
                "escape" => super::chooser_action(&key_tab, "cancel", cx),
                "enter" => super::choose_device(&key_tab, None, cx),
                _ => {}
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(9.))
                .child(icon_tile(theme, state.icon()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(chooser.title.clone())),
                ),
        )
        .children(body)
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(prompt_button(
                    theme,
                    "chooser-cancel",
                    state.cancel_label(),
                    false,
                    act("cancel"),
                ))
                .child(connect),
        )
}

fn device_options(theme: &Theme, tab_id: &str, state: &ChooserState) -> AnyElement {
    let rows = state.chooser.options.iter().enumerate().map(|(i, option)| {
        device_row(
            theme,
            tab_id,
            i,
            option,
            state.chooser.show_signal,
            state.selected == Some(i),
        )
    });
    div()
        .id("chooser-options")
        .max_h(px(200.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.))
        .children(rows)
        .into_any_element()
}

/// The line under the options: scanning, or what was found and Scan Again.
fn device_status(
    theme: &Theme,
    state: &ChooserState,
    refresh: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let chooser = &state.chooser;
    let note = |text: &str| {
        div()
            .text_size(px(12.))
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(text.to_owned()))
    };
    let line = div()
        .min_h(px(22.))
        .px(px(2.))
        .flex()
        .items_center()
        .gap(px(7.));
    if chooser.refreshing {
        return line
            .child(crate::import::spinner(theme, 14.))
            .child(note(&chooser.scanning_text))
            .into_any_element();
    }
    line.when(chooser.options.is_empty(), |l| {
        l.child(note(&chooser.no_options_text))
    })
    .when(chooser.can_refresh, |l| {
        l.child(text_link(theme, "chooser-refresh", "Scan Again", refresh))
    })
    .into_any_element()
}

/// A device (OptionRow): a click picks it, a double click connects it.
fn device_row(
    theme: &Theme,
    tab_id: &str,
    index: usize,
    option: &DeviceOption,
    show_signal: bool,
    selected: bool,
) -> Stateful<Div> {
    let tab = tab_id.to_owned();
    let hover = color(&theme.row_hover);
    let bars = (0..4).map(|i| {
        div()
            .w(px(2.5))
            .h(px(3. + i as f32 * 2.5))
            .rounded(px(1.))
            .bg(color(&theme.icon))
            .when(i >= option.signal, |b| b.opacity(0.25))
    });
    div()
        .id(("device", index))
        .h(px(32.))
        .flex_none()
        .rounded(px(7.))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(9.))
        .role(Role::ListBoxOption)
        .map(|r| {
            if selected {
                r.bg(shade(theme, 0.14, 0.08))
            } else {
                r.hover(move |r| r.bg(hover))
            }
        })
        .when(show_signal && option.signal >= 0, |r| {
            r.child(
                div()
                    .h(px(11.))
                    .flex()
                    .items_end()
                    .gap(px(1.5))
                    .children(bars),
            )
        })
        .child(
            one_line(&option.name)
                .text_size(px(13.))
                .text_color(color(&theme.text_primary)),
        )
        .children(option_detail(option).map(|detail| {
            div()
                .flex_none()
                .text_size(px(11.5))
                .text_color(color(&theme.text_secondary))
                .child(detail)
        }))
        .child(div().flex_1())
        .when(selected, |r| {
            r.child(
                Icon::new("checkmark")
                    .size(11.)
                    .weight(600)
                    .color(color(&theme.accent)),
            )
        })
        .on_click(move |event, _, cx| {
            if event.click_count() > 1 {
                super::choose_device(&tab, Some(index), cx);
            } else {
                super::select_device(&tab, index, cx);
            }
        })
}

fn notice(
    theme: &Theme,
    symbol: &str,
    text: &'static str,
    link: Option<Stateful<Div>>,
) -> AnyElement {
    div()
        .flex()
        .gap(px(9.))
        .py(px(6.))
        .px(px(2.))
        .child(
            Icon::new(symbol)
                .size(13.)
                .color(color(&theme.text_secondary)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(color(&theme.text_secondary))
                        .child(text),
                )
                .children(link),
        )
        .into_any_element()
}

fn text_link(
    theme: &Theme,
    id: &'static str,
    title: &'static str,
    press: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(&theme.accent))
        .hover(|l| l.underline())
        .role(Role::Link)
        .child(title)
        .on_click(move |_, _, cx| press(cx))
}
