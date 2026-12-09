//! The players: the sidebar's, for media playing out of sight (SidebarPlayer.tsx); a favorite's, in its hover card
//! (HoverPlayer.tsx, MiniPlayer.tsx); and the window's Media Tabs, behind the sidebar player's +N (SessionList.tsx).

use std::sync::Arc;

use bay_core::input::url::host_of;
use bay_runtime::media::player::session_list_frame;
use bay_runtime::media::state::SessionList;
use bay_runtime::media::{
    MINI_PLAYER_ART, MINI_PLAYER_CONTROLS_WIDTH, MINI_PLAYER_HEIGHT, MINI_PLAYER_INSET,
    MINI_PLAYER_TEXT_X, MINI_PLAYER_WIDTH, MediaCommand, SIDEBAR_PLAYER_HEIGHT, SKIP_SECONDS,
    Session, media_tokens,
};
use bay_state::model::Tab;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Entity, FontWeight, Image,
    SharedString, Stateful, div, img, prelude::*, px, rgba,
};

use super::marquee::{Line, marquee};
use super::popover::{Kind, MediaPopover, Panel};
use super::{kit, seek};
use crate::app::Shell;
use crate::window::BrowserWindow;

/// The hover player's size.
pub const HOVER_SIZE: (f32, f32) = (MINI_PLAYER_WIDTH as f32, MINI_PLAYER_HEIGHT as f32);

/// A tab's session as a player shows it.
struct Shown {
    tab: Tab,
    session: Session,
    artwork: Option<Arc<Image>>,
    now: f64,
}

fn shown(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) -> Option<Shown> {
    shell.update(cx, |shell, _| {
        let tab = shell.store.tabs.get(tab_id)?.clone();
        let session = shell.media.state.sessions.get(tab_id)?.clone();
        let artwork = session.now.artwork.as_deref().and_then(|url| {
            super::want_artwork(shell, tab_id, url);
            shell.media.artwork(tab_id, url)
        });
        Some(Shown {
            tab,
            session,
            artwork,
            now: shell.store.now(),
        })
    })
}

/// A click that asks something of the shell about a tab.
fn ask(
    shell: &Entity<Shell>,
    tab_id: &str,
    run: impl Fn(&mut Shell, &str) + 'static,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    move |_, _, cx| {
        cx.stop_propagation();
        shell.update(cx, |shell, cx| {
            run(shell, &tab);
            shell.changed(cx);
        });
    }
}

/// The artwork in its square, or the tab's icon (its size, and how faint it is).
fn art(
    shell: &Entity<Shell>,
    s: &Shown,
    side: f32,
    (icon, faint): (f32, f32),
    theme: &Theme,
    cx: &mut App,
) -> Div {
    let frame = div()
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .overflow_hidden()
        .bg(color(media_tokens(theme.dark).art_placeholder));
    match &s.artwork {
        Some(image) => {
            let image = img(image.clone())
                .size(px(side))
                .rounded(px(6.))
                .object_fit(gpui::ObjectFit::Cover);
            if side == MINI_PLAYER_ART as f32 {
                frame.child(image.with_animation(
                    SharedString::from(format!(
                        "artwork:{}:{}",
                        s.tab.id,
                        s.session.now.artwork.as_deref().unwrap_or_default()
                    )),
                    Animation::new(std::time::Duration::from_millis(200)).with_easing(|t| {
                        if t < 0.5 {
                            2. * t * t
                        } else {
                            1. - (-2. * t + 2.).powi(2) / 2.
                        }
                    }),
                    |image, t| image.opacity(t),
                ))
            } else {
                frame.child(image)
            }
        }
        None => frame.child(
            div()
                .opacity(faint)
                .child(kit::tab_icon(shell, &s.tab.id, icon, theme, cx)),
        ),
    }
}

/// A control's symbol, its name, and what it does to the tab.
type Control = (&'static str, &'static str, fn(&mut Shell, &str));

