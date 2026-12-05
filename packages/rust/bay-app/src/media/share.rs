//! A page's screen share: the picker of tabs, screens and windows over the page that asked (SharePicker.tsx), and the
//! bar over a shared tab's page and those it could move to (ShareBar.tsx).

use std::collections::HashMap;
use std::sync::Arc;

use bay_runtime::media::share::{
    DisplaySource, SourceKind, TAB_CHOICE, TabShare, origin_host, origin_site, picker_note,
    shareable_tabs,
};
use bay_runtime::media::{CAPTURE_RED, SHARE_BAR_HEIGHT, SHARE_PICKER_WIDTH};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, Image, ImageFormat, SharedString, Stateful,
    div, img, prelude::*, px, rgba,
};

use super::kit;
use super::popover::{Kind, MediaPopover, Panel};
use crate::app::Shell;
use crate::window::BrowserWindow;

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
pub fn share_picker(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    area: (f32, f32),
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.read(cx);
    shell.media.state.shares.request_of(tab_id)?;
    let kind = Kind::Share {
        tab_id: tab_id.to_owned(),
    };
    Some(super::popover::show(view, kind, theme, area, false, cx))
}

/// The tabs the asking page may share: those with a page of their own.
pub fn tabs_offered(shell: &Shell, tab_id: &str) -> Vec<String> {
    shareable_tabs(&shell.store, tab_id, |id| shell.live(id).is_some())
}

/// What the picker holds chosen, while it's still on offer.
pub fn chosen(shell: &Shell, tab_id: &str) -> Option<String> {
    let shares = &shell.media.state.shares;
    let choice = shares.selected.get(tab_id)?;
    let offered = match choice.strip_prefix(TAB_CHOICE) {
        Some(tab) => tabs_offered(shell, tab_id).iter().any(|t| t == tab),
        None => shares
            .sources
            .get(tab_id)
            .is_some_and(|s| s.iter().any(|s| s.id == *choice)),
    };
    offered.then(|| choice.clone())
}

fn app_icon(shell: &Entity<Shell>, pid: i64, cx: &mut App) -> Option<Arc<Image>> {
    shell.update(cx, |shell, _| {
        shell
            .media
            .share_views
            .icons
            .entry(pid)
            .or_insert_with(|| {
                let path = bay_engine::macos::media::app_path(pid)?;
                let png = bay_engine::macos::shell::file_icon(&path, 20.)?;
                Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
            })
            .clone()
    })
}

