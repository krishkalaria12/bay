//! The steps after the import (onboarding/steps.tsx, personalize.tsx, searchStep.tsx, privacyStep.tsx): each one's
//! choices on the left, a picture of them on the right.

use bay_runtime::onboarding::{
    self as logic, APPEARANCES, BAY_THEME, Look, PINNABLE_SITES, SHORTCUTS, Step, THEME_COLORS,
    TYPED,
};
use bay_state::Browser;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, linear_color_stop, linear_gradient,
    prelude::FluentBuilder, px, relative,
};
use serde_json::Value;

use super::OnboardingView;
use super::ui::{
    Colors, back_button, check_mark, check_row, primary_button, secondary_button, section_label,
    select_tile, step_layout, step_title, swatch_dot, text, traffic_lights,
};
use bay_host::HostExt;
use bay_runtime::import_flow::toggle;

type Cx<'a> = Context<'a, OnboardingView>;

/// The step column's width inside its padding, for tiles four to a row.
const QUARTER_TILE: f32 = (380. - 8. * 3.) / 4.;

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
    colors: &Colors,
    step: Step,
    title: &str,
    icon: Option<&str>,
    skip: bool,
    cx: &mut Cx,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if step != logic::FIRST_STEP {
        out.push(
            back_button(colors)
                .on_click(cx.listener(|this, _, _, cx| this.back(cx)))
                .into_any_element(),
        );
    }
    out.push(
        primary_button(colors, "onboarding-continue", title, false, icon)
            .on_click(cx.listener(|this, _, _, cx| continue_step(this, cx)))
            .into_any_element(),
    );
    if skip {
        out.push(
            secondary_button(colors, "onboarding-skip", "Skip", false)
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
fn favicon(
    view: &OnboardingView,
    colors: &Colors,
    url: &str,
    size: f32,
    cx: &mut Cx,
) -> AnyElement {
    match view.host.favicon(url, cx) {
        Some(image) => img(image).size(px(size)).rounded(px(3.)).into_any_element(),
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
            div()
                .size(px(size))
                .rounded(px(size * 0.25))
                .bg(colors.button)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(size * 0.55))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors.title)
                .child(text(letter))
                .into_any_element()
        }
    }
}

pub fn render(
    view: &mut OnboardingView,
    colors: &Colors,
    window: &mut Window,
    cx: &mut Cx,
) -> AnyElement {
    match view.state.step {
        Step::Personalize => personalize(view, colors, window, cx),
        Step::Search => search(view, colors, cx),
        Step::PinnedTabs => pinned(view, colors, cx),
        Step::Privacy => privacy(view, colors, cx),
        Step::DefaultBrowser => default_browser(view, colors, cx),
        _ => outro(view, colors, cx),
    }
}

// MARK: Personalize

