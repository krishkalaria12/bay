//! The players: the sidebar's, for media playing out of sight (SidebarPlayer.tsx); a favorite's, in its hover card
//! (HoverPlayer.tsx, MiniPlayer.tsx); and the window's Media Tabs, behind the sidebar player's +N (SessionList.tsx).

use std::sync::Arc;
use std::time::Duration;

use bay_core::input::url::host_of;
use bay_runtime::media::player::{SESSION_ROW, session_list_frame};
use bay_runtime::media::state::SessionList;
use bay_runtime::media::{
    MINI_PLAYER_ART, MINI_PLAYER_CONTROLS_WIDTH, MINI_PLAYER_HEIGHT, MINI_PLAYER_INSET,
    MINI_PLAYER_TEXT_X, MINI_PLAYER_WIDTH, MediaCommand, SIDEBAR_PLAYER_HEIGHT, SKIP_SECONDS,
    Session,
};
use bay_state::model::Tab;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, Roles, TextRole, corner, motion, space};
use bay_widgets::Icon;
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, ListRow, Side, SurfaceLook, ink,
    panel_heading, picture_button, shadow, typed,
};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Image, SharedString, Window, black,
    div, img, prelude::*, px, white,
};

use super::marquee::{Line, marquee};
use super::popover::{Kind, MediaPopover, Panel};
use super::{frames, seek};
use crate::{Host, MediaContext, MediaWindow};

/// The hover player's size.
pub const HOVER_SIZE: (f32, f32) = (MINI_PLAYER_WIDTH as f32, MINI_PLAYER_HEIGHT as f32);

/// A tab's session as a player shows it.
struct Shown {
    tab: Tab,
    session: Session,
    artwork: Option<Arc<Image>>,
    now: f64,
}

fn shown(host: &Host, tab_id: &str, cx: &mut App) -> Option<Shown> {
    host.cache(cx, |host| {
        let tab = host.store.tabs.get(tab_id)?.clone();
        let session = host.media.state.sessions.get(tab_id)?.clone();
        let artwork = session.now.artwork.as_deref().and_then(|url| {
            super::want_artwork(host, tab_id, url);
            host.media.artwork(tab_id, url)
        });
        Some(Shown {
            tab,
            session,
            artwork,
            now: host.store.now(),
        })
    })
}

/// A click that asks something of the host about a tab.
fn ask(
    host: &Host,
    tab_id: &str,
    run: impl Fn(&mut MediaContext, &str) + 'static,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static {
    let (host, tab) = (host.clone(), tab_id.to_owned());
    move |_, _, cx| {
        cx.stop_propagation();
        host.change(cx, |host| {
            run(host, &tab);
        });
    }
}

/// The artwork in its square, or the tab's icon (its size, and how faint it is).
fn art(
    host: &Host,
    s: &Shown,
    side: f32,
    (icon, faint): (f32, f32),
    r: &Roles,
    theme: &Theme,
    cx: &mut App,
) -> Div {
    let frame = div()
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::SMALL))
        .overflow_hidden()
        .bg(ink(r.control));
    match &s.artwork {
        Some(image) => {
            let image = img(image.clone())
                .size(px(side))
                .rounded(px(corner::SMALL))
                .object_fit(gpui::ObjectFit::Cover);
            if side == MINI_PLAYER_ART as f32 {
                frame.child(
                    image.with_animation(
                        SharedString::from(format!(
                            "artwork:{}:{}",
                            s.tab.id,
                            s.session.now.artwork.as_deref().unwrap_or_default()
                        )),
                        Animation::new(Duration::from_secs_f64(motion::PANEL))
                            .with_easing(gpui::ease_in_out),
                        |image, t| image.opacity(t),
                    ),
                )
            } else {
                frame.child(image)
            }
        }
        None => frame.child(
            div()
                .opacity(faint)
                .child(host.tab_icon(&s.tab.id, icon, theme, cx)),
        ),
    }
}

/// What buttons stand on over a picture or a player's edge.
fn raised(r: &Roles) -> Div {
    div()
        .flex()
        .rounded(px(corner::SMALL))
        .bg(ink(r.panel))
        .border(px(1.))
        .border_color(ink(r.panel_edge))
        .shadow(shadow(Depth::Raised, r.dark))
}

/// A control's symbol, its name, and what it does to the tab.
type Control = (&'static str, &'static str, fn(&mut MediaContext, &str));

