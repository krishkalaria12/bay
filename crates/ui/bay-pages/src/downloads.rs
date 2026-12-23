//! bay://downloads (components/pages/DownloadsPage.tsx): the window's downloads as cards, newest first, searched as
//! typed, each with its file's icon, its progress or size, and what can be done with it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bay_platform::files::FileAction;
use bay_platform::files::file_action;
use bay_platform::files::file_icon;
use bay_runtime::downloads::{
    clear_label, download_status, is_finished, matches, matching, progress,
};
use bay_runtime::history_page::host_label;
use bay_runtime::open::OpenMode;
use bay_state::model::Download;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, ListItem, MenuItem, color, virtual_list};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Image, ImageFormat, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, img, prelude::FluentBuilder, px, relative,
};

use super::{empty_state, open_from_page, page_header, page_theme, search_box};
use crate::Host;
use bay_host::{AppHost, FeatureOutcome, HostExt, Toast};
use bay_widgets::controls::button;

const PAGE_WIDTH: f32 = 880.;
// DownloadCard's 14 pt inset, 1 pt border, three text lines and two 3 pt gaps.
const CARD: f32 = 81.;
const GAP: f32 = 8.;
const ICON: f32 = 36.;

/// The Finder's icons by file (or kind) and size, drawn once.
type IconCache = HashMap<(String, u32), Option<Arc<Image>>>;

thread_local! {
    static ICONS: RefCell<IconCache> = RefCell::new(HashMap::new());
    static PRESSED_FILE: RefCell<Option<(String, gpui::Point<gpui::Pixels>)>> = const { RefCell::new(None) };
    static DRAGGED_FILE: Cell<bool> = const { Cell::new(false) };
}

/// The Finder's icon for the file or app; None where the system has none to give.
pub fn file_icon_image(path: &str, size: f32) -> Option<Arc<Image>> {
    let key = (
        if path.is_empty() {
            "file.bin".to_owned()
        } else {
            path.to_owned()
        },
        size as u32,
    );
    ICONS.with_borrow_mut(|icons| {
        if let Some(Some(image)) = icons.get(&key) {
            return Some(image.clone());
        }
        let image = file_icon(&key.0, f64::from(size))
            .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
        icons.insert(key, image.clone());
        image
    })
}

/// The file's icon (FileIcon): the Finder's, else a document symbol.
pub fn file_icon_element(path: &str, size: f32, theme: &Theme) -> AnyElement {
    match file_icon_image(path, size) {
        Some(image) => img(image).size(px(size)).into_any_element(),
        None => Icon::new("doc")
            .size(size * 0.62)
            .color(color(&theme.icon))
            .into_any_element(),
    }
}