/// Back, play or pause, and on: the track's own controls when the page has them, else fifteen seconds each way.
fn transport(session: &Session) -> [Control; 3] {
    let tracks = session.has_track_controls();
    let playing = session.is_playing();
    [
        if tracks {
            ("backward", "Play Previous Track", |s, t| {
                super::send(s, t, MediaCommand::Previous)
            })
        } else {
            ("gobackward.15", "Skip back 15 seconds", |s, t| {
                super::skip(s, t, -SKIP_SECONDS)
            })
        },
        (
            if playing { "pause.fill" } else { "play.fill" },
            if playing { "Pause" } else { "Play" },
            |s, t| super::send(s, t, MediaCommand::Toggle),
        ),
        if tracks {
            ("forward", "Play Next Track", |s, t| {
                super::send(s, t, MediaCommand::Next)
            })
        } else {
            ("goforward.15", "Skip ahead 15 seconds", |s, t| {
                super::skip(s, t, SKIP_SECONDS)
            })
        },
    ]
}

// MARK: The sidebar's player

/// The sidebar's player and the room it takes over the footer, while something plays out of sight.
pub fn sidebar_player(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> Option<(f32, AnyElement)> {
    let shell = view.shell.clone();
    let window_id = view.id.clone();
    let (tab_id, count) = shell.update(cx, |shell, _| {
        let state = &shell.media.state;
        // Usually nothing plays: no walk over the tabs.
        if state.sessions.is_empty() {
            return None;
        }
        let current = shell.media.player.get(&window_id);
        let next = state.sidebar_player_tab(&shell.store, &window_id, current.map(String::as_str));
        let count = state.media_tabs_for_window(&shell.store, &window_id).len();
        match &next {
            Some(tab) => shell.media.player.insert(window_id.clone(), tab.clone()),
            None => shell.media.player.remove(&window_id),
        };
        next.map(|tab| (tab, count))
    })?;
    let s = shown(&shell, &tab_id, cx)?;
    if s.session.is_playing() || s.session.now.live {
        seek::tick(&view.id, 1000, cx);
    }
    let tokens = media_tokens(theme.dark);
    let (fill, stroke) = if theme.dark {
        (rgba(0xFFFFFF1A), rgba(0xFFFFFF1A))
    } else {
        (rgba(0x0000000D), rgba(0x0000001A))
    };
    let title = s.session.title_or(&s.tab.title).to_owned();
    let subtitle = if s.session.now.artist.is_empty() {
        host_of(&s.tab.url)
    } else {
        s.session.now.artist.clone()
    };
    let words = div()
        .id("player-title")
        .flex_1()
        .min_w_0()
        .ml(px(8.))
        .child(
            div()
                .text_size(px(12.))
                .child(crate::site::fade_text(title))
                .h(px(16.))
                .line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_primary)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(14.))
                .when(s.tab.muted, |d| {
                    d.child(
                        div().w(px(13.)).flex_none().child(
                            Icon::new("speaker.slash.fill")
                                .size(9.)
                                .color(color(&theme.text_secondary)),
                        ),
                    )
                })
                .child(
                    div()
                        .text_size(px(11.))
                        .child(crate::site::fade_text(subtitle))
                        .h(px(14.))
                        .min_w_0()
                        .flex_1()
                        .line_height(px(14.))
                        .text_color(color(&theme.text_secondary)),
                ),
        )
        .on_click(ask(&shell, &tab_id, super::go_to_tab));
    let tracks = s.session.has_track_controls();
    let buttons = transport(&s.session)
        .into_iter()
        .enumerate()
        .map(|(i, (symbol, name, run))| {
            let (symbol, size) = match i {
                1 => (symbol.to_owned(), 16.),
                _ if tracks => (format!("{symbol}.fill"), 13.),
                _ => (symbol.to_owned(), 15.),
            };
            kit::icon_button(format!("player-{i}"), &symbol, size, 24., 6., name, theme)
                .on_click(ask(&shell, &tab_id, run))
        });
    let place = div().flex().flex_1().min_w_0().ml(px(6.));
    let place = if s.session.now.live {
        place.child(seek::live_label(
            &shell, &tab_id, &s.session, s.now, 11., &tokens,
        ))
    } else if let Some(duration) = s.session.now.duration.filter(|d| *d > 0.) {
        place.child(seek::seek_bar(
            &shell,
            format!("seek-side:{}:{tab_id}", view.id),
            &tab_id,
            s.session.position_at(s.now) / duration,
            (12., 3.),
            &tokens,
        ))
    } else {
        place
    };
    let body = div()
        .id("sidebar-player")
        .absolute()
        .left_0()
        .right(px(8.))
        .top(px(8.))
        .h(px(SIDEBAR_PLAYER_HEIGHT as f32 - 8.))
        .px(px(7.))
        .pt(px(7.))
        .rounded(px(12.))
        .bg(fill)
        .border(px(0.5))
        .border_color(stroke)
        .role(gpui::Role::Group)
        .aria_label("Now Playing")
        .child(
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .child(
                    div()
                        .id("player-art")
                        .flex_none()
                        .tooltip(bay_widgets::tooltip("Back to Tab"))
                        .child(art(&shell, &s, 32., (18., 1.), theme, cx))
                        .on_click(ask(&shell, &tab_id, super::go_to_tab)),
                )
                .child(words),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(24.))
                .mt(px(4.))
                .ml(px(-4.))
                .children(buttons)
                .child(place)
                .when(count > 1, |d| d.child(more_button(view, theme, count))),
        );
    let muted = s.tab.muted;
    let corners = div()
        .absolute()
        .top_0()
        .right_0()
        .flex()
        .gap(px(3.))
        .invisible()
        .group_hover("sidebar-player", |d| d.visible())
        .child(
            corner_button(
                "player-mute",
                if muted {
                    "speaker.wave.2.fill"
                } else {
                    "speaker.slash.fill"
                },
                if muted { "Unmute Site" } else { "Mute Site" },
                theme,
            )
            .on_click(ask(&shell, &tab_id, super::toggle_site_mute)),
        )
        .child(
            corner_button("player-close", "xmark", "Close Player", theme).on_click(ask(
                &shell,
                &tab_id,
                |s, t| s.media.state.dismiss(t),
            )),
        );
    let inset = crate::window::layout::SIDEBAR_INSET;
    let player = div()
        .id("sidebar-player-area")
        .group("sidebar-player")
        .absolute()
        .left(px(inset))
        // The corner buttons stand out of the player by 8.
        .right(px(inset - 8.))
        .h(px(SIDEBAR_PLAYER_HEIGHT as f32))
        .child(body)
        .child(corners)
        .into_any_element();
    Some((SIDEBAR_PLAYER_HEIGHT as f32, player))
}

