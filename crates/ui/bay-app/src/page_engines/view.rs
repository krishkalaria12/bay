//! Engine choice's views: the offer to play protected video in WebKit (PermissionPrompts.tsx EngineOfferPrompt) and the
//! mark on a WebKit tab's icon (TabIcon.tsx).

use bay_runtime::page_engines::OfferAnswer;
use bay_state::store::{CHROMIUM, WEBKIT, engine_name, engine_symbol, protected_video_site};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::ui::{
    MenuRow, Question, SurfaceRole, icon_tile, ink, panel_heading, solid_look, text,
};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, prelude::*, px};

use crate::app::Shell;
use crate::card::ToolbarGeometry;
use crate::prompts::view as prompt;
use crate::window::BrowserWindow;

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
    let look = &solid_look(SurfaceRole::Popover, theme);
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
                            s.tab_command(&tab, "reload");
                        }
                        Recovery::WebKit => {
                            super::reopen_in(&tab, WEBKIT);
                        }
                    }
                    cx.notify();
                });
            }
        };
        let body = Question::new("The site declined this request (403)", look)
            .icon(icon_tile(&look.roles, "globe"))
            .message("You can try again or open this tab in WebKit, Safari’s browser engine.")
            .answer(prompt::answer(
                "http-webkit",
                "Open in WebKit",
                look,
                action(Recovery::WebKit),
            ))
            .answer(prompt::main_answer(
                "http-retry",
                "Try Again",
                look,
                action(Recovery::Retry),
            ))
            .on_close(prompt::clicked(action(Recovery::Dismiss)));
        return Some(prompt::under_address(
            look,
            format!("http-forbidden:{tab_id}"),
            geometry.url_left,
            width,
            action(Recovery::Dismiss),
            body,
        ));
    }
    let host = facts.engine_offer.clone()?;
    let answer = |answer: OfferAnswer| {
        let tab = tab_id.to_owned();
        move |_: &mut gpui::App| super::answer_offer(&tab, answer)
    };
    let body = Question::new(format!("Try {host} in WebKit?"), look)
        .icon(icon_tile(&look.roles, "play.rectangle"))
        .message("Protected video couldn’t start in Chromium. WebKit can play it if the site supports FairPlay.")
        .lead(Some(
            prompt::answer(
                "engine-offer-never",
                "Don’t Ask Again",
                look,
                answer(OfferAnswer::Never),
            )
            .tip("Don’t ask again for this site"),
        ))
        .answer(prompt::answer(
            "engine-offer-stay",
            "Not Now",
            look,
            answer(OfferAnswer::Stay),
        ))
        .answer(prompt::main_answer(
            "engine-offer-open",
            "Open in WebKit",
            look,
            answer(OfferAnswer::Open),
        ))
        .on_close(prompt::clicked(answer(OfferAnswer::Stay)));
    Some(prompt::under_address(
        look,
        format!("engine-offer:{tab_id}"),
        geometry.url_left,
        width,
        answer(OfferAnswer::Stay),
        body,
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
            .bg(color(&theme.panel))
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
    r: &Roles,
    tab_id: &str,
    url: &str,
) -> AnyElement {
    let streaming = protected_video_site(url);
    let host = bay_runtime::site::controls::host_of(
        bay_runtime::site::controls::origin_of(url).as_deref(),
    );
    let why = if streaming {
        format!(
            "{} opens in WebKit so it can use FairPlay for protected video.",
            host.trim_start_matches("www.")
        )
    } else {
        "This page runs in WebKit, Safari’s engine.".to_owned()
    };
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    let title = if streaming {
        "Protected media"
    } else {
        "WebKit"
    };
    let mut body = div()
        .flex()
        .flex_col()
        .child(panel_heading(r, title, None))
        .child(
            text(TextRole::Body, r.text, why)
                .px(px(space::SMALL))
                .pb(px(space::TIGHT)),
        );
    for (id, icon, title) in [
        (
            "webkit-sign-in",
            "person.crop.circle",
            "You may need to sign in again",
        ),
        (
            "webkit-extensions",
            "puzzlepiece.extension",
            "Extensions don’t run here",
        ),
        ("webkit-devtools", "hammer", "DevTools don’t open here"),
    ] {
        body = body.child(MenuRow::new(id, title, r).icon(icon).words());
    }
    body.child(
        MenuRow::new("webkit-learn-more", "Learn More", r)
            .icon("info.circle")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                crate::site::close(&tab, cx);
                crate::settings_host::open(&shell, Some("engines"), None, cx);
            }),
    )
    .into_any_element()
}

/// Some players give up at a capability check, before any media starts. Keep recovery
/// available on demand without showing a prompt or navigating on that evidence alone.
pub fn playback_help(
    shell: &gpui::Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let s = shell.read(cx);
    if !s.page_facts(tab_id).protected_video_refused || s.store.tab_engine_str(tab_id) != CHROMIUM {
        return None;
    }
    let switch = s.store.engine_switch_for(tab_id).is_some();
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    let title = if switch {
        "Try Video in WebKit"
    } else {
        "Check Widevine in Settings"
    };
    Some(
        MenuRow::new("site-protected-video", title, r)
            .icon("play.rectangle")
            .under("Chromium declined a protected video format")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                crate::site::close(&tab, cx);
                if switch {
                    super::reopen_in(&tab, WEBKIT);
                } else {
                    crate::settings_host::open(&shell, Some("widevine"), None, cx);
                }
            })
            .into_any_element(),
    )
}

/// The engine and site's rule, with the same choices as a tab's menu (SiteControls.tsx EngineRow).
pub fn engine_row(
    shell: &gpui::Entity<Shell>,
    r: &Roles,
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
        MenuRow::new("site-engine", title, r)
            .icon(engine_symbol(&switch.engine))
            .when_some(detail, MenuRow::under)
            .control(
                Icon::new("chevron.up.chevron.down")
                    .size(TextRole::Badge.size())
                    .color(ink(r.icon)),
            )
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
