//! The steps after the import (onboarding/steps.tsx, personalize.tsx, searchStep.tsx, privacyStep.tsx): each one's
//! choices on the left, a picture of them on the right.

use bay_runtime::onboarding::{
    self as logic, APPEARANCES, BAY_THEME, Look, PINNABLE_SITES, SHORTCUTS, Step, THEME_COLORS,
    TYPED,
};
use bay_state::Browser;
use bay_theme::design::{Depth, Roles, TextRole, corner, space};
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, ColorDot, PictureInks, RadioCard, Row, Segmented, group,
    icon_tile, ink, key_hint, layout_picker, letter_tile, section_header, shadow, text,
};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, img,
    linear_color_stop, linear_gradient, prelude::FluentBuilder, px, relative,
};
use serde_json::Value;

use super::OnboardingView;
use super::ui::{
    ProgressInks, StepParts, progress, space_color, step_layout, step_title, traffic_lights,
};
use bay_host::HostExt;
use bay_runtime::import_flow::toggle;

type Cx<'a> = Context<'a, OnboardingView>;

/// What the shown step has chosen so far.
#[derive(Clone, Debug)]
pub struct StepState {
    /// The window's look as Personalize found it, for Skip.
    pub look: Look,
    engine: String,
    typed: String,
    sites: Vec<String>,
    share: bool,
    is_default: bool,
    set_default: bool,
    check_in: bool,
    login: bool,
    login_was_on: bool,
    dock: bool,
    in_dock: bool,
}

impl StepState {
    pub fn new(b: &Browser, state: &logic::Onboarding, share: bool) -> Self {
        let system = if state.step == Step::DefaultBrowser {
            bay_platform::services::ask("onboarding.system", &serde_json::json!({}))
        } else {
            Value::Null
        };
        if state.step == Step::DefaultBrowser {
            bay_platform::desktop::forget_status();
        }
        let login = state.step == Step::DefaultBrowser
            && bay_import_ui::may_focus()
            && bay_platform::desktop::login_item() == bay_platform::desktop::LoginItem::On;
        Self {
            look: logic::look_of(b, &state.window_id),
            engine: b
                .settings
                .str("searchEngine")
                .unwrap_or("google")
                .to_owned(),
            typed: b
                .settings
                .str("commandBarPreference")
                .unwrap_or("website")
                .to_owned(),
            sites: logic::preselected_sites(&logic::history_of(b, &state.window_id)),
            share,
            is_default: state.step == Step::DefaultBrowser
                && bay_platform::desktop::is_default_browser(),
            set_default: true,
            check_in: false,
            login,
            login_was_on: login,
            dock: true,
            in_dock: system["inDock"] == true,
        }
    }
}

/// Back (but on the first step), Continue, and Skip.
fn actions(
    roles: &Roles,
    step: Step,
    title: impl Into<SharedString>,
    skip: bool,
    cx: &mut Cx,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if step != logic::FIRST_STEP {
        out.push(
            Button::new("onboarding-back", "Back", roles)
                .size(ButtonSize::Large)
                .on_click(cx.listener(|this, _, _, cx| this.back(cx)))
                .into_any_element(),
        );
    }
    out.push(
        Button::new("onboarding-continue", title, roles)
            .kind(ButtonKind::Main)
            .size(ButtonSize::Large)
            .on_click(cx.listener(|this, _, _, cx| continue_step(this, cx)))
            .into_any_element(),
    );
    if skip {
        out.push(
            Button::new("onboarding-skip", "Skip", roles)
                .kind(ButtonKind::Plain)
                .size(ButtonSize::Large)
                .on_click(cx.listener(|this, _, _, cx| this.skip(cx)))
                .into_any_element(),
        );
    }
    out
}

