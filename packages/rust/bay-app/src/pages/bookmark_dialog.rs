//! The bookmark dialogs (components/bookmarks/EditBookmarkDialog.tsx, BookmarkDialog.tsx): the sheet that adds,
//! edits or renames, and ⌘D's panel under the address that names and files the page's bookmark (or Bookmark All
//! Tabs…'s, which saves the window's pages as a folder). The window shows one when the shell asks.

use std::collections::HashSet;

use bay_runtime::bookmark_dialog::{
    Dialog, DialogRequest, editor_heading, editor_valid, finish_panel, save_editor,
};
use bay_runtime::bookmarks_page::{expanded_for, folder_rows};
use bay_state::store::BookmarkNode;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, actions, div, prelude::FluentBuilder, px,
};

use super::{button, page_theme};
use crate::app::{Shell, update_store};

actions!(bookmark_dialog, [Close, Submit]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some("BookmarkDialog")),
        KeyBinding::new("enter", Submit, Some("BookmarkDialog")),
    ]);
}

/// Where ⌘D's panel sits: under the sidebar's address field, else under the toolbar's end.
#[derive(Clone, Copy, Default)]
pub struct Anchor {
    pub under_field: bool,
    pub right: bool,
    pub sidebar_width: f32,
}

pub struct BookmarkDialogView {
    shell: Entity<Shell>,
    request: DialogRequest,
    name: Entity<TextInput>,
    url: Entity<TextInput>,
    /// A new folder's name, while one is being made (the panel's New Folder).
    new_folder: Option<Entity<TextInput>>,
    space_id: Option<String>,
    folder: Option<String>,
    expanded: HashSet<String>,
    focus: FocusHandle,
    pub anchor: Anchor,
}