/// A download's menu (downloadMenu).
pub fn download_menu(host: &Host, window_id: &str, d: &Download, cx: &mut App) {
    let exists = is_finished(d) && file_action(FileAction::Exists, &d.path);
    let when_done = host.open_when_done(&d.id, cx);
    let mut items = if d.state == "downloading" {
        vec![
            MenuItem::action("whenDone", "Open When Done").checked(when_done),
            MenuItem::action(
                if d.paused == Some(true) {
                    "resume"
                } else {
                    "pause"
                },
                if d.paused == Some(true) {
                    "Resume"
                } else {
                    "Pause"
                },
            ),
            MenuItem::action("cancel", "Cancel"),
        ]
    } else {
        vec![
            MenuItem::action("open", "Open").enabled(exists),
            MenuItem::action("reveal", "Show in Finder").enabled(exists),
            MenuItem::action("copyFile", "Copy File").enabled(exists),
            MenuItem::action("copyPath", "Copy Path").enabled(is_finished(d) && !d.path.is_empty()),
        ]
    };
    let tidy = super::tidy_name::suggestion(host, d, cx);
    if let Some(t) = &tidy {
        items.push(MenuItem::action(
            "tidy",
            format!("Rename to “{}”", t.filename),
        ));
    }
    items.extend([
        MenuItem::separator(),
        MenuItem::action("copy", "Copy Download Link"),
        MenuItem::action("page", "Show All Downloads"),
        MenuItem::separator(),
    ]);
    if exists {
        items.push(MenuItem::action("trash", "Move to Trash"));
    }
    items.push(MenuItem::action("remove", "Remove from List").enabled(d.state != "downloading"));
    let (id, path, url) = (d.id.clone(), d.path.clone(), d.url.clone());
    super::window_menu(host, window_id, items, cx, move |host, w, choice, cx| {
        let Some(d) = host
            .store(cx)
            .downloads
            .iter()
            .find(|d| d.id == id && d.path == path && d.url == url)
            .cloned()
        else {
            return;
        };
        let d = &d;
        match choice {
            Some(command @ ("pause" | "resume" | "cancel")) => {
                host.download_command(command, &id, cx);
            }
            Some("whenDone") => host.toggle_open_when_done(&id, cx),
            Some("open") => {
                file_action(FileAction::Open, &path);
            }
            Some("reveal") => {
                file_action(FileAction::Reveal, &path);
            }
            Some("copyFile") => {
                file_action(FileAction::Copy, &path);
            }
            Some("copyPath") => bay_widgets::copy_text(&path, cx),
            Some("copy") => bay_widgets::copy_text(&url, cx),
            Some("page") => host.edit(cx, |b| {
                bay_runtime::pages::open_internal_page(b, w, "downloads")
            }),
            Some("trash") => {
                let host = host.clone();
                bay_platform::answer(
                    cx,
                    |done| bay_platform::files::perform(FileAction::Trash, &path, done),
                    move |ok, cx| {
                        if ok {
                            host.edit(cx, |b| b.remove_download(&id));
                        }
                    },
                );
            }
            Some("remove") => host.edit(cx, |b| b.remove_download(&id)),
            Some("tidy") => {
                if let Some(t) = &tidy {
                    host.rename_by_hand(d, t, w, cx);
                }
            }
            _ => {}
        }
    });
}

pub struct DownloadsPage {
    host: Host,
    window_id: String,
    search: Entity<TextInput>,
    positions: bay_widgets::PanelPositions,
}

impl DownloadsPage {
    pub fn new(host: Host, window_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search downloads", cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        host.observe(cx).detach();
        Self {
            host,
            window_id: window_id.to_owned(),
            search,
            positions: Default::default(),
        }
    }
}

/// Clears the finished downloads the window shows that match the search, and offers them back for a moment.
pub fn clear<H: AppHost + ?Sized + 'static>(
    host: &Rc<H>,
    window_id: &str,
    query: &str,
    cx: &mut App,
) {
    let cleared = host.edit(cx, |b| b.clear_downloads(window_id, |d| matches(d, query)));
    let title = match cleared.count() {
        0 => return,
        1 => "Cleared 1 download".to_owned(),
        n => format!("Cleared {n} downloads"),
    };
    host.finished(host.sharing_period(), FeatureOutcome::DownloadsCleared);
    let (undo, window) = (host.clone(), window_id.to_owned());
    let toast = Toast::new("arrow.down.circle", title).action("Undo", move |cx| {
        undo.edit(cx, |b| b.restore_downloads(&window, cleared.clone()));
        undo.finished(undo.sharing_period(), FeatureOutcome::DownloadsRestored);
    });
    host.toast(cx, window_id, toast);
}