/// The step's Continue: what it set, and the postcard's lines.
pub fn continue_step(view: &mut OnboardingView, cx: &mut Cx) {
    let w = view.state.window_id.clone();
    let s = view.steps.clone();
    let host = view.host.clone();
    let picked = match view.state.step {
        Step::Import => return,
        Step::Personalize => logic::personalize_picked(host.store(cx), &w),
        Step::Search => host.edit(cx, |b| logic::apply_search(b, &s.engine, &s.typed)),
        Step::PinnedTabs => {
            host.edit(cx, |b| logic::pin_sites(b, &w, &s.sites));
            logic::pinned_titles(s.sites.len()).1
        }
        Step::Privacy => {
            host.set_sharing(s.share, "onboarding", cx);
            host.dismiss_ask(cx);
            view.steps.share = host.sharing();
            if view.steps.share {
                vec!["Sharing anonymous usage stats".to_owned()]
            } else {
                Vec::new()
            }
        }
        Step::DefaultBrowser => {
            host.finished(
                host.sharing_period(),
                bay_host::FeatureOutcome::SetupChoices {
                    sidebar: s.look.tab_layout == "sidebar",
                    system_appearance: s.look.appearance == "auto",
                    check_in: s.set_default && !s.is_default && s.check_in,
                },
            );
            // A test instance never changes the Mac's default browser.
            if s.set_default && !s.is_default && bay_import_ui::may_focus() {
                let check_in = s.check_in;
                bay_platform::desktop::set_default_browser(move |set| {
                    if set && check_in {
                        super::save(
                            host.data_dir(),
                            serde_json::json!({"defaultBrowserTrialStartedAt": super::now()}),
                        );
                    }
                });
            }
            if bay_import_ui::may_focus() {
                if s.login != s.login_was_on {
                    bay_platform::desktop::set_login_item(s.login);
                }
                if bay_platform::capabilities::CURRENT.mac_integration && s.dock && !s.in_dock {
                    bay_platform::services::ask(
                        "onboarding.system",
                        &serde_json::json!({"addDock": true}),
                    );
                }
            }
            logic::system_picked(
                s.set_default,
                s.check_in,
                s.is_default,
                s.dock,
                s.in_dock,
                s.login,
            )
        }
        Step::Outro => return view.finish(cx),
    };
    view.advance(Some(picked), cx);
}

/// The dev harness's choices on a step: `{"pick": "color", "value": "green"}` and the like.
pub fn dev(view: &mut OnboardingView, command: &Value, cx: &mut Cx) {
    let value = command
        .get("value")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let w = view.state.window_id.clone();
    let host = view.host.clone();
    match command.get("pick").and_then(Value::as_str).unwrap_or("") {
        "color" => pick_color(view, (value != "bay").then_some(value.as_str()), cx),
        "layout" => host.edit(cx, |b| logic::pick_layout(b, &w, &value)),
        "appearance" => host.edit(cx, |b| logic::pick_appearance(b, &value)),
        "engine" => view.steps.engine = value,
        "typed" => view.steps.typed = value,
        "site" => toggle(&mut view.steps.sites, &value),
        "share" => view.steps.share = !view.steps.share,
        "setDefault" => view.steps.set_default = !view.steps.set_default,
        "trial" => view.steps.check_in = !view.steps.check_in,
        "login" => view.steps.login = !view.steps.login,
        "dock" => view.steps.dock = !view.steps.dock,
        other => eprintln!("bay: no onboarding pick called {other}"),
    }
    cx.notify();
}

fn pick_color(view: &OnboardingView, color: Option<&str>, cx: &mut Cx) {
    let w = view.state.window_id.clone();
    let color = color.map(str::to_owned);
    view.host.edit(cx, |b| {
        if let Some(space) = b.windows.get(&w).map(|w| w.space_id.clone()) {
            logic::pick_color(b, &space, color.as_deref());
        }
    });
}

/// A site's favicon from the default profile's icons; its letter until it's known.
fn favicon(view: &OnboardingView, roles: &Roles, url: &str, size: f32, cx: &mut Cx) -> AnyElement {
    match view.host.favicon(url, cx) {
        Some(image) => img(image)
            .flex_none()
            .size(px(size))
            .rounded(px(corner::MARK))
            .into_any_element(),
        None => {
            let host = url
                .split("://")
                .nth(1)
                .unwrap_or(url)
                .trim_start_matches("www.");
            let letter = host
                .chars()
                .next()
                .map_or(String::new(), |c| c.to_uppercase().to_string());
            letter_tile(roles, &letter, size).into_any_element()
        }
    }
}