/// Back, play or pause, and on: the track's own controls when the page has them, else fifteen seconds each way.
fn transport(session: &Session) -> [Control; 3] {
    let tracks = session.has_track_controls();
    let playing = session.is_playing();
    [
        if tracks {
            ("backward.fill", "Play Previous Track", |s, t| {
                super::send(s, t, MediaCommand::Previous)
            })
        } else {
            ("gobackward.15", "Skip Back 15 Seconds", |s, t| {
                super::skip(s, t, -SKIP_SECONDS)
            })
        },
        (
            if playing { "pause.fill" } else { "play.fill" },
            if playing { "Pause" } else { "Play" },
            |s, t| super::send(s, t, MediaCommand::Toggle),
        ),
        if tracks {
            ("forward.fill", "Play Next Track", |s, t| {
                super::send(s, t, MediaCommand::Next)
            })
        } else {
            ("goforward.15", "Skip Ahead 15 Seconds", |s, t| {
                super::skip(s, t, SKIP_SECONDS)
            })
        },
    ]
}

/// The transport's buttons, `id` naming whose.
fn transport_buttons(
    host: &Host,
    tab_id: &str,
    id: &'static str,
    session: &Session,
    r: &Roles,
) -> [IconButton; 3] {
    let mut index = 0_usize;
    transport(session).map(|(symbol, name, run)| {
        let button = IconButton::new((id, index), symbol, name, r)
            .size(IconButtonSize::Small)
            .on_click(ask(host, tab_id, run));
        index += 1;
        button
    })
}

// MARK: The sidebar's player

/// The sidebar player, with its corner buttons while the pointer or the keyboard is on it.
#[derive(IntoElement)]
struct SidebarPlayer {
    body: AnyElement,
    corner: Div,
}

impl SidebarPlayer {
    /// How far the corner buttons stand out of the player.
    const OUT: f32 = space::SMALL;
}

impl RenderOnce for SidebarPlayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const GROUP: &str = "sidebar-player";
        let focus = window
            .use_keyed_state("sidebar-player-keyboard", cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let inside = window.last_input_was_keyboard() && focus.contains_focused(window, cx);
        let inset = bay_widgets::layout::SIDEBAR_INSET;
        div()
            .id("sidebar-player-area")
            .group(GROUP)
            .track_focus(&focus)
            .absolute()
            .left(px(inset))
            .right(px(inset - Self::OUT))
            .h(px(SIDEBAR_PLAYER_HEIGHT as f32))
            .child(self.body)
            .child(self.corner.absolute().top_0().right_0().when(!inside, |d| {
                d.invisible().group_hover(GROUP, |d| d.visible())
            }))
    }
}