fn personalize(
    view: &mut OnboardingView,
    colors: &Colors,
    window: &mut Window,
    cx: &mut Cx,
) -> AnyElement {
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
    let mut swatches: Vec<AnyElement> = Vec::new();
    if !incognito {
        swatches.push(
            color_button(colors, "color-bay", "Bay", &BAY_THEME, bay)
                .on_click(cx.listener(|this, _, _, cx| pick_color(this, None, cx)))
                .into_any_element(),
        );
        for (id, name, swatch) in THEME_COLORS {
            let selected = theme.is_none() && space.as_ref().is_some_and(|s| s.color == id);
            swatches.push(
                color_button(colors, format!("color-{id}"), name, &[swatch], selected)
                    .on_click(cx.listener(move |this, _, _, cx| pick_color(this, Some(id), cx)))
                    .into_any_element(),
            );
        }
    }
    let layouts = div().flex().gap(px(10.)).children(
        [
            ("sidebar", "Sidebar", "Tabs down the side"),
            ("top", "Classic", "Tabs along the top"),
        ]
        .map(|(kind, title, subtitle)| {
            layout_button(colors, kind, title, subtitle, layout == kind)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let w = this.state.window_id.clone();
                    this.host.edit(cx, |b| logic::pick_layout(b, &w, kind));
                }))
                .into_any_element()
        }),
    );
    let segments = div()
        .flex()
        .gap(px(6.))
        .children(APPEARANCES.map(|(value, title, _)| {
            let title = match (value, appearance.as_str(), colors.dark) {
                ("auto", "auto", true) => "System · Dark",
                ("auto", "auto", false) => "System · Light",
                _ => title,
            };
            segment(colors, value, title, appearance == value)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.host.edit(cx, |b| logic::pick_appearance(b, value));
                }))
                .into_any_element()
        }));
    let content = vec![
        step_title(
            colors,
            logic::PERSONALIZE_TITLE,
            Some(logic::PERSONALIZE_SUBTITLE),
        ),
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().flex().flex_wrap().gap(px(5.)).children(swatches))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(section_label(colors, logic::PERSONALIZE_LAYOUTS))
                    .child(layouts),
            )
            .child(segments)
            .into_any_element(),
    ];
    let preview = window_preview(colors, space.as_ref(), &layout, window);
    let actions = actions(colors, view.state.step, "Continue", None, true, cx);
    step_layout(colors, view.state.step, content, actions, preview)
}

fn color_button(
    colors: &Colors,
    id: impl Into<gpui::ElementId>,
    name: &str,
    swatch: &[&str],
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    let size = 32.;
    let group = SharedString::from(format!("color-button-{name}"));
    let ring = color(swatch[0]);
    let _ = colors;
    let swatch: Vec<String> = swatch.iter().map(|s| (*s).to_owned()).collect();
    div()
        .id(id)
        .group(group.clone())
        .relative()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .active(|d| d.scale(0.94))
        .tooltip(bay_widgets::tooltip(name.to_owned()))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(name.to_owned()))
        .child(super::tween::selection(
            "color-selection",
            selected,
            160,
            move |t| {
                let refs: Vec<&str> = swatch.iter().map(String::as_str).collect();
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_full()
                            .border(px(2.))
                            .border_color(ring)
                            .opacity(t),
                    )
                    .child(
                        swatch_dot(&refs)
                            .size(px(size - 8. - 4. * t))
                            .opacity(if selected { 1. } else { 0.85 })
                            .when(!selected, |d| {
                                d.group_hover(group, move |d| {
                                    d.size(px(size - 6. - 6. * t)).opacity(1.)
                                })
                            }),
                    )
                    .into_any_element()
            },
        ))
}

fn radio(colors: &Colors, on: bool) -> AnyElement {
    div()
        .size(px(16.))
        .flex_none()
        .rounded(px(8.))
        .bg(colors.checkbox)
        .border(px(if on { 5. } else { 1.5 }))
        .border_color(if on {
            colors.checkbox_on
        } else {
            colors.checkbox_border
        })
        .into_any_element()
}