pub fn render(
    view: &mut OnboardingView,
    roles: &Roles,
    window: &mut Window,
    cx: &mut Cx,
) -> AnyElement {
    let step = view.state.step;
    let parts = match step {
        Step::Personalize => personalize(view, roles, window, cx),
        Step::Search => search(view, roles, cx),
        Step::PinnedTabs => pinned(view, roles, cx),
        Step::Privacy => privacy(view, roles, cx),
        Step::DefaultBrowser => default_browser(view, roles, cx),
        _ => outro(view, roles, cx),
    };
    let inks = {
        let b = view.host.store(cx);
        let space = b
            .windows
            .get(&view.state.window_id)
            .and_then(|w| b.spaces.get(&w.space_id));
        ProgressInks::of_space(space, roles)
    };
    step_layout(roles, step, progress(step, inks, window, cx), parts)
}

/// Rows in two groups side by side, going down the first and then the second.
fn two_groups(roles: &Roles, mut rows: Vec<AnyElement>) -> gpui::Div {
    let second = rows.split_off(rows.len().div_ceil(2));
    div().flex().items_start().gap(px(space::SMALL)).children(
        [rows, second]
            .into_iter()
            .filter(|rows| !rows.is_empty())
            .map(|rows| group(roles, rows).flex_1().min_w_0()),
    )
}

/// A choice that's on or off, and what it does.
struct Choice {
    id: &'static str,
    icon: &'static str,
    title: &'static str,
    detail: &'static str,
    on: bool,
    /// There's nothing left to choose.
    settled: bool,
}

fn check_row(roles: &Roles, choice: Choice, toggle: fn(&mut StepState), cx: &mut Cx) -> AnyElement {
    let toggled = cx.listener(move |this, _, _, cx| {
        toggle(&mut this.steps);
        cx.notify();
    });
    Row::new(choice.title, roles)
        .icon(icon_tile(roles, choice.icon))
        .detail(choice.detail)
        .check(choice.on)
        .disabled(choice.settled)
        .on_click(choice.id, toggled)
        .into_any_element()
}

// MARK: Personalize

fn personalize(
    view: &mut OnboardingView,
    roles: &Roles,
    window: &mut Window,
    cx: &mut Cx,
) -> StepParts {
    let (space, layout, appearance, incognito) = {
        let b = view.host.store(cx);
        let w = b.windows.get(&view.state.window_id);
        (
            w.and_then(|w| b.spaces.get(&w.space_id)).cloned(),
            logic::tab_layout_of(b, &view.state.window_id),
            b.settings.str("appearance").unwrap_or("auto").to_owned(),
            w.is_some_and(|w| w.incognito),
        )
    };
    let theme = space.as_ref().and_then(|s| s.theme.clone().flatten());
    let bay = logic::is_bay_theme(theme.as_ref());
    let mut dots: Vec<ColorDot> = Vec::new();
    if !incognito {
        dots.push(
            ColorDot::new("color-bay", "Bay", BAY_THEME, bay, roles)
                .on_click(cx.listener(|this, _, _, cx| pick_color(this, None, cx))),
        );
        for (id, name, swatch) in THEME_COLORS {
            let chosen = theme.is_none() && space.as_ref().is_some_and(|s| s.color == id);
            dots.push(
                ColorDot::new(format!("color-{id}"), name, [swatch], chosen, roles)
                    .on_click(cx.listener(move |this, _, _, cx| pick_color(this, Some(id), cx))),
            );
        }
    }
    let layouts = {
        let setup = cx.entity().downgrade();
        layout_picker(&layout, roles, move |layout, _, cx| {
            let _ = setup.update(cx, |this, cx| {
                let w = this.state.window_id.clone();
                this.host.edit(cx, |b| logic::pick_layout(b, &w, layout));
            });
        })
    };
    let system_dark = super::is_dark(window, cx);
    let appearances = Segmented::new(
        "appearance",
        "Appearance",
        APPEARANCES.map(
            |(value, title, _)| match (value, appearance.as_str(), system_dark) {
                ("auto", "auto", true) => "System · Dark",
                ("auto", "auto", false) => "System · Light",
                _ => title,
            },
        ),
        APPEARANCES
            .iter()
            .position(|(value, ..)| *value == appearance)
            .unwrap_or(0),
        roles,
    )
    .on_pick({
        let setup = cx.entity().downgrade();
        move |index, _, cx| {
            let (value, ..) = APPEARANCES[index];
            let _ = setup.update(cx, |this, cx| {
                this.host.edit(cx, |b| logic::pick_appearance(b, value));
            });
        }
    });
    let choices = div()
        .flex()
        .flex_col()
        .gap(px(space::GROUP))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(space::SMALL))
                .children(dots),
        )
        .child(
            div()
                .child(section_header(
                    roles,
                    logic::PERSONALIZE_LAYOUTS,
                    None,
                    None,
                ))
                .child(layouts),
        )
        .child(div().flex().child(appearances));
    StepParts {
        title: step_title(roles, logic::PERSONALIZE_TITLE, logic::PERSONALIZE_SUBTITLE),
        choices: choices.into_any_element(),
        actions: actions(roles, view.state.step, "Continue", true, cx),
        picture: window_picture(roles, space.as_ref(), &layout),
    }
}