/// The sidebar's player and the room it takes over the footer, while something plays out of sight.
pub fn sidebar_player<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    cx: &mut Context<W>,
) -> Option<(f32, AnyElement)> {
    let host = view.media_host();
    let window_id = view.window_id().to_owned();
    let (tab_id, count) = host.cache(cx, |host| {
        let state = &host.media.state;
        // Usually nothing plays: no walk over the tabs.
        if state.sessions.is_empty() {
            return None;
        }
        let current = host.media.player.get(&window_id);
        let next = state.sidebar_player_tab(host.store, &window_id, current.map(String::as_str));
        let count = state.media_tabs_for_window(host.store, &window_id).len();
        match &next {
            Some(tab) => host.media.player.insert(window_id.clone(), tab.clone()),
            None => host.media.player.remove(&window_id),
        };
        next.map(|tab| (tab, count))
    })?;
    let s = shown(&host, &tab_id, cx)?;
    if s.session.is_playing() || s.session.now.live {
        seek::tick(view.window_id(), 1000, cx);
    }
    let r = &theme.roles(Ground::Window);
    let title = s.session.title_or(&s.tab.title).to_owned();
    let subtitle = if s.session.now.artist.is_empty() {
        host_of(&s.tab.url)
    } else {
        s.session.now.artist.clone()
    };
    let line = |role: TextRole, color: bay_theme::Rgba, words: String| {
        typed(div(), role)
            .h(px(role.line()))
            .text_color(ink(color))
            .child(bay_widgets::fade_text(words))
    };
    let words = div()
        .id("player-title")
        .flex_1()
        .min_w_0()
        .child(line(TextRole::Label, r.text, title))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::TIGHT))
                .when(s.tab.muted, |d| {
                    d.child(
                        Icon::new("speaker.slash.fill")
                            .size(TextRole::Badge.size())
                            .color(ink(r.text_second)),
                    )
                })
                .child(
                    line(TextRole::Support, r.text_second, subtitle)
                        .flex_1()
                        .min_w_0(),
                ),
        )
        // The artwork does the same, and is the keyboard's stop.
        .on_click(ask(&host, &tab_id, super::go_to_tab));
    let artwork = picture_button(
        div()
            .id("player-art")
            .flex_none()
            .tooltip(bay_widgets::tooltip("Back to Tab"))
            .child(art(&host, &s, 32., (18., 1.), r, theme, cx)),
        "Back to Tab",
        corner::SMALL,
        r,
        ask(&host, &tab_id, super::go_to_tab),
    );
    let place = div()
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .ml(px(space::LABEL));
    let place = if s.session.now.live {
        place.child(seek::live_label(&host, &tab_id, &s.session, s.now, r))
    } else if let Some(duration) = s.session.now.duration.filter(|d| *d > 0.) {
        place.child(seek::seek_bar(
            &host,
            format!("seek-side:{window_id}:{tab_id}"),
            &tab_id,
            (s.session.position_at(s.now), duration),
            (12., 3.),
            r,
        ))
    } else {
        place
    };
    let more = (count > 1).then(|| more_button(view, r, count, cx));
    let body = div()
        .id("sidebar-player")
        .absolute()
        .left_0()
        .right(px(SidebarPlayer::OUT))
        .top(px(SidebarPlayer::OUT))
        .h(px(SIDEBAR_PLAYER_HEIGHT as f32 - SidebarPlayer::OUT))
        .p(px(space::LABEL))
        .rounded(px(corner::CARD))
        .bg(ink(r.control))
        .border(px(0.5))
        .border_color(ink(r.control_edge))
        .role(gpui::Role::Group)
        .aria_label("Now Playing")
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .h(px(32.))
                .child(artwork)
                .child(words),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(IconButtonSize::Small.side()))
                .mt(px(space::TIGHT))
                .ml(px(-space::HAIR))
                .children(transport_buttons(&host, &tab_id, "player", &s.session, r))
                .child(place)
                .children(more),
        );
    let panel = &theme.roles(Ground::Panel);
    let button = |id: &'static str, symbol: &'static str, name: &'static str| {
        IconButton::new(id, symbol, name, panel).size(IconButtonSize::Small)
    };
    let mute = if s.tab.muted {
        button("player-mute", "speaker.wave.2.fill", "Unmute Site")
    } else {
        button("player-mute", "speaker.slash.fill", "Mute Site")
    };
    let corner = raised(panel)
        .child(mute.on_click(ask(&host, &tab_id, super::toggle_site_mute)))
        .child(
            button("player-close", "xmark", "Close Player").on_click(ask(
                &host,
                &tab_id,
                |s, t| s.media.state.dismiss(t),
            )),
        );
    let player = SidebarPlayer {
        body: body.into_any_element(),
        corner,
    };
    Some((SIDEBAR_PLAYER_HEIGHT as f32, player.into_any_element()))
}

/// +N: the window's other media tabs.
fn more_button<W: MediaWindow>(view: &W, r: &Roles, count: usize, cx: &App) -> Div {
    let (host, window) = (view.media_host(), view.window_id().to_owned());
    let open = host
        .media(cx)
        .state
        .session_list
        .as_ref()
        .is_some_and(|list| list.window_id == window);
    let name = format!("Show All {count} Media Tabs");
    let frame = frames::keep_frame(format!("more:{window}"));
    let button = Button::new("player-more", format!("+{}", count - 1), r)
        .kind(if open {
            ButtonKind::Normal
        } else {
            ButtonKind::Plain
        })
        .size(ButtonSize::Small)
        .name(name.clone())
        .tip(name)
        .on_click(move |_, _, cx| {
            host.change(cx, |host| {
                toggle_session_list(host, &window);
            });
        });
    div().relative().flex_none().child(button).child(frame)
}

// MARK: The hover player