pub fn panel(view: &MediaPopover, tab_id: &str, cx: &mut Context<MediaPopover>) -> Option<Panel> {
    let shell = view.shell.clone();
    let theme = view.theme.clone();
    let (request, sources, tabs, choice) = {
        let s = shell.read(cx);
        let shares = &s.media.state.shares;
        let request = shares.request_of(tab_id)?.clone();
        let sources = shares.sources.get(tab_id).cloned().unwrap_or_default();
        (request, sources, tabs_offered(s, tab_id), chosen(s, tab_id))
    };
    let width = (SHARE_PICKER_WIDTH as f32).min(view.area.0 - 24.);
    let picker = Picker {
        shell: shell.clone(),
        tab_id: tab_id.to_owned(),
        choice: choice.clone(),
        theme: theme.clone(),
    };
    let tab_rows: Vec<AnyElement> = tabs
        .iter()
        .filter_map(|id| {
            let t = shell.read(cx).store.tabs.get(id)?.clone();
            let title = if t.title.is_empty() { &t.url } else { &t.title };
            let icon = kit::tab_icon(&shell, id, 16., &theme, cx);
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
    // Two in a row, within the popover's edge.
    let tile_width = (width - 1. - 20. - 12. - 8.) / 2.;
    let window_rows: Vec<AnyElement> = windows
        .iter()
        .map(|s| {
            let app = s.app.clone().filter(|a| !a.is_empty());
            let title = match (s.name.as_str(), &app) {
                ("", Some(app)) => app.clone(),
                ("", None) => "Window".to_owned(),
                (name, _) => name.to_owned(),
            };
            let icon = match s.pid.and_then(|pid| app_icon(&shell, pid, cx)) {
                Some(image) => img(image).size(px(20.)).into_any_element(),
                None => Icon::new("macwindow")
                    .size(14.)
                    .color(color(&theme.text_secondary))
                    .into_any_element(),
            };
            let icon = div()
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
                .into_any_element();
            picker.row(&s.id, icon, &title, app.filter(|a| *a != title))
        })
        .collect();
    let tab_chosen = choice.as_ref().is_some_and(|c| c.starts_with(TAB_CHOICE));
    let nothing = sources.is_empty() && tabs.is_empty();
    let list = div()
        .id("share-list")
        .max_h(px(340.))
        .mt(px(12.))
        .px(px(10.))
        .overflow_y_scroll()
        .when(!tab_rows.is_empty(), |d| {
            d.child(section("Tabs", &theme)).children(tab_rows)
        })
        .when(!screens.is_empty(), |d| {
            let title = if screens.len() == 1 {
                "Screen"
            } else {
                "Screens"
            };
            d.child(section(title, &theme)).child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .px(px(6.))
                    .children(screens.iter().map(|s| picker.screen(s, tile_width))),
            )
        })
        .when(!window_rows.is_empty(), |d| {
            d.child(section("Windows", &theme)).children(window_rows)
        })
        .when(nothing, |d| {
            d.child(
                div()
                    .p(px(12.))
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .text_center()
                    .text_color(color(&theme.text_secondary))
                    .child("Nothing can be shared right now."),
            )
        });
    let header = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(16.))
        .child(
            div()
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .bg(kit::quiet(theme.dark))
                .child(
                    Icon::new("rectangle.inset.filled.and.person.filled")
                        .size(15.)
                        .color(color(&theme.icon)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    kit::line(
                        format!("Share your screen with {}", origin_host(&request.origin)),
                        14.,
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    div()
                        .mt(px(1.))
                        .text_size(px(11.5))
                        .line_height(px(14.))
                        .text_color(color(&theme.text_secondary))
                        .child(picker_note(request.audio, tab_chosen)),
                ),
        );
    let (cancel, share) = (picker.clone(), picker);
    let body = div()
        .pt(px(16.))
        .pb(px(12.))
        .child(header)
        .child(list)
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .px(px(16.))
                .mt(px(12.))
                .child(
                    kit::prompt_button("share-cancel", "Cancel", false, &theme)
                        .on_click(move |_, _, cx| cancel.answer(None, cx)),
                )
                .child(
                    kit::prompt_button("share-share", "Share", true, &theme)
                        .when(choice.is_none(), |b| b.opacity(0.4).pointer_events_none())
                        .when_some(choice, |b, choice| {
                            b.on_click(move |_, _, cx| share.answer(Some(&choice), cx))
                        }),
                ),
        );
    Some(Panel {
        left: (view.area.0 - width) / 2.,
        top: 4.,
        width,
        opening: request.id,
        body: body.into_any_element(),
    })
}

fn section(title: &'static str, theme: &Theme) -> Div {
    div()
        .px(px(8.))
        .my(px(6.))
        .text_size(px(11.))
        .line_height(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_secondary))
        .child(title)
}

/// The open picker: its rows choose on a click and share on a double click.
#[derive(Clone)]
struct Picker {
    shell: Entity<Shell>,
    tab_id: String,
    choice: Option<String>,
    theme: Theme,
}

impl Picker {
    fn answer(&self, choice: Option<&str>, cx: &mut App) {
        self.shell.update(cx, |shell, cx| {
            super::answer_share(shell, &self.tab_id, choice);
            shell.changed(cx);
        });
    }

    fn selected(&self, id: &str) -> bool {
        self.choice.as_deref() == Some(id)
    }

    /// A choice's frame: its fill when chosen or under the pointer, and its clicks.
    fn choice(&self, id: &str) -> Stateful<Div> {
        let theme = &self.theme;
        let selected = self.selected(id);
        let (picker, id) = (self.clone(), id.to_owned());
        div()
            .id(SharedString::from(format!("share:{id}")))
            .when(selected, |d| {
                d.bg(if theme.dark {
                    rgba(0xFFFFFF24)
                } else {
                    rgba(0x00000014)
                })
            })
            .when(!selected, |d| d.hover(|d| d.bg(color(&theme.row_hover))))
            .on_click(move |event, _, cx| {
                if event.click_count() > 1 {
                    return picker.answer(Some(&id), cx);
                }
                picker.shell.update(cx, |shell, cx| {
                    let selected = &mut shell.media.state.shares.selected;
                    selected.insert(picker.tab_id.clone(), id.clone());
                    shell.changed(cx);
                });
            })
    }

