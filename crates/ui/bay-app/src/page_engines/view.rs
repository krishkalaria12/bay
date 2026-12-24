//! Engine choice's views: the offer to play protected video in WebKit (PermissionPrompts.tsx EngineOfferPrompt) and the
//! mark on a WebKit tab's icon (TabIcon.tsx).

use bay_runtime::page_engines::OfferAnswer;
use bay_state::store::{CHROMIUM, WEBKIT, engine_name, engine_symbol, protected_video_site};
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, prelude::*, px};

use crate::app::Shell;
use crate::card::ToolbarGeometry;
use crate::prompts::view::{Side, icon_tile, popover, popover_row, prompt_body, prompt_button};
use crate::window::BrowserWindow;

const OFFER_WIDTH: f32 = 340.;

/// "Play <host> in WebKit?" under the address, while the tab's page offers it.
pub fn offer(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    geometry: &ToolbarGeometry,
    width: f32,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.read(cx);
    let facts = shell.page_facts(tab_id);
    let left = geometry.url_left.min(width - OFFER_WIDTH - 8.).max(8.);
    if let Some(url) = &facts.forbidden_url
        && !facts.crashed
        && !facts.unresponsive
        && facts.blocked_page.is_none()
        && !shell.store.live.get(tab_id).is_some_and(|l| l.is_loading)
        && shell
            .store
            .engine_switch_for(tab_id)
            .is_some_and(|s| s.other == WEBKIT)
    {
        let action = |choice: Recovery| {
            let (shell, tab, url) = (view.shell.clone(), tab_id.to_owned(), url.clone());
            move |cx: &mut gpui::App| {
                shell.update(cx, |s, cx| {
                    if s.page_facts(&tab).forbidden_url.as_ref() != Some(&url)
                        || s.store.shown_address(&tab) != url
                    {
                        return;
                    }
                    s.page_facts_mut(&tab).forbidden_url = None;
                    match choice {
                        Recovery::Dismiss => {}
                        Recovery::Retry => {
                            if s.nonprivate_tab(&tab).is_some() {
                                crate::diagnostics::hit("http_forbidden_retries");
                            }
                            s.tab_command(&tab, "reload");
                        }
                        Recovery::WebKit => {
                            if s.nonprivate_tab(&tab).is_some() {
                                crate::diagnostics::hit("http_forbidden_engine_switches");
                            }
                            super::reopen_in(&tab, WEBKIT);
                        }
                    }
                    cx.notify();
                });
            }
        };
        let body = prompt_body(
            theme,
            vec![icon_tile(theme, "globe").into_any_element()],
            "The site declined this request (403)",
            Some("You can try again or open this tab in WebKit, Safari’s browser engine."),
            None,
            vec![
                prompt_button(
                    theme,
                    "http-dismiss",
                    "Dismiss",
                    false,
                    action(Recovery::Dismiss),
                ),
                prompt_button(
                    theme,
                    "http-webkit",
                    "Open in WebKit",
                    false,
                    action(Recovery::WebKit),
                ),
                prompt_button(
                    theme,
                    "http-retry",
                    "Try Again",
                    true,
                    action(Recovery::Retry),
                ),
            ],
        );
        return Some(popover(
            theme,
            format!("http-forbidden:{tab_id}"),
            OFFER_WIDTH,
            Side::Left(left),
            4.,
            body,
        ));
    }
    let host = facts.engine_offer.clone()?;
    let answer = |answer: OfferAnswer| {
        let tab = tab_id.to_owned();
        move |_: &mut gpui::App| super::answer_offer(&tab, answer)
    };
    let body = prompt_body(
        theme,
        vec![icon_tile(theme, "play.rectangle").into_any_element()],
        &format!("Play {host} in WebKit?"),
        Some("This site's protected video doesn't play in Chromium."),
        None,
        vec![
            prompt_button(
                theme,
                "engine-offer-stay",
                "Stay on Page",
                false,
                answer(OfferAnswer::Stay),
            ),
            prompt_button(
                theme,
                "engine-offer-open",
                "Open in WebKit",
                true,
                answer(OfferAnswer::Open),
            ),
        ],
    );
    let card = div()
        .pb(px(4.))
        .child(body)
        .child(crate::site::popover::separator(theme))
        .child(popover_row(
            theme,
            0,
            "nosign",
            "Don't Ask Again for This Site",
            answer(OfferAnswer::Never),
        ));
    Some(popover(
        theme,
        format!("engine-offer:{tab_id}"),
        OFFER_WIDTH,
        Side::Left(left),
        4.,
        card,
    ))
}

#[derive(Clone, Copy)]
enum Recovery {
    Dismiss,
    Retry,
    WebKit,
}