fn layout_button(
    colors: &Colors,
    kind: &str,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    let bar = colors.progress_track;
    let sidebar = kind == "sidebar";
    let hover = colors.button;
    let picture = div()
        .h(px(64.))
        .rounded(px(7.))
        .p(px(5.))
        .gap(px(4.))
        .bg(colors.preview)
        .border(px(1.))
        .border_color(colors.preview_border)
        .flex()
        .when(!sidebar, |d| d.flex_col())
        .child(if sidebar {
            div()
                .w(relative(0.26))
                .pt(px(7.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children([1., 0.8, 0.9].iter().enumerate().map(|(i, w)| {
                    div()
                        .h(px(5.))
                        .w(relative(*w))
                        .rounded(px(2.))
                        .bg(bar)
                        .opacity(if i == 0 { 1. } else { 0.6 })
                }))
        } else {
            div()
                .flex()
                .gap(px(3.))
                .h(px(7.))
                .pl(px(12.))
                .children((0..3).map(|i| {
                    div()
                        .w(relative(0.22))
                        .h(px(7.))
                        .rounded(px(2.))
                        .bg(bar)
                        .opacity(if i == 0 { 1. } else { 0.6 })
                }))
        })
        .child(
            div()
                .flex_1()
                .rounded(px(4.))
                .bg(colors.card)
                .border(px(1.))
                .border_color(colors.preview_border),
        );
    div()
        .id(SharedString::from(format!("layout-{kind}")))
        .flex_1()
        .p(px(10.))
        .gap(px(10.))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .bg(if selected { colors.button } else { colors.row })
        .hover(move |d| d.bg(hover))
        .border(px(if selected { 1.5 } else { 1. }))
        .border_color(if selected {
            colors.title
        } else {
            colors.row_border
        })
        .role(gpui::Role::RadioButton)
        .aria_label(text(title))
        .aria_toggled(if selected {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .child(picture)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(radio(colors, selected))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(colors.title)
                                .child(text(title)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(colors.row_subtitle)
                                .child(text(subtitle)),
                        ),
                ),
        )
}

fn segment(colors: &Colors, value: &str, title: &str, selected: bool) -> gpui::Stateful<gpui::Div> {
    let hover = colors.button;
    div()
        .id(SharedString::from(format!("appearance-{value}")))
        .flex_1()
        .h(px(30.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .bg(if selected { colors.button } else { colors.row })
        .hover(move |d| d.bg(hover))
        .border(px(if selected { 1.5 } else { 1. }))
        .border_color(if selected {
            colors.title
        } else {
            colors.row_border
        })
        .role(gpui::Role::RadioButton)
        .aria_label(text(title))
        .aria_toggled(if selected {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .child(
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if selected {
                    colors.title
                } else {
                    colors.subtitle
                })
                .child(text(title)),
        )
}

/// The window in miniature: its space's colours top to bottom, its tabs where the layout puts them (WindowPreview).
fn window_preview(
    colors: &Colors,
    space: Option<&bay_state::model::Space>,
    layout: &str,
    _window: &Window,
) -> AnyElement {
    let theme = bay_theme::theme_for(&bay_theme::space_theme_key(space, colors.dark, false));
    let accent = space
        .and_then(|s| s.theme.clone().flatten())
        .and_then(|t| t.colors.first().cloned())
        .or_else(|| {
            space.and_then(|s| {
                THEME_COLORS
                    .iter()
                    .find(|(id, ..)| *id == s.color)
                    .map(|(.., swatch)| (*swatch).to_owned())
            })
        })
        .unwrap_or_else(|| "#C07A98".to_owned());
    let line = |w: f32| {
        div()
            .h(px(6.))
            .w(relative(w))
            .rounded(px(3.))
            .bg(colors.progress_track)
    };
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
            .children((0..2).map(|_| {
                div()
                    .h(px(6.))
                    .w(px(44.))
                    .rounded(px(3.))
                    .bg(colors.progress_track)
            }))
    };
    div()
        .w(px(280.))
        .h(px(184.))
        .rounded(px(12.))
        .p(px(7.))
        .gap(px(6.))
        .border(px(1.))
        .border_color(colors.row_border)
        .overflow_hidden()
        .relative()
        .bg(color(&theme.window_tint[0]))
        .flex()
        .when(!sidebar, |d| d.flex_col())
        // React's bands take their percentages of the content box (184 less padding and border, plus each band's 1%
        // overlap), so the gradient ends 12pt above the bottom and the top colour shows below it.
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
                        .bg(colors.card)
                        .border(px(1.))
                        .border_color(color(&format!("{accent}99"))),
                ),
        )
        .into_any_element()
}

/// A dashed line (borderStyle "dashed"), dashes and gaps three widths long as AppKit draws them. GPUI fills a rotated
/// quad's border as a solid path, so the postcard's and receipt's dashes are separate fills.
fn dashes(vertical: bool, width: f32, ink: gpui::Rgba) -> gpui::Div {
    let dash = width * 3.;
    div()
        .flex()
        .when(vertical, |d| d.flex_col().w(px(width)).h_full())
        .when(!vertical, |d| d.h(px(width)).w_full())
        .gap(px(dash))
        .overflow_hidden()
        .children((0..60).map(move |_| {
            let d = div().flex_none().bg(ink);
            if vertical {
                d.w_full().h(px(dash))
            } else {
                d.h_full().w(px(dash))
            }
        }))
}

/// A square's dashed border, laid over it.
fn dashed_frame(size: f32, width: f32, ink: gpui::Rgba) -> gpui::Div {
    let side = |d: gpui::Div| d.absolute();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size(px(size))
        .child(side(dashes(false, width, ink)).top_0().left_0())
        .child(side(dashes(false, width, ink)).bottom_0().left_0())
        .child(side(dashes(true, width, ink)).top_0().left_0())
        .child(side(dashes(true, width, ink)).top_0().right_0())
}

// MARK: Search

fn search(view: &mut OnboardingView, colors: &Colors, cx: &mut Cx) -> AnyElement {
    let all = view.host.store(cx).settings.search_engines();
    let ids: Vec<String> = all.iter().map(|e| e.id.clone()).collect();
    let offered = logic::offered_engines(&ids, &view.steps.engine);
    let engine_url = |id: &str| {
        all.iter()
            .find(|e| e.id == id)
            .map(|e| format!("https://{}", bay_core::input::engines::engine_host(&e.url)))
    };
    let current = all.iter().find(|e| e.id == view.steps.engine).cloned();
    let mut tiles = Vec::new();
    for id in &offered {
        let Some(e) = all.iter().find(|e| e.id == *id) else {
            continue;
        };
        let url = engine_url(id).unwrap_or_default();
        let picture = favicon(view, colors, &url, 22., cx);
        let selected = *id == view.steps.engine;
        let id = id.clone();
        tiles.push(
            select_tile(
                colors,
                SharedString::from(format!("engine-{id}")),
                &e.name,
                selected,
                (QUARTER_TILE, 60.),
                true,
                picture,
            )
            .role(gpui::Role::RadioButton)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.steps.engine = id.clone();
                cx.notify();
            }))
            .into_any_element(),
        );
    }
    let typed = div()
        .flex()
        .gap(px(6.))
        .children(TYPED.map(|(value, title, subtitle, _)| {
            div()
                .flex_1()
                .min_w_0()
                .child(
                    check_row(
                        colors,
                        SharedString::from(format!("typed-{value}")),
                        None,
                        title,
                        subtitle,
                        view.steps.typed == value,
                        false,
                    )
                    .role(gpui::Role::RadioButton)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.steps.typed = value.to_owned();
                        cx.notify();
                    })),
                )
                .into_any_element()
        }));
    let content = vec![
        step_title(
            colors,
            "Search with what?",
            Some("For anything you type that isn't a website."),
        ),
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().flex().flex_wrap().gap(px(8.)).children(tiles))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(section_label(colors, "When you type a single word:"))
                    .child(typed),
            )
            .into_any_element(),
    ];
    let github = favicon(view, colors, "https://github.com", 14., cx);
    let engine_icon = match current.as_ref().and_then(|e| engine_url(&e.id)) {
        Some(url) => favicon(view, colors, &url, 14., cx),
        None => Icon::new("magnifyingglass")
            .size(11.)
            .color(colors.subtitle)
            .into_any_element(),
    };
    let website = view.steps.typed == "website";
    let site = result_row(colors, github, "github.com", "Open", website);
    let search = result_row(
        colors,
        engine_icon,
        "github",
        &format!(
            "Search {}",
            current.as_ref().map_or("the web", |e| e.name.as_str())
        ),
        !website,
    );
    let preview = div()
        .w(px(300.))
        .p(px(8.))
        .gap(px(4.))
        .rounded(px(14.))
        .bg(colors.card)
        .border(px(1.))
        .border_color(colors.row_border)
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(36.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    Icon::new("magnifyingglass")
                        .size(12.)
                        .color(colors.subtitle),
                )
                .child(
                    div()
                        .text_size(px(15.))
                        .text_color(colors.title)
                        .child("github"),
                )
                .child(div().w(px(1.5)).h(px(17.)).bg(colors.title)),
        )
        .child(div().h(px(1.)).mb(px(4.)).bg(colors.separator))
        .children(if website {
            [site, search]
        } else {
            [search, site]
        })
        .into_any_element();
    let actions = actions(colors, view.state.step, "Continue", None, true, cx);
    step_layout(colors, view.state.step, content, actions, preview)
}

