//! bay://downloads (components/pages/DownloadsPage.tsx): the window's downloads as cards, newest first, searched as
//! typed, each with its file's icon, its progress or size, and what can be done with it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::platform::files::FileAction;
use crate::platform::files::file_action;
use crate::platform::files::file_icon;
use bay_runtime::downloads::{download_status, is_finished, matching, progress};
use bay_runtime::history_page::host_label;
use bay_runtime::open::OpenMode;
use bay_state::model::Download;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, ListItem, MenuItem, color, virtual_list};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Image, ImageFormat, InteractiveElement,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, div, img, prelude::FluentBuilder, px, relative,
};

use super::{button, empty_state, open_from_page, page_header, page_theme, search_box};
use crate::app::{Shell, update_store};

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

/// The file's icon (FileIcon): the Finder's, else a document symbol.
pub fn file_icon_element(path: &str, size: f32, theme: &Theme) -> AnyElement {
    let key = (
        if path.is_empty() {
            "file.bin".to_owned()
        } else {
            path.to_owned()
        },
        size as u32,
    );
    let image = ICONS.with_borrow_mut(|icons| {
        if let Some(Some(image)) = icons.get(&key) {
            return Some(image.clone());
        }
        let image = file_icon(&key.0, f64::from(size))
            .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
        icons.insert(key, image.clone());
        image
    });
    match image {
        Some(image) => img(image).size(px(size)).into_any_element(),
        None => Icon::new("doc")
            .size(size * 0.62)
            .color(color(&theme.icon))
            .into_any_element(),
    }
}

/// A download's menu (downloadMenu).
pub fn download_menu(shell: &Entity<Shell>, window_id: &str, d: &Download, cx: &mut App) {
    let exists = is_finished(d) && file_action(FileAction::Exists, &d.path);
    let when_done = shell.read(cx).engine.open_when_done.contains(&d.id);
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
    let tidy = super::tidy_name::suggestion(shell, d, cx);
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
    let (id, path, url, w) = (
        d.id.clone(),
        d.path.clone(),
        d.url.clone(),
        window_id.to_owned(),
    );
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let weak = shell.downgrade();
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell.read(cx).store.windows.contains_key(&w) {
            return;
        };
        let Some(d) = shell
            .read(cx)
            .store
            .downloads
            .iter()
            .find(|d| d.id == id && d.path == path && d.url == url)
            .cloned()
        else {
            return;
        };
        let shell = &shell;
        let d = &d;
        match choice.as_deref() {
            Some(command @ ("pause" | "resume" | "cancel")) => {
                shell.update(cx, |shell, _| {
                    shell.engine.download_command(&shell.store, command, &id)
                });
            }
            Some("whenDone") => shell.update(cx, |shell, _| {
                if !shell.engine.open_when_done.remove(&id) {
                    shell.engine.open_when_done.insert(id.clone());
                }
            }),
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
            Some("page") => update_store(shell, cx, |b| {
                crate::commands::open_internal_page(b, &w, "downloads")
            }),
            Some("trash") => {
                let shell = shell.clone();
                crate::platform::answer(
                    cx,
                    |done| crate::platform::files::perform(FileAction::Trash, &path, done),
                    move |ok, cx| {
                        if ok {
                            update_store(&shell, cx, |b| b.remove_download(&id));
                        }
                    },
                );
            }
            Some("remove") => update_store(shell, cx, |b| b.remove_download(&id)),
            Some("tidy") => {
                if let Some(t) = &tidy {
                    crate::tidy::downloads::rename_by_hand(shell, d, t, &w, cx);
                }
            }
            _ => {}
        }
    });
}

pub struct DownloadsPage {
    shell: Entity<Shell>,
    window_id: String,
    search: Entity<TextInput>,
    scroll: ScrollHandle,
}

impl DownloadsPage {
    pub fn new(
        shell: Entity<Shell>,
        window_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search downloads", cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        cx.observe_in(&shell, window, |_, _, _, cx| cx.notify())
            .detach();
        Self {
            shell,
            window_id: window_id.to_owned(),
            search,
            scroll: ScrollHandle::new(),
        }
    }
}