/// The engine's mark at a tab icon's bottom right, on a tab whose page runs in the engine other pages don't open in
/// (TabIcon.tsx EngineMark): a circle holding the engine's symbol. Icons under 14 points have none.
pub fn mark(shell: &Shell, theme: &Theme, tab_id: &str, size: f32) -> Option<Div> {
    if size < 14. {
        return None;
    }
    let engine = shell.store.engine_mark(tab_id)?;
    let side = (size * 0.6).round();
    Some(
        div()
            .absolute()
            .right(px(-side / 3.))
            .bottom(px(-side / 3.))
            .size(px(side))
            .rounded_full()
            .bg(color(if theme.dark { "#2C2C2E" } else { "#FFFFFF" }))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(engine_symbol(&engine))
                    .size(side - 3.)
                    .weight(600)
                    .color(color(&theme.icon)),
            ),
    )
}

/// WebKit's explanation replaces extension tiles on its pages (SiteControls.tsx ProtectedMedia).
pub fn protected_media(
    shell: &gpui::Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    url: &str,
) -> AnyElement {
    let streaming = protected_video_site(url);
    let host = bay_runtime::site::controls::host_of(
        bay_runtime::site::controls::origin_of(url).as_deref(),
    );
    let why = if streaming {
        format!(
            "{} plays with Safari's engine, which has the DRM it needs.",
            host.trim_start_matches("www.")
        )
    } else {
        "This page runs in WebKit, Safari's engine.".to_owned()
    };
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    let mut body = div()
        .flex()
        .flex_col()
        .child(crate::site::popover::heading(
            theme,
            if streaming {
                "Protected Media"
            } else {
                "WebKit"
            },
            17.,
        ))
        .child(
            div()
                .px(px(14.))
                .pb(px(5.))
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(color(&theme.text_primary))
                .child(format!("{why} Here, that means:")),
        );
    for (id, icon, title) in [
        (
            "webkit-sign-in",
            "person.crop.circle",
            "You sign in here once",
        ),
        (
            "webkit-extensions",
            "puzzlepiece.extension",
            "Extensions don't run here",
        ),
        ("webkit-devtools", "hammer", "DevTools don't open here"),
    ] {
        body = body.child(crate::site::popover::row(id, title).icon(icon).build(theme));
    }
    body.child(
        div()
            .id("webkit-learn-more")
            .px(px(14.))
            .pt(px(5.))
            .text_size(px(12.))
            .text_color(color(&theme.text_secondary))
            .child("Learn more")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                crate::site::close(&tab, cx);
                crate::settings_host::open(&shell, Some("engines"), None, cx);
            }),
    )
    .into_any_element()
}

/// The engine and site's rule, with the same choices as a tab's menu (SiteControls.tsx EngineRow).
pub fn engine_row(
    shell: &gpui::Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let switch = shell.read(cx).store.engine_switch_for(tab_id)?;
    let detail = switch
        .rule
        .as_ref()
        .map(|_| format!("Always, for {}", switch.site));
    let title = format!("Opens in {}", engine_name(&switch.engine));
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    Some(
        crate::site::popover::row("site-engine", &title)
            .icon(engine_symbol(&switch.engine))
            .detail(detail.as_deref())
            .accessory(Some(
                Icon::new("chevron.up.chevron.down")
                    .size(10.)
                    .color(color(&theme.text_secondary))
                    .into_any_element(),
            ))
            .acts(true)
            .build(theme)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let mut items = vec![
                    MenuItem::action("reopen", super::reopen_title(&switch.other))
                        .symbol(engine_symbol(&switch.other)),
                    MenuItem::separator(),
                ];
                for engine in [CHROMIUM, WEBKIT] {
                    items.push(
                        MenuItem::action(
                            format!("always:{engine}"),
                            format!("Always Open {} in {}", switch.site, engine_name(engine)),
                        )
                        .checked(switch.rule.as_deref() == Some(engine)),
                    );
                }
                if switch.rule.is_some() {
                    items.extend([
                        MenuItem::separator(),
                        MenuItem::action("forget", "Remove Site Rule"),
                    ]);
                }
                let Some((original_window, original_url)) = shell
                    .read(cx)
                    .store
                    .tabs
                    .get(&tab)
                    .map(|t| (t.window_id.clone(), t.url.clone()))
                else {
                    return;
                };
                let (weak, tab, switch) = (shell.downgrade(), tab.clone(), switch.clone());
                crate::platform::menus::show(window, items, cx, move |answer, cx| {
                    let Some(shell) = weak.upgrade() else { return };
                    if !shell
                        .read(cx)
                        .store
                        .tabs
                        .get(&tab)
                        .is_some_and(|t| t.window_id == original_window && t.url == original_url)
                    {
                        return;
                    };
                    let Ok(Some(choice)) = answer else {
                        return;
                    };
                    crate::site::close(&tab, cx);
                    match choice.as_str() {
                        "reopen" => super::reopen_in(&tab, &switch.other),
                        "always:chromium" => super::always_open_in(&tab, CHROMIUM),
                        "always:webkit" => super::always_open_in(&tab, WEBKIT),
                        "forget" => crate::app::update_store(&shell, cx, |b| {
                            b.set_site_rule(&switch.site, None, None)
                        }),
                        _ => {}
                    }
                });
            })
            .into_any_element(),
    )
}