fn result_row(
    colors: &Colors,
    icon: AnyElement,
    title: &str,
    detail: &str,
    highlighted: bool,
) -> AnyElement {
    div()
        .h(px(34.))
        .px(px(10.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .when(highlighted, |d| d.bg(colors.button))
        .child(icon)
        .child(
            div()
                .flex_1()
                .text_size(px(13.))
                .when(highlighted, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(colors.title)
                .child(text(title)),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(colors.subtitle)
                .child(text(detail)),
        )
        .into_any_element()
}

// MARK: Pinned tabs

fn pinned(view: &mut OnboardingView, colors: &Colors, cx: &mut Cx) -> AnyElement {
    let selected = view.steps.sites.clone();
    let mut tiles = Vec::new();
    for (id, title, url) in PINNABLE_SITES {
        let picture = favicon(view, colors, url, 22., cx);
        tiles.push(
            select_tile(
                colors,
                SharedString::from(format!("site-{id}")),
                title,
                selected.iter().any(|s| s == id),
                (80., 70.),
                false,
                picture,
            )
            .role(gpui::Role::CheckBox)
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(&mut this.steps.sites, id);
                cx.notify();
            }))
            .into_any_element(),
        );
    }
    let content = vec![
        step_title(
            colors,
            "Keep your favorite apps handy",
            Some("Pin important apps so they're always available when you open Bay."),
        ),
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .children(tiles)
            .into_any_element(),
    ];
    let chosen: Vec<&str> = PINNABLE_SITES
        .iter()
        .filter(|(id, ..)| selected.iter().any(|s| s == id))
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
                .bg(colors.button)
                .child(favicon(view, colors, url, 18., cx))
                .into_any_element(),
            None => cell
                .border(px(1.))
                .border_dashed()
                .border_color(colors.row_border)
                .into_any_element(),
        });
    }
    let preview = div()
        .w(px(236.))
        .p(px(14.))
        .rounded(px(14.))
        .bg(colors.row)
        .border(px(1.))
        .border_color(colors.row_border)
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(traffic_lights(9., 6.))
        .child(div().flex().flex_wrap().gap(px(6.)).children(cells))
        .child(div().h(px(1.)).bg(colors.separator))
        .children([0.7, 0.5, 0.6].map(|w| {
            div()
                .h(px(22.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .size(px(12.))
                        .rounded(px(3.))
                        .bg(colors.progress_track),
                )
                .child(
                    div()
                        .h(px(6.))
                        .w(relative(w))
                        .rounded(px(3.))
                        .bg(colors.progress_track),
                )
        }))
        .into_any_element();
    let title = logic::pinned_titles(selected.len()).0;
    let actions = actions(colors, view.state.step, &title, None, true, cx);
    step_layout(colors, view.state.step, content, actions, preview)
}