fn corner_button(
    id: &'static str,
    symbol: &str,
    name: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .group("player-corner")
        .relative()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color(&theme.panel))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32 * 0.5),
            offset: gpui::point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        }])
        .role(gpui::Role::Button)
        .aria_label(name)
        .tooltip(bay_widgets::tooltip(name))
        .child(
            div().group_hover("player-corner", |d| d.invisible()).child(
                Icon::new(symbol)
                    .size(13.)
                    .weight(700)
                    .color(color(&theme.text_secondary)),
            ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .invisible()
                .group_hover("player-corner", |d| d.visible())
                .child(
                    Icon::new(symbol)
                        .size(13.)
                        .weight(700)
                        .color(color(&theme.text_primary)),
                ),
        )
}

/// +N: the window's other media tabs.
fn more_button(view: &BrowserWindow, theme: &Theme, count: usize) -> Stateful<Div> {
    let (shell, window) = (view.shell.clone(), view.id.clone());
    let name = format!("Show all {count} media tabs");
    div()
        .id("player-more")
        .relative()
        .h(px(24.))
        .min_w(px(28.))
        .px(px(5.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(11.))
        .line_height(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_secondary))
        .hover(|d| d.bg(color(&theme.toolbar_hover)))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(name.clone()))
        .tooltip(bay_widgets::tooltip(name))
        .child(SharedString::from(format!("+{}", count - 1)))
        .child(kit::keep_frame(format!("more:{}", view.id)))
        .on_click(move |_, _, cx| {
            shell.update(cx, |shell, cx| {
                toggle_session_list(shell, &window);
                shell.changed(cx);
            });
        })
}