/// The window in miniature: its space's colors top to bottom, its tabs where the layout puts them (WindowPreview).
fn window_picture(
    roles: &Roles,
    space: Option<&bay_state::model::Space>,
    layout: &str,
) -> AnyElement {
    let theme = bay_theme::theme_for_rc(&bay_theme::space_theme_key(space, roles.dark, false));
    let bar = PictureInks::new(roles).bar;
    let line = |w: f32| div().h(px(6.)).w(relative(w)).rounded(px(3.)).bg(bar);
    let card = color(&theme.card);
    let sidebar = layout == "sidebar";
    let chrome = if sidebar {
        div()
            .w(px(70.))
            .pt(px(4.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(traffic_lights(7., 4.).mb(px(6.)))
            .child(div().h(px(16.)).w(relative(0.9)).rounded(px(5.)).bg(card))
            .children([0.8, 0.6, 0.7].map(line))
    } else {
        div()
            .h(px(18.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(traffic_lights(7., 4.).mr(px(6.)))
            .child(div().h(px(14.)).w(px(56.)).rounded(px(5.)).bg(card))
            .children((0..2).map(|_| div().h(px(6.)).w(px(44.)).rounded(px(3.)).bg(bar)))
    };
    div()
        .w(px(280.))
        .h(px(184.))
        .rounded(px(corner::CARD))
        .p(px(7.))
        .gap(px(6.))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .overflow_hidden()
        .relative()
        .bg(color(&theme.window_tint[0]))
        .flex()
        .when(!sidebar, |d| d.flex_col())
        // The gradient ends 12 pt above the foot, and the top color shows below it.
        .when(theme.window_tint[0] != theme.window_tint[1], |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(170.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(color(&theme.window_tint[0]), 0.),
                        linear_color_stop(color(&theme.window_tint[1]), 1.),
                    )),
            )
        })
        .child(chrome)
        .child(
            div()
                .flex_1()
                .rounded(px(7.))
                .bg(card)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(relative(0.62))
                        .h(px(22.))
                        .rounded(px(7.))
                        .bg(ink(roles.ground[0]))
                        .border(px(1.))
                        .border_color(color(&format!("{}99", space_color(space)))),
                ),
        )
        .into_any_element()
}

/// A dashed line, dashes and gaps three widths long as AppKit draws them. GPUI fills a rotated quad's border as a solid
/// path, so the postcard's and receipt's dashes are separate fills.
fn dashes(vertical: bool, width: f32, color: gpui::Rgba) -> gpui::Div {
    let dash = width * 3.;
    div()
        .flex()
        .when(vertical, |d| d.flex_col().w(px(width)).h_full())
        .when(!vertical, |d| d.h(px(width)).w_full())
        .gap(px(dash))
        .overflow_hidden()
        .children((0..60).map(move |_| {
            let d = div().flex_none().bg(color);
            if vertical {
                d.w_full().h(px(dash))
            } else {
                d.h_full().w(px(dash))
            }
        }))
}

/// A square's dashed border, laid over it.
fn dashed_frame(size: f32, width: f32, color: gpui::Rgba) -> gpui::Div {
    let side = |d: gpui::Div| d.absolute();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size(px(size))
        .child(side(dashes(false, width, color)).top_0().left_0())
        .child(side(dashes(false, width, color)).bottom_0().left_0())
        .child(side(dashes(true, width, color)).top_0().left_0())
        .child(side(dashes(true, width, color)).top_0().right_0())
}

// MARK: Search