/// A favorite's card while its page has a session: its mini player, when it has one to show.
pub fn hover_player<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    let host = view.media_host();
    let shows = {
        host.media(cx)
            .state
            .shows_mini_player(host.store(cx), tab_id)
    };
    let s = shows.then(|| shown(&host, tab_id, cx)).flatten()?;
    if s.session.is_playing() || s.session.now.live {
        seek::tick(view.window_id(), 500, cx);
    }
    let r = &theme.roles(Ground::Panel);
    let (inset, art_side) = (MINI_PLAYER_INSET as f32, MINI_PLAYER_ART as f32);
    let text_x = MINI_PLAYER_TEXT_X as f32;
    let controls_x = (MINI_PLAYER_WIDTH - MINI_PLAYER_INSET - MINI_PLAYER_CONTROLS_WIDTH) as f32;
    let text_width = controls_x - space::SMALL - text_x;
    let artist = if s.session.now.artist.is_empty() {
        host_of(&s.tab.url)
    } else {
        s.session.now.artist.clone()
    };
    let lines = vec![
        Line {
            text: s.session.title_or(&s.tab.title).to_owned(),
            role: TextRole::Label,
            color: r.text,
            top: 0.,
        },
        Line {
            text: artist,
            role: TextRole::Support,
            color: r.text_second,
            top: TextRole::Label.line() + space::HAIR,
        },
    ];
    let picture = div()
        .id("mini-art")
        .group("mini-art")
        .relative()
        .size(px(art_side))
        .tooltip(bay_widgets::tooltip("Back to Tab"))
        .child(art(&host, &s, art_side, (24., 0.5), r, theme, cx))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(corner::SMALL))
                .bg(black().opacity(0.5))
                .invisible()
                .group_hover("mini-art", |d| d.visible())
                .child(
                    Icon::new("arrow.up.left")
                        .size(16.)
                        .weight(600)
                        .color(white().into()),
                ),
        );
    let tab = tab_id.to_owned();
    let cover = picture_button(
        picture,
        "Back to Tab",
        corner::SMALL,
        r,
        cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            this.dismiss_hover(cx);
            let window = this.window_id().to_owned();
            let tab = tab.clone();
            this.media_host().change(cx, |host| {
                host.store.activate(&tab, Some(&window));
            });
        }),
    );
    let unmute = s.tab.muted.then(|| {
        raised(r)
            .absolute()
            .right(px(-5.))
            .bottom(px(-5.))
            .occlude()
            .child(
                IconButton::new("mini-unmute", "speaker.slash.fill", "Unmute Site", r)
                    .size(IconButtonSize::Small)
                    .on_click(ask(&host, tab_id, super::toggle_site_mute)),
            )
    });
    Some(
        div()
            .relative()
            .w(px(HOVER_SIZE.0))
            .h(px(HOVER_SIZE.1))
            .rounded(px(corner::CARD))
            .bg(ink(r.panel))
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
                    .top(px(inset))
                    .w(px(text_width))
                    .h(px(36.))
                    .child(marquee(lines, ink(r.panel))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(controls_x))
                    .top(px(inset))
                    .w(px(MINI_PLAYER_CONTROLS_WIDTH as f32))
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .children(transport_buttons(
                        &host,
                        tab_id,
                        "mini-transport",
                        &s.session,
                        r,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(text_x))
                    .right(px(inset))
                    .top(px(50.))
                    .h(px(18.))
                    .flex()
                    .child(seek::time_bar(&host, tab_id, &s.session, s.now, r)),
            )
            .into_any_element(),
    )
}

// MARK: Media Tabs

/// The +N button, or the harness: the window's Media Tabs open over the button, or close.
pub fn toggle_session_list(host: &mut MediaContext, window_id: &str) {
    let list = &mut host.media.state.session_list;
    if list.as_ref().is_some_and(|l| l.window_id == window_id) {
        *list = None;
        return;
    }
    if let Some((x, y, w, h)) = frames::frame(&format!("more:{window_id}")) {
        *list = Some(SessionList {
            window_id: window_id.to_owned(),
            anchor: (f64::from(x), f64::from(y), f64::from(w), f64::from(h)),
        });
    }
}

/// Esc, a click beside it, or its close button: the list goes and the window's page takes the keyboard back.
pub fn close_session_list(host: &mut MediaContext, window_id: &str) {
    host.media.state.session_list = None;
    if let Some(tab) = host.store.active_tab_id(window_id, None)
        && let Some(live) = (host.live)(&tab)
    {
        live.view.command("focus");
    }
}

/// The window's Media Tabs, over everything in it, while they're open.
pub fn session_list<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    size: (f32, f32),
    sidebar_right: bool,
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    let list = view.media_host().media(cx).state.session_list.as_ref()?;
    if list.window_id != view.window_id() {
        return None;
    }
    let kind = Kind::Sessions {
        window_id: view.window_id().to_owned(),
    };
    let popover = super::popover::show(view, kind, theme, size, sidebar_right, cx);
    Some(gpui::deferred(popover).with_priority(3).into_any_element())
}