impl Render for DownloadsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(&self.shell, &self.window_id, window, cx);
        self.search.update(cx, |field, cx| {
            field.style(color(&theme.text_tertiary).into(), 13., cx);
            field.set_metrics(16., 0., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
        let query = self.search.read(cx).text().to_owned();
        let (downloads, all_running) = {
            let b = &self.shell.read(cx).store;
            let all = b.downloads_in(&self.window_id);
            let running = all.iter().all(|d| d.state == "downloading");
            let shown: Vec<Download> = matching(&all, &query).into_iter().cloned().collect();
            (shown, running)
        };
        let actions: Vec<AnyElement> = if all_running {
            Vec::new()
        } else {
            vec![
                button("downloads-clear", "Clear All", false, &theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let w = this.window_id.clone();
                        update_store(&this.shell, cx, |b| b.clear_downloads(Some(&w)));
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
        if downloads.is_empty() {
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
        let ctx = Rc::new((self.shell.clone(), self.window_id.clone(), theme));
        let downloads = Rc::new(downloads);
        page.child(div().flex_1().min_h_0().child(virtual_list(
            "downloads-list",
            &items,
            &self.scroll,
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

fn card_height(download: &Download) -> f32 {
    // Progress adds a 3 pt track, its 3 pt top margin and a third 3 pt gap.
    CARD + if download.state == "downloading" {
        9.
    } else {
        0.
    }
}

fn download_card(
    ctx: &Rc<(Entity<Shell>, String, Rc<Theme>)>,
    d: &Download,
    cx: &App,
) -> AnyElement {
    let (shell, window_id, theme) = (&ctx.0, &ctx.1, &ctx.2);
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
        let (s1, s2, id1, id2) = (shell.clone(), shell.clone(), d.id.clone(), d.id.clone());
        vec![
            button(
                SharedString::from(format!("dl-pause-{}", d.id)),
                if paused { "Resume" } else { "Pause" },
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                let command = if paused { "resume" } else { "pause" };
                s1.update(cx, |shell, _| {
                    shell.engine.download_command(&shell.store, command, &id1)
                });
            })
            .into_any_element(),
            button(
                SharedString::from(format!("dl-cancel-{}", d.id)),
                "Cancel",
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                s2.update(cx, |shell, _| {
                    shell.engine.download_command(&shell.store, "cancel", &id2)
                });
            })
            .into_any_element(),
        ]
    } else if done {
        let path = d.path.clone();
        let tidy = super::tidy_name::suggestion(shell, d, cx);
        let tidy_button = tidy.map(|t| {
            let (shell, d, w) = (shell.clone(), d.clone(), window_id.clone());
            button(
                SharedString::from(format!("dl-tidy-{}", d.id)),
                "Tidy Name",
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                crate::tidy::downloads::rename_by_hand(&shell, &d, &t, &w, cx);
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
        super::icon_button(id, icon, size, 26., 6., tooltip, theme)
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
                    crate::desktop::files::drag_out(&w, &path, None);
                }
            })
        })
        .on_mouse_down(gpui::MouseButton::Right, {
            let (shell, w, d) = (shell.clone(), window_id.clone(), d.clone());
            move |_, _, cx| {
                cx.stop_propagation();
                download_menu(&shell, &w, &d, cx);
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
                            let (shell, w, url) = (shell.clone(), window_id.clone(), d.url.clone());
                            move |_, _, cx| {
                                open_from_page(&shell, &w, &url, OpenMode::Foreground, cx)
                            }
                        })
                        .child(SharedString::from(host_label(&d.url))),
                )
                .when(running, |el| {
                    el.child(
                        div()
                            .h(px(3.))
                            .mt(px(3.))
                            .rounded(px(1.5))
                            .bg(color(&theme.row_hover))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(progress(d).max(0.03) as f32))
                                    .rounded(px(1.5))
                                    .bg(color(if paused {
                                        &theme.text_tertiary
                                    } else {
                                        &theme.accent
                                    })),
                            ),
                    )
                })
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
                let (shell, w, d) = (shell.clone(), window_id.clone(), d.clone());
                move |_, _, cx| download_menu(&shell, &w, &d, cx)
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
                    let (shell, id) = (shell.clone(), d.id.clone());
                    move |_, _, cx| update_store(&shell, cx, |b| b.remove_download(&id))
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