    fn row(&self, id: &str, icon: AnyElement, title: &str, note: Option<String>) -> AnyElement {
        let theme = &self.theme;
        self.choice(id)
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(8.))
            .rounded(px(7.))
            .child(icon)
            .child(kit::line(title.to_owned(), 13.))
            .when_some(note, |d, note| {
                d.child(
                    kit::line(note, 12.)
                        .flex_none()
                        .text_color(color(&theme.text_secondary)),
                )
            })
            .child(div().flex_1())
            .when(self.selected(id), |d| {
                d.child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new("checkmark")
                                .size(11.)
                                .weight(600)
                                .color(color(&theme.accent)),
                        ),
                )
            })
            .into_any_element()
    }

    fn screen(&self, s: &DisplaySource, width: f32) -> AnyElement {
        let theme = &self.theme;
        let selected = self.selected(&s.id);
        let aspect = if s.width > 0. && s.height > 0. {
            (s.height / s.width) as f32
        } else {
            10. / 16.
        };
        let preview = width - 16.;
        self.choice(&s.id)
            .w(px(width))
            .p(px(8.))
            .flex()
            .flex_col()
            .items_center()
            .rounded(px(10.))
            .child(
                div()
                    .w(px(preview))
                    .h(px((preview * aspect).min(80.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border(px(if selected { 2. } else { 1. }))
                    .border_color(if selected {
                        color(&theme.accent)
                    } else if theme.dark {
                        rgba(0xFFFFFF26)
                    } else {
                        rgba(0x0000001F)
                    })
                    .bg(if theme.dark {
                        rgba(0xFFFFFF0D)
                    } else {
                        rgba(0x00000008)
                    })
                    .child(
                        Icon::new("display")
                            .size(22.)
                            .color(color(&theme.text_secondary)),
                    ),
            )
            .child(kit::line(s.name.clone(), 12.).max_w(px(preview)).mt(px(6.)))
            .when(s.width > 0., |d| {
                d.child(
                    kit::line(format!("{} × {}", s.width, s.height), 10.5)
                        .font_features(super::seek::tabular())
                        .text_color(color(&theme.text_tertiary)),
                )
            })
            .into_any_element()
    }
}

// MARK: The bar

/// The bar over a tab's page while a page captures this tab, or another it could capture instead. It opens and closes
/// by its height, pushing the page down.
pub fn share_bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let shell = view.shell.clone();
    let reduced = cx.reduce_motion();
    let now = crate::motion::now();
    let (capturer, share, host, progress, moving) = shell.update(cx, |shell, _| {
        let media = &shell.media;
        if media.state.shares.tab_shares.is_empty() && media.share_views.bars.is_empty() {
            return None;
        }
        let found = media
            .state
            .shares
            .share_for(&shell.store, tab_id, |id| media.state.capturing_screen(id))
            .map(|(capturer, share)| (capturer, share.clone()));
        let bars = &mut shell.media.share_views.bars;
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
        // The last share shown stays while the bar closes.
        let shares = &shell.media.state.shares;
        let gone = shares
            .share_for(&shell.store, tab_id, |id| {
                shell.media.state.capturing_screen(id)
            })
            .is_none();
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
        let url = shell.store.tabs.get(&bar.capturer).map(|t| t.url.as_str());
        let origin = if bar.share.origin.is_empty() {
            url.unwrap_or_default()
        } else {
            &bar.share.origin
        };
        let host = origin_site(origin);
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
    let press = |run: fn(&mut Shell, &str, &str)| {
        let (shell, capturer, tab) = (shell.clone(), capturer.clone(), tab_id.to_owned());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            shell.update(cx, |shell, cx| {
                run(shell, &capturer, &tab);
                shell.changed(cx);
            });
        }
    };
    let act = if shared {
        kit::prompt_button("share-stop", "Stop Sharing", false, theme)
            .on_click(press(|s, capturer, _| super::stop_sharing(s, capturer)))
    } else {
        kit::prompt_button("share-instead", "Share This Tab Instead", true, theme)
            .on_click(press(super::share_instead))
    };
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
                .child(SharedString::from(format!("\u{a0}with {host}"))),
        )
        .child(act)
        .child(
            kit::prompt_button("share-dismiss", "Dismiss", false, theme).on_click(press(
                |s, capturer, tab| s.media.state.shares.dismiss(capturer, tab),
            )),
        );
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