fn search(view: &mut OnboardingView, roles: &Roles, cx: &mut Cx) -> StepParts {
    let all = view.host.store(cx).settings.search_engines();
    let ids: Vec<String> = all.iter().map(|e| e.id.clone()).collect();
    let offered = logic::offered_engines(&ids, &view.steps.engine);
    let engine_url = |id: &str| {
        all.iter()
            .find(|e| e.id == id)
            .map(|e| format!("https://{}", bay_core::input::engines::engine_host(&e.url)))
    };
    let current = all.iter().find(|e| e.id == view.steps.engine).cloned();
    let mut engines = Vec::new();
    for id in &offered {
        let Some(e) = all.iter().find(|e| e.id == *id) else {
            continue;
        };
        let url = engine_url(id).unwrap_or_default();
        let picture = favicon(view, roles, &url, space::BLOCK, cx);
        let chosen = *id == view.steps.engine;
        let id = id.clone();
        engines.push(
            Row::new(e.name.clone(), roles)
                .icon(picture)
                .choice(chosen)
                .on_click(
                    format!("engine-{id}"),
                    cx.listener(move |this, _, _, cx| {
                        this.steps.engine = id.clone();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
    }
    let typed = TYPED.map(|(value, title, detail, _)| {
        RadioCard::new(
            format!("typed-{value}"),
            title,
            view.steps.typed == value,
            roles,
        )
        .detail(detail)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.steps.typed = value.to_owned();
            cx.notify();
        }))
    });
    let choices = div()
        .flex()
        .flex_col()
        .gap(px(space::BLOCK))
        .child(two_groups(roles, engines))
        .child(
            div()
                .child(section_header(
                    roles,
                    "When you type a single word",
                    None,
                    None,
                ))
                .child(div().flex().gap(px(space::SMALL)).children(typed)),
        );
    let github = favicon(view, roles, "https://github.com", 14., cx);
    let engine_icon = match current.as_ref().and_then(|e| engine_url(&e.id)) {
        Some(url) => favicon(view, roles, &url, 14., cx),
        None => Icon::new("magnifyingglass")
            .size(11.)
            .color(ink(roles.icon))
            .into_any_element(),
    };
    let website = view.steps.typed == "website";
    let site = result_row(roles, github, "github.com", "Open".to_owned(), website);
    let search = result_row(
        roles,
        engine_icon,
        "github",
        format!(
            "Search {}",
            current.as_ref().map_or("the web", |e| e.name.as_str())
        ),
        !website,
    );
    let picture = div()
        .w(px(300.))
        .p(px(space::SMALL))
        .gap(px(space::TIGHT))
        .rounded(px(corner::CARD))
        .bg(ink(roles.ground[0]))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .shadow(shadow(Depth::Raised, roles.dark))
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(36.))
                .px(px(space::SMALL))
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    Icon::new("magnifyingglass")
                        .size(12.)
                        .color(ink(roles.icon)),
                )
                .child(text(TextRole::Prompt, roles.text, "github"))
                .child(div().w(px(1.5)).h(px(17.)).bg(ink(roles.text))),
        )
        .child(
            div()
                .h(px(1.))
                .mb(px(space::TIGHT))
                .bg(ink(roles.separator)),
        )
        .children(if website {
            [site, search]
        } else {
            [search, site]
        });
    StepParts {
        title: step_title(
            roles,
            "Search with what?",
            "For anything you type that isn’t a website.",
        ),
        choices: choices.into_any_element(),
        actions: actions(roles, view.state.step, "Continue", true, cx),
        picture: picture.into_any_element(),
    }
}

/// One of the pictured command bar's rows.
fn result_row(
    roles: &Roles,
    icon: AnyElement,
    title: &'static str,
    detail: String,
    chosen: bool,
) -> AnyElement {
    div()
        .h(px(34.))
        .px(px(space::ITEM))
        .rounded(px(corner::CONTROL))
        .flex()
        .items_center()
        .gap(px(space::ITEM))
        .when(chosen, |d| d.bg(ink(roles.selected)))
        .child(icon)
        .child(
            text(
                if chosen {
                    TextRole::Label
                } else {
                    TextRole::Body
                },
                roles.text,
                title,
            )
            .flex_1(),
        )
        .child(text(TextRole::Support, roles.text_second, detail))
        .into_any_element()
}

// MARK: Pinned tabs