impl BookmarkDialogView {
    pub fn new(
        shell: Entity<Shell>,
        request: DialogRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let b = &shell.read(cx).store;
        let (title, url, space_id, folder) = match &request.dialog {
            Dialog::Editor {
                bookmark_id,
                space_id,
                parent_id,
                ..
            } => {
                let node = bookmark_id
                    .as_ref()
                    .and_then(|id| b.bookmarks.nodes.get(id));
                let (title, url) = match node {
                    Some(BookmarkNode::Url { title, url, .. }) => (title.clone(), url.clone()),
                    Some(BookmarkNode::Folder { title, .. }) => (title.clone(), String::new()),
                    None => (String::new(), String::new()),
                };
                let folder = node
                    .and_then(|n| n.parent_id().map(str::to_owned))
                    .or_else(|| parent_id.clone())
                    .or_else(|| b.bookmarks.roots.get(space_id).map(|r| r.bar.clone()));
                (title, url, Some(space_id.clone()), folder)
            }
            Dialog::Page { bookmark_id } => {
                let node = b.bookmarks.nodes.get(bookmark_id);
                let title = match node {
                    Some(BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. }) => {
                        title.clone()
                    }
                    None => String::new(),
                };
                let space = bay_runtime::bookmark_dialog::space_of_node(b, bookmark_id);
                (
                    title,
                    String::new(),
                    space,
                    node.and_then(|n| n.parent_id().map(str::to_owned)),
                )
            }
            Dialog::AllTabs { space_id, .. } => (
                String::new(),
                String::new(),
                Some(space_id.clone()),
                b.bookmarks.roots.get(space_id).map(|r| r.bar.clone()),
            ),
        };
        let expanded = space_id
            .as_ref()
            .and_then(|s| b.bookmarks.roots.get(s))
            .map(|roots| expanded_for(&b.bookmarks, roots, folder.as_deref()))
            .unwrap_or_default();
        let placeholder = match &request.dialog {
            Dialog::AllTabs { .. } => "Tabs",
            _ => "Name",
        };
        let name = cx.new(|cx| {
            let mut field = TextInput::new(placeholder, cx);
            field.set_text(title, cx);
            field
        });
        let url = cx.new(|cx| {
            let mut field = TextInput::new("https://", cx);
            field.set_text(url, cx);
            field.move_to_end(cx);
            field
        });
        for field in [&name, &url] {
            cx.subscribe_in(field, window, |_, _, _: &TextChanged, _, cx| cx.notify())
                .detach();
        }
        // ⌘D's bookmark removed elsewhere closes its panel.
        cx.observe_in(&shell, window, |this: &mut Self, shell, _, cx| {
            if let Dialog::Page { bookmark_id } = &this.request.dialog
                && !shell
                    .read(cx)
                    .store
                    .bookmarks
                    .nodes
                    .contains_key(bookmark_id)
            {
                this.close(cx);
            }
            cx.notify();
        })
        .detach();
        window.focus(&name.focus_handle(cx), cx);
        Self {
            shell,
            request,
            name,
            url,
            new_folder: None,
            space_id,
            folder,
            expanded,
            focus: cx.focus_handle(),
            anchor: Anchor::default(),
        }
    }

    pub fn request(&self) -> &DialogRequest {
        &self.request
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let request = self.request.clone();
        self.shell.update(cx, |shell, cx| {
            if shell.bookmark_dialog.as_ref() == Some(&request) {
                shell.bookmark_dialog = None;
                cx.notify();
            }
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.new_folder.clone() {
            return self.create_folder(&field, window, cx);
        }
        let (name, url) = (
            self.name.read(cx).text().to_owned(),
            self.url.read(cx).text().to_owned(),
        );
        let (dialog, folder) = (self.request.dialog.clone(), self.folder.clone());
        match dialog {
            Dialog::Editor { .. } => {
                let mut saved = false;
                update_store(&self.shell, cx, |b| {
                    saved = save_editor(b, &dialog, &name, &url, folder.as_deref())
                });
                if !saved {
                    return;
                }
            }
            _ => update_store(&self.shell, cx, |b| {
                finish_panel(b, &dialog, &name, folder.as_deref())
            }),
        }
        self.close(cx);
    }

    /// The panel's Escape and its backdrop: the page's bookmark as named so far is kept (BookmarkDialog's `done`);
    /// the sheet's cancel.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_folder.take().is_some() {
            window.focus(&self.name.focus_handle(cx), cx);
            return cx.notify();
        }
        match self.request.dialog {
            Dialog::Page { .. } => self.submit(window, cx),
            _ => self.close(cx),
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if let Dialog::Page { bookmark_id } = self.request.dialog.clone() {
            update_store(&self.shell, cx, |b| b.remove_bookmark(&bookmark_id));
        }
        self.close(cx);
    }

    fn start_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| TextInput::new("Folder name", cx));
        window.focus(&field.focus_handle(cx), cx);
        self.new_folder = Some(field);
        cx.notify();
    }

    fn create_folder(
        &mut self,
        field: &Entity<TextInput>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = field.read(cx).text().trim().to_owned();
        let Some(space) = self.space_id.clone().filter(|_| !title.is_empty()) else {
            return;
        };
        let parent = self.folder.clone();
        let mut made = String::new();
        update_store(&self.shell, cx, |b| {
            made = b.add_bookmark_folder(&space, &title, parent.as_deref(), None)
        });
        if let Some(parent) = parent {
            self.expanded.insert(parent);
        }
        self.folder = Some(made);
        self.new_folder = None;
        window.focus(&self.name.focus_handle(cx), cx);
        cx.notify();
    }

    fn tree(&self, theme: &Theme, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let form = form_colors(theme.dark);
        let b = &self.shell.read(cx).store;
        let rows = self
            .space_id
            .as_ref()
            .and_then(|s| b.bookmarks.roots.get(s))
            .map(|roots| folder_rows(&b.bookmarks, roots, &self.expanded))
            .unwrap_or_default();
        let rows = rows.into_iter().map(|row| {
            let selected = self.folder.as_deref() == Some(row.id.as_str());
            let open = self.expanded.contains(&row.id);
            let (text, icon) = if selected {
                (
                    gpui::Rgba::from(gpui::white()),
                    gpui::Rgba::from(gpui::white()),
                )
            } else {
                (color(&theme.text_primary), color(&theme.icon))
            };
            let id = row.id.clone();
            div()
                .id(SharedString::from(format!("dialog-tree-{}", row.id)))
                .h(px(24.))
                .flex()
                .items_center()
                .pl(px(4. + row.depth as f32 * 16.))
                .pr(px(8.))
                .rounded(px(6.))
                .when(selected, |d| d.bg(color(form.accent)))
                .when(!selected, |d| d.hover(|d| d.bg(color(form.selected))))
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| {
                        this.folder = Some(id.clone());
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .id(SharedString::from(format!("dialog-chevron-{}", row.id)))
                        .w(px(16.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(row.has_children, |d| {
                            d.child(
                                Icon::new(if open {
                                    "chevron.down"
                                } else {
                                    "chevron.right"
                                })
                                .size(9.)
                                .weight(600)
                                .color(if selected {
                                    color("#FFFFFFCC")
                                } else {
                                    color(&theme.text_secondary)
                                }),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if !this.expanded.remove(&id) {
                                        this.expanded.insert(id.clone());
                                    }
                                    cx.notify();
                                },
                            ))
                        }),
                )
                .child(
                    div()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new("folder").size(13.).color(icon)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(6.))
                        .truncate()
                        .text_size(px(13.))
                        .text_color(text)
                        .child(SharedString::from(row.title)),
                )
        });
        div()
            .id("dialog-tree")
            .h(px(height))
            .rounded(px(7.))
            .border(px(1.))
            .border_color(color(form.field_border))
            .bg(color(form.field))
            .overflow_y_scroll()
            .p(px(4.))
            .children(rows)
            .into_any_element()
    }
}