impl Render for DownloadsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        super::style_search(&self.search, &theme, cx);
        let query = self.search.read(cx).text().to_owned();
        let (downloads, cleared) = {
            let b = self.host.store(cx);
            let all = b.downloads_in(&self.window_id);
            let shown: Vec<Download> = matching(&all, &query).into_iter().cloned().collect();
            (shown, all.is_empty())
        };
        let clearable = downloads
            .iter()
            .filter(|d| d.state != "downloading")
            .count();
        let actions: Vec<AnyElement> = if clearable == 0 {
            Vec::new()
        } else {
            vec![
                button(
                    "downloads-clear",
                    &clear_label(&query, clearable),
                    false,
                    &theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let query = this.search.read(cx).text().to_owned();
                    clear(&this.host, &this.window_id, &query, cx);
                }))
                .into_any_element(),
            ]
        };
        let header = page_header(
            &theme,
            "Downloads",
            search_box(&theme, self.search.clone().into_any_element()),
            actions,
        );
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .line_height(gpui::relative(1.2))
            .child(header);
        let scroll = self.positions.get("downloads", &query);
        if downloads.is_empty() {
            scroll.clear();
            if cleared {
                self.positions.clear("downloads");
            }
            let title = if query.trim().is_empty() {
                "Files you download appear here"
            } else {
                "No search results found"
            };
            return page.child(empty_state(&theme, "arrow.down.circle", title, None));
        }
        let items: Vec<ListItem> = std::iter::once(ListItem::new("top", GAP))
            .chain(
                downloads
                    .iter()
                    .map(|d| ListItem::new(d.id.clone(), card_height(d) + GAP)),
            )
            .chain([ListItem::new("bottom", 40.)])
            .collect();
        let ctx = Rc::new((self.host.clone(), self.window_id.clone(), theme));
        let downloads = Rc::new(downloads);
        page.child(div().flex_1().min_h_0().child(virtual_list(
            "downloads-list",
            &items,
            scroll.list(&items),
            {
                move |range, _, cx| {
                    range
                        .map(|i| match i.checked_sub(1).and_then(|i| downloads.get(i)) {
                            Some(d) => download_card(&ctx, d, cx),
                            None => div().into_any_element(),
                        })
                        .collect()
                }
            },
        )))
    }
}

/// A running download's bar, its share filled: the accent, or grey while paused.
pub fn progress_bar(theme: &Theme, d: &Download, top: f32) -> gpui::Div {
    let fill = if d.paused == Some(true) {
        &theme.text_tertiary
    } else {
        &theme.accent
    };
    div()
        .h(px(3.))
        .mt(px(top))
        .rounded(px(1.5))
        .bg(color(&theme.row_hover))
        .child(
            div()
                .h_full()
                .w(relative(progress(d).max(0.03) as f32))
                .rounded(px(1.5))
                .bg(color(fill)),
        )
}

fn card_height(download: &Download) -> f32 {
    // Progress adds a 3 pt track, its 3 pt top margin and a third 3 pt gap.
    CARD + if download.state == "downloading" {
        9.
    } else {
        0.
    }
}