fn pinned(view: &mut OnboardingView, roles: &Roles, cx: &mut Cx) -> StepParts {
    let picked = view.steps.sites.clone();
    let mut sites = Vec::new();
    for (id, title, url) in PINNABLE_SITES {
        let icon = favicon(view, roles, url, space::BLOCK, cx);
        let toggled = cx.listener(move |this, _, _, cx| {
            toggle(&mut this.steps.sites, id);
            cx.notify();
        });
        sites.push(
            Row::new(title, roles)
                .icon(icon)
                .check(picked.iter().any(|s| s == id))
                .on_click(SharedString::from(format!("site-{id}")), toggled)
                .into_any_element(),
        );
    }
    let chosen: Vec<&str> = PINNABLE_SITES
        .iter()
        .filter(|(id, ..)| picked.iter().any(|s| s == id))
        .map(|(.., url)| *url)
        .collect();
    let slots = 6.max(chosen.len().div_ceil(3) * 3);
    let mut cells = Vec::new();
    for i in 0..slots {
        let cell = div()
            .w(px(64.))
            .h(px(40.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center();
        cells.push(match chosen.get(i) {
            Some(url) => cell
                .bg(ink(roles.control))
                .child(favicon(view, roles, url, 18., cx)),
            None => cell
                .border(px(1.))
                .border_dashed()
                .border_color(ink(roles.group_edge)),
        });
    }
    let bar = PictureInks::new(roles).bar;
    let picture = div()
        .w(px(236.))
        .p(px(14.))
        .rounded(px(corner::CARD))
        .bg(ink(roles.group))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(traffic_lights(9., 6.))
        .child(div().flex().flex_wrap().gap(px(6.)).children(cells))
        .child(div().h(px(1.)).bg(ink(roles.separator)))
        .children([0.7, 0.5, 0.6].map(|w| {
            div()
                .h(px(22.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().size(px(12.)).rounded(px(3.)).bg(bar))
                .child(div().h(px(6.)).w(relative(w)).rounded(px(3.)).bg(bar))
        }));
    let title = logic::pinned_titles(picked.len()).0;
    StepParts {
        title: step_title(
            roles,
            "Keep your favorite apps handy",
            "Pin important apps so they’re always available when you open Bay.",
        ),
        choices: two_groups(roles, sites).into_any_element(),
        actions: actions(roles, view.state.step, title, true, cx),
        picture: picture.into_any_element(),
    }
}

// MARK: Privacy

fn privacy(view: &mut OnboardingView, roles: &Roles, cx: &mut Cx) -> StepParts {
    let on = view.steps.share;
    let share = check_row(
        roles,
        Choice {
            id: "share",
            icon: "stethoscope",
            title: logic::SHARING_TOGGLE,
            detail: logic::SHARING_ROW,
            on,
            settled: false,
        },
        |s| s.share = !s.share,
        cx,
    );
    let choices = div()
        .flex()
        .flex_col()
        .gap(px(space::ROW))
        .child(group(roles, [share]))
        .child(text(
            TextRole::Support,
            roles.text_second,
            logic::SHARING_FOOTNOTE,
        ));
    StepParts {
        title: step_title(roles, logic::SHARING_TITLE, logic::SHARING_SUBTITLE),
        choices: choices.into_any_element(),
        actions: actions(roles, view.state.step, "Continue", true, cx),
        picture: receipt(roles, on),
    }
}

const SENT: [&str; 4] = [
    "Crash reports",
    "Error types",
    "Feature counts",
    "Speed and memory",
];
const NEVER: [&str; 4] = ["Sites you visit", "What you type", "Your tabs", "Your name"];

/// The receipt of what's sent and what never is (Receipt).
fn receipt(roles: &Roles, on: bool) -> AnyElement {
    let mono = |size: f32| {
        div()
            .font_family(bay_widgets::tokens::mono_font())
            .text_size(px(size))
    };
    let line = |label: &str, mark: &str, dim: bool| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(dim, |d| d.opacity(0.35))
            .child(
                mono(11.)
                    .text_color(ink(roles.text))
                    .child(label.to_owned()),
            )
            .child(
                mono(11.)
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(ink(roles.text_faint))
                    .child(".".repeat(40)),
            )
            .child(mono(11.).text_color(ink(roles.text)).child(mark.to_owned()))
    };
    let rule = || {
        div()
            .my(px(10.))
            .child(dashes(false, 1., ink(roles.group_edge)))
    };
    let stamp = if on {
        color("#2F9E5B")
    } else {
        ink(roles.text_faint)
    };
    div()
        .rotate(gpui::radians(2_f32.to_radians()))
        .w(px(250.))
        .px(px(18.))
        .py(px(16.))
        .rounded(px(corner::MARK))
        .bg(ink(roles.ground[0]))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .flex()
        .flex_col()
        .child(
            mono(11.)
                .font_weight(gpui::FontWeight::BOLD)
                .flex()
                .justify_center()
                .text_color(ink(roles.text))
                .child(super::tracked::label("BAY", 1.)),
        )
        .child(
            mono(9.5)
                .mt(px(3.))
                .flex()
                .justify_center()
                .text_color(ink(roles.text_second))
                .child(super::tracked::label(
                    "ITEMIZED. UNLIKE SOME EXPENSES.",
                    0.6,
                )),
        )
        .child(rule())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(line("Daily count", "SENT", false))
                .children(SENT.map(|l| line(l, if on { "SENT" } else { "—" }, !on))),
        )
        .child(rule())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(NEVER.map(|l| line(l, "NEVER", false))),
        )
        .child(rule())
        .child(
            div()
                .flex()
                .justify_between()
                .child(
                    mono(11.)
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(ink(roles.text))
                        .child("PERSONAL DATA"),
                )
                .child(
                    mono(11.)
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(ink(roles.text))
                        .child("0.00"),
                ),
        )
        .child(
            div().mt(px(14.)).flex().justify_center().child(
                mono(10.)
                    .rotate(gpui::radians(-6_f32.to_radians()))
                    .px(px(8.))
                    .py(px(3.))
                    .border(px(1.5))
                    .rounded(px(3.))
                    .border_color(stamp)
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(stamp)
                    .child(super::tracked::label(
                        if on { "THANK YOU" } else { "NOT SHARED" },
                        1.,
                    )),
            ),
        )
        .into_any_element()
}