// MARK: Privacy

fn privacy(view: &mut OnboardingView, colors: &Colors, cx: &mut Cx) -> AnyElement {
    let on = view.steps.share;
    let content = vec![
        step_title(colors, logic::SHARING_TITLE, Some(logic::SHARING_SUBTITLE)),
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                check_row(
                    colors,
                    "share",
                    Some("stethoscope"),
                    logic::SHARING_TOGGLE,
                    logic::SHARING_ROW,
                    on,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.steps.share = !this.steps.share;
                    cx.notify();
                })),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(colors.footnote)
                    .child(logic::SHARING_FOOTNOTE),
            )
            .into_any_element(),
    ];
    let actions = actions(colors, view.state.step, "Continue", None, true, cx);
    step_layout(
        colors,
        view.state.step,
        content,
        actions,
        receipt(colors, on),
    )
}

const SENT: [&str; 4] = [
    "Crash reports",
    "Error types",
    "Feature counts",
    "Speed and memory",
];
const NEVER: [&str; 4] = ["Sites you visit", "What you type", "Your tabs", "Your name"];

/// The receipt of what's sent and what never is (Receipt).
fn receipt(colors: &Colors, on: bool) -> AnyElement {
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
            .child(mono(11.).text_color(colors.title).child(text(label)))
            .child(
                mono(11.)
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(colors.steps)
                    .child(".".repeat(40)),
            )
            .child(mono(11.).text_color(colors.title).child(text(mark)))
    };
    let rule = || {
        div()
            .my(px(10.))
            .child(dashes(false, 1., colors.row_border))
    };
    let stamp = if on { color("#2F9E5B") } else { colors.steps };
    div()
        .rotate(gpui::radians(2_f32.to_radians()))
        .w(px(250.))
        .px(px(18.))
        .py(px(16.))
        .rounded(px(4.))
        .bg(colors.card)
        .border(px(1.))
        .border_color(colors.row_border)
        .flex()
        .flex_col()
        .child(
            mono(11.)
                .font_weight(gpui::FontWeight::BOLD)
                .flex()
                .justify_center()
                .text_color(colors.title)
                .child(super::tracked::label("BAY", 1.)),
        )
        .child(
            mono(9.5)
                .mt(px(3.))
                .flex()
                .justify_center()
                .text_color(colors.subtitle)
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
                        .text_color(colors.title)
                        .child("PERSONAL DATA"),
                )
                .child(
                    mono(11.)
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colors.title)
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