fn label(theme: &Theme, text: &str) -> impl IntoElement {
    div()
        .mt(px(12.))
        .mb(px(5.))
        .text_size(px(11.5))
        .text_color(color(&theme.text_secondary))
        .child(SharedString::from(text.to_owned()))
}

fn field(theme: &Theme, input: &Entity<TextInput>) -> impl IntoElement {
    let form = form_colors(theme.dark);
    div()
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(color(form.field))
        .border(px(1.))
        .border_color(color(form.field_border))
        .text_size(px(13.))
        .child(div().flex_1().min_w_0().child(input.clone()))
}

impl Render for BookmarkDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(&self.shell, &self.request.window_id, window, cx);
        let panel = |d: gpui::Div| {
            d.rounded(px(14.))
                .bg(color(&theme.panel))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .shadow_lg()
        };
        let root = div()
            .id("bookmark-dialog")
            .absolute()
            .inset_0()
            .key_context("BookmarkDialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Close, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.submit(window, cx)))
            .occlude();
        let backdrop = div()
            .id("bookmark-dialog-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)));
        match self.request.dialog.clone() {
            Dialog::Editor {
                bookmark_id,
                folder,
                ..
            } => {
                let editing = bookmark_id.is_some();
                let valid = editor_valid(
                    &self.shell.read(cx).store,
                    folder,
                    self.name.read(cx).text(),
                    self.url.read(cx).text(),
                );
                let body = panel(div())
                    .id("bookmark-sheet")
                    .w(px(420.))
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_primary))
                            .child(editor_heading(folder, editing)),
                    )
                    .child(label(&theme, "Name"))
                    .child(field(&theme, &self.name))
                    .when(!folder, |d| {
                        d.child(label(&theme, "URL"))
                            .child(field(&theme, &self.url))
                    })
                    .when(!folder || !editing, |d| {
                        d.child(label(&theme, "Folder"))
                            .child(self.tree(&theme, 180., cx))
                    })
                    .child(
                        div()
                            .mt(px(18.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button("sheet-cancel", "Cancel", false, &theme)
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                            )
                            .child(
                                button("sheet-save", "Save", true, &theme)
                                    .when(!valid, |b| b.opacity(0.5))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.submit(window, cx)),
                                    ),
                            ),
                    );
                root.child(backdrop.bg(color(if theme.dark {
                    "rgba(0,0,0,0.35)"
                } else {
                    "rgba(0,0,0,0.15)"
                })))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(body),
                )
            }
            dialog => {
                let page = matches!(dialog, Dialog::Page { .. });
                let heading = match &dialog {
                    Dialog::AllTabs { tabs, .. } => format!("Bookmark {} Tabs", tabs.len()),
                    _ => "Bookmark Added".to_owned(),
                };
                let anchor = self.anchor;
                let mut body = panel(div())
                    .id("bookmark-panel")
                    .absolute()
                    .w(px(320.))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .on_click(|_, _, cx| cx.stop_propagation());
                body = if anchor.under_field {
                    let top = crate::window::layout::SIDEBAR_HEADER + 38.;
                    let inset = crate::window::layout::SIDEBAR_INSET;
                    if anchor.right {
                        body.top(px(top)).right(px(inset))
                    } else {
                        body.top(px(top)).left(px(inset))
                    }
                } else {
                    let end = if anchor.right {
                        anchor.sidebar_width
                    } else {
                        crate::window::layout::CARD_INSET
                    } + 10.;
                    body.top(px(crate::window::layout::CARD_TOP
                        + crate::card::TOOLBAR_HEIGHT
                        - 2.))
                        .right(px(end))
                };
                let footer = match self.new_folder.clone() {
                    Some(input) => div()
                        .mt(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(field(&theme, &input)))
                        .child(
                            button("panel-folder-cancel", "Cancel", false, &theme).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.new_folder = None;
                                    window.focus(&this.name.focus_handle(cx), cx);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            button("panel-folder-create", "Create", true, &theme).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.create_folder(&input, window, cx)
                                }),
                            ),
                        ),
                    None => div()
                        .mt(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            button("panel-new-folder", "New Folder", false, &theme).on_click(
                                cx.listener(|this, _, window, cx| this.start_folder(window, cx)),
                            ),
                        )
                        .child(div().flex_1())
                        .child(if page {
                            button("panel-remove", "Remove", false, &theme)
                                .on_click(cx.listener(|this, _, _, cx| this.remove(cx)))
                        } else {
                            button("panel-cancel", "Cancel", false, &theme)
                                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                        })
                        .child(
                            button(
                                "panel-done",
                                if page { "Done" } else { "Save" },
                                true,
                                &theme,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                        ),
                };
                body = body
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_primary))
                            .child(SharedString::from(heading)),
                    )
                    .child(label(&theme, if page { "Name" } else { "Folder name" }))
                    .child(field(&theme, &self.name))
                    .child(label(&theme, "Folder"))
                    .child(self.tree(&theme, 176., cx))
                    .child(footer);
                root.child(backdrop).child(body)
            }
        }
    }
}
