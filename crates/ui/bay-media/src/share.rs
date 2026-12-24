//! A page's screen share: the picker of tabs, screens and windows over the page that asked (SharePicker.tsx), and the
//! bar over a shared tab's page and those it could move to (ShareBar.tsx).

use std::collections::HashMap;
use std::sync::Arc;

use bay_runtime::media::share::{
    DisplaySource, SourceKind, TAB_CHOICE, TabShare, origin_host, picker_note, shareable_tabs,
};
use bay_runtime::media::{CAPTURE_RED, SHARE_BAR_HEIGHT, SHARE_PICKER_WIDTH};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, MenuRow, Question, RadioCard, Side, SurfaceRole, icon_tile,
    ink, panel_heading, solid_look, text, well,
};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, FontWeight, Image, ImageFormat, SharedString, div, img, prelude::*,
    px, rgba,
};

use super::popover::{Kind, MediaPopover, Panel};
use crate::{Host, MediaContext, MediaWindow};

/// The picker's and bar's share of `Media`.
#[derive(Default)]
pub struct ShareViews {
    /// The bar each tab shows, kept while it closes.
    bars: HashMap<String, Bar>,
    /// Running apps' icons, by process.
    icons: HashMap<i64, Option<Arc<Image>>>,
}

impl ShareViews {
    pub fn forget_gone(&mut self, exists: impl Fn(&str) -> bool) {
        self.bars.retain(|id, _| exists(id));
    }
}

struct Bar {
    capturer: String,
    share: TabShare,
    presence: bay_runtime::overlay_motion::Presence,
}

const BAR_MS: u64 = 180;

// MARK: The picker

/// The picker over a tab's page, while the page waits for what to share.
pub fn share_picker<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    area: (f32, f32),
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    view.media_host()
        .media(cx)
        .state
        .shares
        .request_of(tab_id)?;
    let kind = Kind::Share {
        tab_id: tab_id.to_owned(),
    };
    Some(super::popover::show(view, kind, theme, area, false, cx))
}

/// The tabs the asking page may share: those with a page of their own.
pub fn tabs_offered(host: &MediaContext, tab_id: &str) -> Vec<String> {
    shareable_tabs(host.store, tab_id, |id| (host.live)(id).is_some())
}

fn app_icon(host: &Host, pid: i64, cx: &mut App) -> Option<Arc<Image>> {
    host.cache(cx, |host| {
        host.media
            .share_views
            .icons
            .entry(pid)
            .or_insert_with(|| {
                let path = bay_platform::media::app_path(pid)?;
                let png = bay_platform::files::file_icon(&path, 20.)?;
                Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
            })
            .clone()
    })
}