fn download_card(ctx: &Rc<(Host, String, Rc<Theme>)>, d: &Download, cx: &App) -> AnyElement {
    let (host, window_id, theme) = (&ctx.0, &ctx.1, &ctx.2);
    let form = form_colors(theme.dark);
    let running = d.state == "downloading";
    let finished = is_finished(d);
    let file_there = !finished || file_action(FileAction::Exists, &d.path);
    let done = finished && file_there;
    let paused = d.paused == Some(true);
    let group: SharedString = "download-card".into();
    let name = if d.filename.is_empty() {
        "Preparing…".to_owned()
    } else {
        d.filename.clone()
    };

    let buttons: Vec<AnyElement> = if running {
        let (s1, s2, id1, id2) = (host.clone(), host.clone(), d.id.clone(), d.id.clone());
        vec![
            button(
                SharedString::from(format!("dl-pause-{}", d.id)),
                if paused { "Resume" } else { "Pause" },
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                let command = if paused { "resume" } else { "pause" };
                s1.download_command(command, &id1, cx);
            })
            .into_any_element(),
            button(
                SharedString::from(format!("dl-cancel-{}", d.id)),
                "Cancel",
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                s2.download_command("cancel", &id2, cx);
            })
            .into_any_element(),
        ]
    } else if done {
        let path = d.path.clone();
        let tidy = super::tidy_name::suggestion(host, d, cx);
        let tidy_button = tidy.map(|t| {
            let (host, d, w) = (host.clone(), d.clone(), window_id.clone());
            button(
                SharedString::from(format!("dl-tidy-{}", d.id)),
                "Tidy Name",
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                host.rename_by_hand(&d, &t, &w, cx);
            })
            .into_any_element()
        });
        tidy_button
            .into_iter()
            .chain([button(
                SharedString::from(format!("dl-reveal-{}", d.id)),
                "Show in Finder",
                false,
                theme,
            )
            .on_click(move |_, _, _| {
                file_action(FileAction::Reveal, &path);
            })
            .into_any_element()])
            .collect()
    } else {
        Vec::new()
    };

    let small_button = |id: String, icon: &str, size: f32, tooltip: &'static str| {
        bay_widgets::controls::icon_button(id, icon, size, 26., 6., tooltip, theme)
    };

    let card = div()
        .id(SharedString::from(format!("download-{}", d.id)))
        .group(group)
        .w(px(PAGE_WIDTH - 32.))
        .max_w_full()
        .h(px(card_height(d)))
        .flex()
        .items_center()
        .gap(px(14.))
        .p(px(14.))
        .rounded(px(12.))
        .bg(color(form.group))
        .hover(|s| s.bg(color(&theme.row_hover)))
        .border(px(1.))
        .border_color(color(form.group_border))
        .when(file_there, |card| {
            let (id, w, path) = (d.id.clone(), window_id.clone(), d.path.clone());
            let pressed_id = id.clone();
            let host = host.clone();
            card.on_mouse_down(gpui::MouseButton::Left, move |event, _, _| {
                PRESSED_FILE.set(Some((pressed_id.clone(), event.position)));
                DRAGGED_FILE.set(false);
            })
            .on_mouse_move(move |event, _, cx| {
                if event.pressed_button != Some(gpui::MouseButton::Left) {
                    PRESSED_FILE.set(None);
                    return;
                }
                let dragged = PRESSED_FILE.with_borrow(|pressed| {
                    pressed.as_ref().is_some_and(|(pressed_id, from)| {
                        *pressed_id == id
                            && f32::from(event.position.x - from.x)
                                .hypot(f32::from(event.position.y - from.y))
                                > 4.
                    })
                });
                if dragged {
                    PRESSED_FILE.set(None);
                    DRAGGED_FILE.set(true);
                    cx.stop_propagation();
                    host.drag_out(&w, &path);
                }
            })
        })
        .on_mouse_down(gpui::MouseButton::Right, {
            let (host, w, d) = (host.clone(), window_id.clone(), d.clone());
            move |_, _, cx| {
                cx.stop_propagation();
                download_menu(&host, &w, &d, cx);
            }
        })
        .child(
            div()
                .flex_none()
                .size(px(ICON))
                .when(!file_there, |d| d.opacity(0.45))
                .child(file_icon_element(
                    if d.path.is_empty() {
                        &d.filename
                    } else {
                        &d.path
                    },
                    ICON,
                    theme,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .id(SharedString::from(format!("dl-name-{}", d.id)))
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(if file_there {
                            &theme.text_primary
                        } else {
                            &theme.text_secondary
                        }))
                        .when(!file_there, |d| d.line_through())
                        .when(done, |el| {
                            let path = d.path.clone();
                            el.cursor_pointer().on_click(move |_, _, _| {
                                if !DRAGGED_FILE.get() {
                                    file_action(FileAction::Open, &path);
                                }
                            })
                        })
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("dl-host-{}", d.id)))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_tertiary))
                        .cursor_pointer()
                        .on_click({
                            let (host, w, url) = (host.clone(), window_id.clone(), d.url.clone());
                            move |_, _, cx| {
                                open_from_page(&host, &w, &url, OpenMode::Foreground, cx)
                            }
                        })
                        .child(SharedString::from(host_label(&d.url))),
                )
                .when(running, |el| el.child(progress_bar(theme, d, 3.)))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(download_status(d, file_there))),
                ),
        )
        .map(|el| {
            if running {
                el.child(div().flex_none().flex().gap(px(8.)).children(buttons))
            } else {
                el.children(buttons)
            }
        })
        .child(
            small_button(format!("dl-more-{}", d.id), "ellipsis", 13., "More actions").on_click({
                let (host, w, d) = (host.clone(), window_id.clone(), d.clone());
                move |_, _, cx| download_menu(&host, &w, &d, cx)
            }),
        )
        .when(!running, |el| {
            el.child(
                small_button(
                    format!("dl-remove-{}", d.id),
                    "xmark",
                    11.,
                    "Remove from List",
                )
                .on_click({
                    let (host, id) = (host.clone(), d.id.clone());
                    move |_, _, cx| host.edit(cx, |b| b.remove_download(&id))
                }),
            )
        });
    div()
        .size_full()
        .flex()
        .justify_center()
        .child(card)
        .into_any_element()
}