pub fn sessions_panel(
    view: &MediaPopover,
    window_id: &str,
    look: SurfaceLook,
    cx: &mut Context<MediaPopover>,
) -> Option<Panel> {
    let host = view.host.clone();
    let r = &look.roles;
    let (anchor, ids, playing) = {
        let state = &host.media(cx).state;
        let ids = state.media_tabs_for_window(host.store(cx), window_id);
        let playing = !state.pause_all(host.store(cx), window_id).is_empty();
        (state.session_list.as_ref()?.anchor, ids, playing)
    };
    let area = (f64::from(view.area.0), f64::from(view.area.1));
    let (left, top, width, height) =
        session_list_frame(anchor, ids.len(), area, view.sidebar_right);
    let rows: Vec<AnyElement> = ids
        .iter()
        .filter_map(|id| session_row(&host, id, &view.theme, r, cx))
        .collect();
    let window = window_id.to_owned();
    let pause = Button::new("media-pause-all", "Pause All", r)
        .kind(ButtonKind::Plain)
        .size(ButtonSize::Small)
        .disabled(!playing)
        .on_click(move |_, _, cx| {
            host.change(cx, |host| {
                super::pause_all(host, &window);
            });
        });
    let title = "Media Tabs";
    let body = div()
        .h(px(height as f32))
        .p(px(space::LABEL))
        .flex()
        .flex_col()
        // Its words end where the rows' buttons do, not its padding.
        .child(panel_heading(
            r,
            title,
            Some(div().mr(px(-space::SMALL)).child(pause).into_any_element()),
        ))
        .child(
            div()
                .id("media-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rows),
        );
    Some(Panel {
        name: title.into(),
        look,
        side: Side::Left(left as f32),
        top: top as f32,
        width: width as f32,
        opening: "sessions".into(),
        body: body.into_any_element(),
    })
}

fn session_row(
    host: &Host,
    tab_id: &str,
    theme: &Theme,
    r: &Roles,
    cx: &mut App,
) -> Option<AnyElement> {
    let (tab, session) = host.cache(cx, |host| {
        Some((
            host.store.tabs.get(tab_id)?.clone(),
            host.media.state.sessions.get(tab_id)?.clone(),
        ))
    })?;
    let domain = host_of(&tab.url);
    let playing = session.is_playing();
    let title = match session.title_or(&tab.title) {
        "" => domain.clone(),
        title => title.to_owned(),
    };
    let state = if playing { "Playing" } else { "Paused" };
    let note = if domain.is_empty() {
        state.to_owned()
    } else {
        format!("{domain} · {state}")
    };
    let icon = host.tab_icon(tab_id, space::BLOCK, theme, cx);
    let button = |id: &str, symbol: &'static str, name: &'static str| {
        let id = SharedString::from(format!("{id}:{tab_id}"));
        IconButton::new(id, symbol, name, r).size(IconButtonSize::Small)
    };
    let (play, play_name) = if playing {
        ("pause.fill", "Pause Tab")
    } else {
        ("play.fill", "Play Tab")
    };
    let (mute, mute_name) = if tab.muted {
        ("speaker.slash.fill", "Unmute Tab")
    } else {
        ("speaker.wave.2.fill", "Mute Tab")
    };
    let row = ListRow::new(
        SharedString::from(format!("media-row:{tab_id}")),
        title.clone(),
        r,
    )
    .name(format!("{title}, {note}"))
    .lead(icon)
    .under(note)
    .control(
        button("media-play", play, play_name).on_click(ask(host, tab_id, |s, t| {
            super::send(s, t, MediaCommand::Toggle)
        })),
    )
    .control(button("media-mute", mute, mute_name).on_click(ask(host, tab_id, super::toggle_mute)))
    .control(
        Button::new(
            SharedString::from(format!("media-go:{tab_id}")),
            "Go to Tab",
            r,
        )
        .size(ButtonSize::Small)
        .on_click(ask(host, tab_id, super::go_to_tab)),
    )
    .keep_controls(true)
    .on_click(ask(host, tab_id, super::go_to_tab))
    // As tall as the list's frame counts on.
    .dress(|row| row.h(px(SESSION_ROW as f32)));
    Some(row.into_any_element())
}