pub fn panel(view: &MediaPopover, tab_id: &str, cx: &mut Context<MediaPopover>) -> Option<Panel> {
    let host = view.host.clone();
    let (request, sources, tabs, choice) = host.cache(cx, |s| {
        let shares = &s.media.state.shares;
        let request = shares.request_of(tab_id)?.clone();
        let sources = shares.sources.get(tab_id).cloned().unwrap_or_default();
        let tabs = tabs_offered(s, tab_id);
        let choice = shares.chosen(tab_id, |id| tabs.iter().any(|t| t == id));
        Some((request, sources, tabs, choice))
    })?;
    let look = solid_look(SurfaceRole::Popover, &view.theme);
    let r = &look.roles;
    let width = (SHARE_PICKER_WIDTH as f32).min(view.area.0 - 2. * space::ROW);
    let picker = Picker {
        host: host.clone(),
        tab_id: tab_id.to_owned(),
        choice: choice.clone(),
        roles: *r,
    };
    let tab_rows: Vec<AnyElement> = tabs
        .iter()
        .filter_map(|id| {
            let t = host.store(cx).tabs.get(id)?.clone();
            let title = if t.title.is_empty() { &t.url } else { &t.title };
            let icon = host.tab_icon(id, space::BLOCK, &view.theme, cx);
            let note = (id == tab_id).then(|| "This Tab".to_owned());
            Some(picker.row(&format!("{TAB_CHOICE}{id}"), icon, title, note))
        })
        .collect();
    let of = |kind: SourceKind| {
        sources
            .iter()
            .filter(|s| s.kind == kind)
            .cloned()
            .collect::<Vec<_>>()
    };
    let (screens, windows) = (of(SourceKind::Screen), of(SourceKind::Window));
    // Two in a row, inside the question's padding and the list's own.
    let tile_width = (width - 2. * (space::BLOCK + space::LABEL + 1.) - space::SMALL - 1.) / 2.;
    let window_rows: Vec<AnyElement> = windows
        .iter()
        .map(|s| {
            let app = s.app.clone().filter(|a| !a.is_empty());
            let title = match (s.name.as_str(), &app) {
                ("", Some(app)) => app.clone(),
                ("", None) => "Window".to_owned(),
                (name, _) => name.to_owned(),
            };
            let icon = match s.pid.and_then(|pid| app_icon(&host, pid, cx)) {
                Some(image) => img(image).size(px(space::BLOCK)).into_any_element(),
                None => Icon::new("macwindow")
                    .size(TextRole::Body.size())
                    .color(ink(r.icon))
                    .into_any_element(),
            };
            picker.row(&s.id, icon, &title, app.filter(|a| *a != title))
        })
        .collect();
    let tab_chosen = choice.as_ref().is_some_and(|c| c.starts_with(TAB_CHOICE));
    let nothing = sources.is_empty() && tabs.is_empty();
    let list = well(r).child(
        div()
            .id("share-list")
            .max_h(px(340.))
            .p(px(space::LABEL))
            .overflow_y_scroll()
            .when(!tab_rows.is_empty(), |d| {
                d.child(panel_heading(r, "Tabs", None)).children(tab_rows)
            })
            .when(!screens.is_empty(), |d| {
                let title = if screens.len() == 1 {
                    "Screen"
                } else {
                    "Screens"
                };
                d.child(panel_heading(r, title, None)).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::SMALL))
                        .children(screens.iter().map(|s| picker.screen(s, tile_width))),
                )
            })
            .when(!window_rows.is_empty(), |d| {
                d.child(panel_heading(r, "Windows", None))
                    .children(window_rows)
            })
            .when(nothing, |d| {
                let words = "Nothing can be shared right now.";
                d.child(text(TextRole::Support, r.text_second, words).p(px(space::SMALL)))
            }),
    );
    let title = format!("Share your screen with {}?", origin_host(&request.origin));
    let (cancel, share) = (picker.clone(), picker);
    let body = Question::new(title.clone(), &look)
        .icon(icon_tile(r, "rectangle.inset.filled.and.person.filled"))
        .message(picker_note(request.audio, tab_chosen))
        .detail(list)
        .answer(
            Button::new("share-cancel", "Cancel", r)
                .on_click(move |_, _, cx| cancel.answer(None, cx)),
        )
        .answer(
            Button::new("share-share", "Share", r)
                .kind(ButtonKind::Main)
                .disabled(choice.is_none())
                .on_click(move |_, _, cx| share.answer(choice.as_deref(), cx)),
        );
    Some(Panel {
        name: title.into(),
        look,
        side: Side::Left((view.area.0 - width) / 2.),
        top: space::HAIR,
        width,
        opening: request.id,
        body: body.into_any_element(),
    })
}

/// The open picker: its rows choose on a click and share on a double click.
#[derive(Clone)]
struct Picker {
    host: Host,
    tab_id: String,
    choice: Option<String>,
    roles: Roles,
}

impl Picker {
    fn answer(&self, choice: Option<&str>, cx: &mut App) {
        self.host.change(cx, |host| {
            super::answer_share(host, &self.tab_id, choice);
        });
    }

    fn selected(&self, id: &str) -> bool {
        self.choice.as_deref() == Some(id)
    }

    /// A click on a choice picks it, a double click shares it.
    fn pick(&self, id: &str) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + use<> {
        let (picker, id) = (self.clone(), id.to_owned());
        move |event, _, cx| {
            if event.click_count() > 1 {
                return picker.answer(Some(&id), cx);
            }
            picker.host.change(cx, |host| {
                let selected = &mut host.media.state.shares.selected;
                selected.insert(picker.tab_id.clone(), id.clone());
            });
        }
    }

    fn row(&self, id: &str, icon: AnyElement, title: &str, note: Option<String>) -> AnyElement {
        let row_id = SharedString::from(format!("share:{id}"));
        MenuRow::new(row_id, title.to_owned(), &self.roles)
            .role(gpui::Role::ListBoxOption)
            .lead(icon)
            .when_some(note, MenuRow::detail)
            .chosen(self.selected(id))
            .on_click(self.pick(id))
            .into_any_element()
    }