// MARK: The hover player

/// A favorite's card while its page has a session: its mini player, when it has one to show.
pub fn hover_player(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.clone();
    let shows = {
        let s = shell.read(cx);
        s.media.state.shows_mini_player(&s.store, tab_id)
    };
    let s = shows.then(|| shown(&shell, tab_id, cx)).flatten()?;
    if s.session.is_playing() || s.session.now.live {
        seek::tick(&view.id, 500, cx);
    }
    let tokens = media_tokens(theme.dark);
    let (inset, art_side) = (MINI_PLAYER_INSET as f32, MINI_PLAYER_ART as f32);
    let text_x = MINI_PLAYER_TEXT_X as f32;
    let controls_x = (MINI_PLAYER_WIDTH - MINI_PLAYER_INSET - MINI_PLAYER_CONTROLS_WIDTH) as f32;
    let text_width = controls_x - 8. - text_x;
    let artist = if s.session.now.artist.is_empty() {
        host_of(&s.tab.url)
    } else {
        s.session.now.artist.clone()
    };
    let lines = vec![
        Line {
            text: s.session.title_or(&s.tab.title).to_owned(),
            size: 13.,
            weight: FontWeight::SEMIBOLD,
            color: color(tokens.label),
            top: 0.,
            height: 18.,
        },
        Line {
            text: artist,
            size: 11.,
            weight: FontWeight::NORMAL,
            color: color(tokens.secondary),
            top: 20.,
            height: 16.,
        },
    ];
    let cover = div()
        .id("mini-art")
        .group("mini-art")
        .relative()
        .size(px(art_side))
        .tooltip(bay_widgets::tooltip("Back to Tab"))
        .child(art(&shell, &s, art_side, (24., 0.5), theme, cx))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .bg(rgba(0x00000080))
                .invisible()
                .group_hover("mini-art", |d| d.visible())
                .child(
                    Icon::new("arrow.up.left")
                        .size(16.)
                        .weight(600)
                        .color(rgba(0xFFFFFFFF)),
                ),
        )
        .on_click({
            let tab = tab_id.to_owned();
            cx.listener(move |this, _, _, cx| {
                this.dismiss_hover(cx);
                let window = this.id.clone();
                let tab = tab.clone();
                this.shell.update(cx, |shell, cx| {
                    shell.store.activate(&tab, Some(&window));
                    shell.changed(cx);
                });
            })
        });
    let unmute = s.tab.muted.then(|| {
        div()
            .id("mini-unmute")
            .absolute()
            .right(px(-5.))
            .bottom(px(-5.))
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(color(tokens.background))
            .occlude()
            .role(gpui::Role::Button)
            .tooltip(bay_widgets::tooltip("Unmute Site"))
            .child(
                Icon::new("speaker.slash.fill")
                    .size(10.)
                    .color(color(tokens.label)),
            )
            .on_click(ask(&shell, tab_id, super::toggle_site_mute))
    });
    let tracks = s.session.has_track_controls();
    let buttons: Vec<_> = transport(&s.session)
        .into_iter()
        .zip([(0., 16.), (32., 24.), (72., 16.)])
        .enumerate()
        .map(|(i, ((symbol, name, run), (x, width)))| {
            let (symbol, size) = match i {
                1 => (symbol.to_owned(), 24.),
                _ if tracks => (format!("{symbol}.end.fill"), 14.),
                _ => (symbol.to_owned(), 15.),
            };
            let side = f32::max(width, size + 4.);
            div()
                .id(("mini-transport", i))
                .absolute()
                .left(px(controls_x + x - (side - width) / 2.))
                .top(px(9.))
                .w(px(side))
                .h(px(38.))
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.6)
                .hover(|d| d.opacity(1.))
                .active(|d| d.opacity(0.45))
                .role(gpui::Role::Button)
                .aria_label(name)
                .tooltip(bay_widgets::tooltip(name))
                .child(Icon::new(symbol).size(size).color(color(tokens.label)))
                .on_click(ask(&shell, tab_id, run))
        })
        .collect();
    Some(
        div()
            .relative()
            .w(px(HOVER_SIZE.0))
            .h(px(HOVER_SIZE.1))
            .rounded(px(12.))
            .bg(color(tokens.background))
            .child(
                div()
                    .absolute()
                    .left(px(inset))
                    .top(px(inset))
                    .size(px(art_side))
                    .child(cover)
                    .children(unmute),
            )
            .child(
                div()
                    .absolute()
                    .left(px(text_x))
                    .top(px(10.))
                    .w(px(text_width))
                    .h(px(36.))
                    .child(marquee(lines, color(tokens.background))),
            )
            .children(buttons)
            .child(
                div()
                    .absolute()
                    .left(px(text_x))
                    .right(px(inset))
                    .top(px(50.))
                    .h(px(18.))
                    .flex()
                    .child(seek::time_bar(&shell, tab_id, &s.session, s.now, &tokens)),
            )
            .into_any_element(),
    )
}