// MARK: Default browser

fn default_browser(view: &mut OnboardingView, roles: &Roles, cx: &mut Cx) -> StepParts {
    let s = view.steps.clone();
    let default_on = s.is_default || s.set_default;
    let mut recommended = vec![check_row(
        roles,
        Choice {
            id: "set-default",
            icon: "globe",
            title: "Set Bay as default browser",
            detail: if s.is_default {
                "Bay is already your default browser"
            } else {
                "Open links and web pages in Bay by default"
            },
            on: default_on,
            settled: s.is_default,
        },
        |s| s.set_default = !s.set_default,
        cx,
    )];
    if bay_platform::capabilities::CURRENT.mac_integration && !s.in_dock {
        recommended.push(check_row(
            roles,
            Choice {
                id: "dock",
                icon: "dock.rectangle",
                title: "Add Bay to the Dock",
                detail: "Quick access to Bay whenever you need it",
                on: s.dock,
                settled: false,
            },
            |s| s.dock = !s.dock,
            cx,
        ));
    }
    let mut optional = Vec::new();
    if !s.is_default && s.set_default {
        optional.push(check_row(
            roles,
            Choice {
                id: "trial",
                icon: "calendar",
                title: "Check in after 7 days",
                detail: "Show a reminder on New Tab. Your default won’t change.",
                on: s.check_in,
                settled: false,
            },
            |s| s.check_in = !s.check_in,
            cx,
        ));
    }
    optional.push(check_row(
        roles,
        Choice {
            id: "login",
            icon: "power",
            title: "Open Bay at login",
            detail: "Automatically open Bay when you sign in",
            on: s.login,
            settled: false,
        },
        |s| s.login = !s.login,
        cx,
    ));
    let section = |title: &'static str, rows: Vec<AnyElement>| {
        div()
            .child(section_header(roles, title, None, None))
            .child(group(roles, rows))
    };
    let choices = div()
        .flex()
        .flex_col()
        .gap(px(space::BLOCK))
        .child(section("Recommended", recommended))
        .child(section("Optional", optional));
    let chip = |on: bool, icon: &str, label: &'static str| {
        div()
            .h(px(34.))
            .px(px(space::ROW))
            .rounded_full()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .bg(ink(roles.group))
            .border(px(1.))
            .border_color(ink(roles.group_edge))
            .when(!on, |d| d.opacity(0.45))
            .child(Icon::new(icon).size(13.).color(ink(roles.icon)))
            .child(text(TextRole::Label, roles.text, label))
            .child(div().size(px(space::ROW)).when(on, |d| {
                d.child(
                    Icon::new("checkmark")
                        .size(space::ROW)
                        .weight(600)
                        .color(ink(roles.accent)),
                )
            }))
    };
    let picture = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(28.))
        .child(img(bay_import_ui::app_icon()).size(px(132.)))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::SMALL))
                .child(chip(default_on, "globe", "Default browser"))
                .when(bay_platform::capabilities::CURRENT.mac_integration, |d| {
                    d.child(chip(s.dock || s.in_dock, "dock.rectangle", "In your Dock"))
                })
                .child(chip(s.login, "power", "Opens at login")),
        );
    StepParts {
        title: step_title(
            roles,
            "Make Bay your home",
            "Choose how Bay opens and where to find it.",
        ),
        choices: choices.into_any_element(),
        actions: actions(roles, view.state.step, "Continue", true, cx),
        picture: picture.into_any_element(),
    }
}