fn default_browser(view: &mut OnboardingView, colors: &Colors, cx: &mut Cx) -> AnyElement {
    let s = view.steps.clone();
    let default_on = s.is_default || s.set_default;
    let mut rows = vec![
        section_label(colors, "Recommended"),
        check_row(
            colors,
            "set-default",
            Some("globe"),
            "Set Bay as default browser",
            if s.is_default {
                "Bay is already your default browser"
            } else {
                "Open links and web pages in Bay by default"
            },
            default_on,
            s.is_default,
        )
        .when(!s.is_default, |d| {
            d.on_click(cx.listener(|this, _, _, cx| {
                this.steps.set_default = !this.steps.set_default;
                cx.notify();
            }))
        })
        .into_any_element(),
    ];
    if bay_platform::capabilities::CURRENT.mac_integration && !s.in_dock {
        rows.push(
            check_row(
                colors,
                "dock",
                Some("dock.rectangle"),
                "Add Bay to Dock",
                "Quick access to Bay whenever you need it",
                s.dock,
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.steps.dock = !this.steps.dock;
                cx.notify();
            }))
            .into_any_element(),
        );
    }
    rows.push(section_label(colors, "Optional"));
    if !s.is_default && s.set_default {
        rows.push(
            check_row(
                colors,
                "trial",
                Some("calendar"),
                "Check in after 7 days",
                "Show a reminder on New Tab. Your default won’t change.",
                s.check_in,
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.steps.check_in = !this.steps.check_in;
                cx.notify();
            }))
            .into_any_element(),
        );
    }
    rows.push(
        check_row(
            colors,
            "login",
            Some("power"),
            "Open Bay at login",
            "Automatically open Bay when you sign in",
            s.login,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.steps.login = !this.steps.login;
            cx.notify();
        }))
        .into_any_element(),
    );
    let content = vec![
        step_title(
            colors,
            "Make Bay your home",
            Some("Choose how Bay opens and where to find it."),
        ),
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows)
            .into_any_element(),
    ];
    let chip = |on: bool, icon: &str, label: &str| {
        div()
            .id(SharedString::from(label.to_owned()))
            .h(px(34.))
            .pl(px(12.))
            .pr(px(10.))
            .rounded(px(17.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(colors.row)
            .border(px(1.))
            .border_color(colors.row_border)
            .when(!on, |d| d.opacity(0.45))
            .child(Icon::new(icon).size(13.).color(colors.title))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(colors.title)
                    .child(text(label)),
            )
            .child(check_mark(colors, on, 16.))
    };
    let preview = div()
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
                .gap(px(8.))
                .child(chip(default_on, "globe", "Default browser"))
                .when(bay_platform::capabilities::CURRENT.mac_integration, |d| {
                    d.child(chip(s.dock || s.in_dock, "dock.rectangle", "In your Dock"))
                })
                .child(chip(s.login, "power", "Opens at login")),
        )
        .into_any_element();
    let actions = actions(colors, view.state.step, "Continue", None, true, cx);
    step_layout(colors, view.state.step, content, actions, preview)
}