// MARK: Media Tabs

/// The +N button, or the harness: the window's Media Tabs open over the button, or close.
pub fn toggle_session_list(shell: &mut Shell, window_id: &str) {
    let list = &mut shell.media.state.session_list;
    if list.as_ref().is_some_and(|l| l.window_id == window_id) {
        *list = None;
        return;
    }
    if let Some((x, y, w, h)) = kit::frame(&format!("more:{window_id}")) {
        *list = Some(SessionList {
            window_id: window_id.to_owned(),
            anchor: (f64::from(x), f64::from(y), f64::from(w), f64::from(h)),
        });
    }
}

/// Esc, a click beside it, or its close button: the list goes and the window's page takes the keyboard back.
pub fn close_session_list(shell: &mut Shell, window_id: &str) {
    shell.media.state.session_list = None;
    if let Some(tab) = shell.store.active_tab_id(window_id, None)
        && let Some(live) = shell.live(&tab)
    {
        live.page().command("focus");
    }
}

/// The window's Media Tabs, over everything in it, while they're open.
pub fn session_list(
    view: &BrowserWindow,
    theme: &Theme,
    size: (f32, f32),
    sidebar_right: bool,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.read(cx);
    let list = shell.media.state.session_list.as_ref()?;
    if list.window_id != view.id {
        return None;
    }
    let kind = Kind::Sessions {
        window_id: view.id.clone(),
    };
    let popover = super::popover::show(view, kind, theme, size, sidebar_right, cx);
    Some(gpui::deferred(popover).with_priority(3).into_any_element())
}