// MARK: Welcome

fn outro(view: &mut OnboardingView, roles: &Roles, cx: &mut Cx) -> StepParts {
    let lines = view.state.postcard_lines();
    let keys = div()
        .flex()
        .flex_col()
        .gap(px(space::ITEM))
        .children(SHORTCUTS.map(|(keys, label)| {
            div()
                .flex()
                .items_center()
                .gap(px(space::ROW))
                .child(div().min_w(px(38.)).flex().child(key_hint(roles, keys)))
                .child(text(TextRole::Body, roles.text_second, label))
        }));
    let mut actions = actions(roles, view.state.step, "Get Started", false, cx);
    actions.push(
        Button::new("tour", "Take the Tour", roles)
            .size(ButtonSize::Large)
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.tour_after = true;
                this.finish(cx);
            }))
            .into_any_element(),
    );
    StepParts {
        title: step_title(
            roles,
            "Welcome to your new\nhome on the internet",
            "Everything you set up is saved. Change any of it later in Settings.",
        ),
        choices: keys.into_any_element(),
        actions,
        picture: postcard(roles, &lines),
    }
}

/// The postcard of what you picked (Postcard).
fn postcard(roles: &Roles, lines: &[String]) -> AnyElement {
    let message = if lines.is_empty() {
        text(
            TextRole::Support,
            roles.text_second,
            "Glad you’re here. Make yourself at home: your tabs, bookmarks and pins are ready.",
        )
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(text(TextRole::Badge, roles.text_second, "You picked:"))
            .children(lines.iter().map(|line| {
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        div().w(px(10.)).h(px(14.)).flex().items_center().child(
                            Icon::new("checkmark")
                                .size(8.)
                                .weight(700)
                                .color(ink(roles.text)),
                        ),
                    )
                    .child(text(TextRole::Badge, roles.text, line.clone()).flex_1())
            }))
    };
    div()
        .rotate(gpui::radians(-3_f32.to_radians()))
        .relative()
        .w(px(320.))
        .min_h(px(200.))
        .rounded(px(corner::SMALL))
        .p(px(18.))
        .flex()
        .bg(ink(roles.ground[0]))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(10.))
                .pr(px(14.))
                .child(text(TextRole::Prompt, roles.text, "Hello").italic())
                .child(message),
        )
        .child(div().w(px(1.)).flex_none().bg(ink(roles.separator)))
        .child(
            div()
                .w(px(96.))
                .flex_none()
                .pl(px(14.))
                .flex()
                .flex_col()
                .justify_between()
                .items_end()
                .child(
                    div()
                        .relative()
                        .p(px(5.5))
                        .child(img(bay_import_ui::app_icon()).size(px(46.)))
                        .child(dashed_frame(57., 1.5, ink(roles.group_edge))),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .children((0..3).map(|_| div().h(px(1.)).bg(ink(roles.separator)))),
                ),
        )
        .child(
            div()
                .absolute()
                .right(px(50.))
                .top(px(52.))
                .size(px(44.))
                .rotate(gpui::radians(-12_f32.to_radians()))
                .rounded_full()
                .border(px(1.))
                .border_color(ink(roles.text_faint))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(6.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(ink(roles.text_faint))
                .child("WELCOME"),
        )
        .into_any_element()
}