// MARK: Welcome

fn outro(view: &mut OnboardingView, colors: &Colors, cx: &mut Cx) -> AnyElement {
    let lines = view.state.postcard_lines();
    let keys = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .children(SHORTCUTS.map(|(keys, label)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .min_w(px(38.))
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(6.))
                        .bg(colors.button)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(colors.title)
                        .child(keys),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(colors.subtitle)
                        .child(label),
                )
        }));
    let content = vec![
        step_title(
            colors,
            "Welcome to your new\nhome on the internet",
            Some("Everything you set up is saved. Change any of it later in Settings."),
        ),
        keys.into_any_element(),
    ];
    let mut actions = actions(
        colors,
        view.state.step,
        "Get Started",
        Some("arrow.right"),
        false,
        cx,
    );
    actions.push(
        secondary_button(colors, "tour", "Take the Tour", false)
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.tour_after = true;
                this.finish(cx);
            }))
            .into_any_element(),
    );
    step_layout(
        colors,
        view.state.step,
        content,
        actions,
        postcard(colors, &lines),
    )
}

/// The postcard of what you picked (Postcard).
fn postcard(colors: &Colors, lines: &[String]) -> AnyElement {
    let message = if lines.is_empty() {
        div()
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(colors.subtitle)
            .child("Glad you're here. Make yourself at home — your tabs, bookmarks and pins are ready.")
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(colors.subtitle)
                    .child("You picked:"),
            )
            .children(lines.iter().map(|line| {
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        div().w(px(10.)).h(px(15.)).flex().items_center().child(
                            Icon::new("checkmark")
                                .size(8.)
                                .weight(700)
                                .color(colors.title),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(colors.title)
                            .child(text(line.clone())),
                    )
            }))
    };
    div()
        .rotate(gpui::radians(-3_f32.to_radians()))
        .relative()
        .w(px(320.))
        .min_h(px(200.))
        .rounded(px(6.))
        .p(px(18.))
        .flex()
        .bg(colors.card)
        .border(px(1.))
        .border_color(colors.row_border)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(10.))
                .pr(px(14.))
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(gpui::FontWeight::LIGHT)
                        .italic()
                        .text_color(colors.title)
                        .child("Hello!"),
                )
                .child(message),
        )
        .child(div().w(px(1.)).flex_none().bg(colors.separator))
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
                        .child(dashed_frame(57., 1.5, colors.row_border)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .children((0..3).map(|_| div().h(px(1.)).bg(colors.separator))),
                ),
        )
        .child(
            div()
                .absolute()
                .right(px(50.))
                .top(px(52.))
                .size(px(44.))
                .rotate(gpui::radians(-12_f32.to_radians()))
                .rounded(px(22.))
                .border(px(1.))
                .border_color(colors.steps)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(6.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(colors.steps)
                .child("WELCOME"),
        )
        .into_any_element()
}