pub fn sessions_panel(
    view: &MediaPopover,
    window_id: &str,
    cx: &mut Context<MediaPopover>,
) -> Option<Panel> {
    let shell = view.shell.clone();
    let theme = view.theme.clone();
    let (anchor, ids, playing) = {
        let s = shell.read(cx);
        let state = &s.media.state;
        let ids = state.media_tabs_for_window(&s.store, window_id);
        let playing = !state.pause_all(&s.store, window_id).is_empty();
        (state.session_list.as_ref()?.anchor, ids, playing)
    };
    let area = (f64::from(view.area.0), f64::from(view.area.1));
    let (left, top, width, height) =
        session_list_frame(anchor, ids.len(), area, view.sidebar_right);
    let rows: Vec<AnyElement> = ids
        .iter()
        .filter_map(|id| session_row(&shell, id, &theme, cx))
        .collect();
    let (pause_shell, window) = (shell.clone(), window_id.to_owned());
    let body = div()
        .h(px(height as f32))
        .p(px(8.))
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(4.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Media Tabs"),
                )
                .child(
                    div()
                        .id("media-pause-all")
                        .text_size(px(12.))
                        .line_height(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color(if playing {
                            &theme.accent
                        } else {
                            &theme.text_tertiary
                        }))
                        .role(gpui::Role::Button)
                        .child("Pause All")
                        .when(playing, |d| {
                            d.on_click(move |_, _, cx| {
                                pause_shell.update(cx, |shell, cx| {
                                    super::pause_all(shell, &window);
                                    shell.changed(cx);
                                });
                            })
                        }),
                )
                .child(
                    kit::icon_button(
                        "media-close",
                        "xmark",
                        10.,
                        24.,
                        7.,
                        "Close Media Tabs",
                        &theme,
                    )
                    .on_click({
                        let (shell, window) = (shell.clone(), window_id.to_owned());
                        move |_, _, cx| {
                            shell.update(cx, |s, cx| {
                                close_session_list(s, &window);
                                s.changed(cx);
                            });
                        }
                    }),
                ),
        )
        .child(
            div()
                .id("media-rows")
                .flex_1()
                .min_h_0()
                .mt(px(8.))
                .overflow_y_scroll()
                .children(rows),
        );
    Some(Panel {
        left: left as f32,
        top: top as f32,
        width: width as f32,
        opening: "sessions".into(),
        body: body.into_any_element(),
    })
}

fn session_row(
    shell: &Entity<Shell>,
    tab_id: &str,
    theme: &Theme,
    cx: &mut App,
) -> Option<AnyElement> {
    let s = shown(shell, tab_id, cx)?;
    let host = host_of(&s.tab.url);
    let playing = s.session.is_playing();
    let title = match s.session.title_or(&s.tab.title) {
        "" => host.clone(),
        title => title.to_owned(),
    };
    let state = if playing { "Playing" } else { "Paused" };
    let icon = kit::tab_icon(shell, tab_id, 18., theme, cx);
    let button = |id: &str, symbol: &str, name: &str| {
        kit::icon_button(format!("{id}:{tab_id}"), symbol, 12., 26., 7., name, theme)
    };
    let play = if playing {
        ("pause.fill", "Pause Tab")
    } else {
        ("play.fill", "Play Tab")
    };
    let mute = if s.tab.muted {
        ("speaker.slash.fill", "Unmute Tab")
    } else {
        ("speaker.wave.2.fill", "Mute Tab")
    };
    Some(
        div()
            .id(SharedString::from(format!("media-row:{tab_id}")))
            .h(px(48.))
            .flex()
            .items_center()
            .px(px(4.))
            .gap(px(6.))
            .rounded(px(7.))
            .hover(|d| d.bg(color(&theme.row_hover)))
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(kit::line(title, 12.).font_weight(FontWeight::MEDIUM))
                    .child(
                        kit::line(format!("{host} · {state}"), 10.5)
                            .text_color(color(&theme.text_secondary)),
                    ),
            )
            .child(
                button("media-play", play.0, play.1).on_click(ask(shell, tab_id, |s, t| {
                    super::send(s, t, MediaCommand::Toggle)
                })),
            )
            .child(button("media-mute", mute.0, mute.1).on_click(ask(
                shell,
                tab_id,
                super::toggle_mute,
            )))
            .child(
                kit::prompt_button(format!("media-go:{tab_id}"), "Go to Tab", false, theme)
                    .on_click(ask(shell, tab_id, super::go_to_tab)),
            )
            .into_any_element(),
    )
}