    fn screen(&self, s: &DisplaySource, width: f32) -> AnyElement {
        let r = &self.roles;
        let selected = self.selected(&s.id);
        let aspect = if s.width > 0. && s.height > 0. {
            (s.height / s.width) as f32
        } else {
            10. / 16.
        };
        let picture = div()
            .w_full()
            .h(px((width * aspect).min(80.)))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(corner::SMALL))
            .bg(ink(r.control))
            .child(
                Icon::new("display")
                    .size(TextRole::PageTitle.size())
                    .color(ink(r.icon)),
            );
        let id = SharedString::from(format!("share:{}", s.id));
        let card = RadioCard::new(id, s.name.clone(), selected, r)
            .picture(picture)
            .when(s.width > 0., |card| {
                card.detail(format!("{} × {}", s.width, s.height))
            })
            .on_click(self.pick(&s.id));
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .child(card)
            .into_any_element()
    }
}

// MARK: The bar

/// The bar over a tab's page while a page captures this tab, or another it could capture instead. It opens and closes
/// by its height, pushing the page down.
pub fn share_bar<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<W>,
) -> Option<AnyElement> {
    let host = view.media_host();
    let reduced = cx.reduce_motion();
    let now = bay_widgets::clock::now();
    let (capturer, share, domain, progress, moving) = host.cache(cx, |host| {
        let media = &host.media;
        if media.state.shares.tab_shares.is_empty() && media.share_views.bars.is_empty() {
            return None;
        }
        let found = media
            .state
            .shares
            .share_for(host.store, tab_id, |id| media.state.capturing_screen(id))
            .map(|(capturer, share)| (capturer, share.clone()));
        // The last share shown stays while the bar closes.
        let gone = found.is_none();
        let bars = &mut host.media.share_views.bars;
        if let Some((capturer, share)) = found {
            let bar = bars.entry(tab_id.to_owned()).or_insert_with(|| Bar {
                capturer: capturer.clone(),
                share: share.clone(),
                presence: bay_runtime::overlay_motion::Presence::default(),
            });
            bar.capturer = capturer;
            bar.share = share;
        }
        let bar = bars.get_mut(tab_id)?;
        use bay_runtime::overlay_motion::{Curve, Presence};
        if reduced {
            bar.presence = Presence::at_rest(!gone);
        } else {
            bar.presence.set(!gone, 0.180, Curve::OutCubic, now);
        }
        let progress = bar.presence.value(now, reduced);
        let moving = bar.presence.moving(now, reduced);
        if !bar.presence.visible(now, reduced) {
            bars.remove(tab_id);
            return None;
        }
        let url = host.store.tabs.get(&bar.capturer).map(|t| t.url.as_str());
        let origin = if bar.share.origin.is_empty() {
            url.unwrap_or_default()
        } else {
            &bar.share.origin
        };
        let host = bay_runtime::prompts::host_of(origin);
        Some((
            bar.capturer.clone(),
            bar.share.clone(),
            host,
            progress,
            moving,
        ))
    })?;
    if moving {
        super::seek::tick(&format!("share-bar:{tab_id}"), BAR_MS + 20, cx);
    }
    let shared = share.captured_tab_id == tab_id;
    let press = |run: fn(&mut MediaContext, &str, &str)| {
        let (host, capturer, tab) = (host.clone(), capturer.clone(), tab_id.to_owned());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            host.change(cx, |host| {
                run(host, &capturer, &tab);
            });
        }
    };
    let r = &theme.roles(Ground::Page);
    let act = if shared {
        Button::new("share-stop", "Stop Sharing", r)
            .on_click(press(|s, capturer, _| super::stop_sharing(s, capturer)))
    } else {
        Button::new("share-instead", "Share This Tab Instead", r)
            .kind(ButtonKind::Main)
            .on_click(press(super::share_instead))
    };
    let dismiss = Button::new("share-dismiss", "Dismiss", r).on_click(press(|s, capturer, tab| {
        s.media.state.shares.dismiss(capturer, tab)
    }));
    let row = div()
        .h(px(SHARE_BAR_HEIGHT as f32))
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(12.))
        .pr(px(8.))
        .border_b(px(0.5))
        .border_color(if theme.dark {
            rgba(0xFFFFFF1A)
        } else {
            rgba(0x00000014)
        })
        .child(
            div()
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(color(CAPTURE_RED))
                .child(
                    Icon::new("rectangle.inset.filled")
                        .size(9.)
                        .weight(700)
                        .color(rgba(0xFFFFFFFF)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(13.))
                .line_height(px(16.))
                .text_color(color(&theme.text_secondary))
                .child("Sharing\u{a0}")
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child(if shared { "this tab" } else { "another tab" }),
                )
                .child(SharedString::from(format!("\u{a0}with {domain}"))),
        )
        .child(act.size(ButtonSize::Small))
        .child(dismiss.size(ButtonSize::Small));
    Some(
        div()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .child(row)
            .h(px(SHARE_BAR_HEIGHT as f32 * progress))
            .into_any_element(),
    )
}
