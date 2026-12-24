//! The bookmark dialogs: the sheet that adds,
//! edits or renames, and ⌘D's panel under the address that names and files the page's bookmark (or Bookmark All
//! Tabs…'s, which saves the window's pages as a folder). The window shows one when the host asks.

use std::collections::HashSet;

use bay_runtime::bookmark_dialog::{
    Dialog, DialogRequest, editor_heading, editor_valid, finish_panel, save_editor,
};
use bay_runtime::bookmarks_page::{expanded_for, folder_rows};
use bay_state::store::BookmarkNode;
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{
    Button, ButtonKind, Field, IconButton, IconButtonSize, MenuRow, Modal, Popover, Question, Side,
    SurfaceRole, ink, labelled, solid_look, style_field, well,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    actions, div, prelude::FluentBuilder, px,
};

use super::page_theme;
use crate::Host;
use bay_host::HostExt;
use bay_runtime::prompts::dialog::PromptOptions;

/// The sidebar's address field and the gap under it.
const UNDER_FIELD: f32 = 38.;
const SHEET_WIDTH: f32 = 400.;
const PANEL_WIDTH: f32 = 360.;
const TREE_HEIGHT: f32 = 188.;

actions!(bookmark_dialog, [Submit]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "enter",
        Submit,
        Some("BookmarkDialog > TextInput"),
    )]);
}

/// Where ⌘D's panel sits: under the sidebar's address field, else under the toolbar's end.
#[derive(Clone, Copy, Default)]
pub struct Anchor {
    pub under_field: bool,
    pub right: bool,
    pub sidebar_width: f32,
}

impl Anchor {
    fn place(self) -> (Side, f32) {
        use bay_widgets::layout;
        if self.under_field {
            let inset = layout::SIDEBAR_INSET;
            let side = if self.right {
                Side::Right(inset)
            } else {
                Side::Left(inset)
            };
            return (side, layout::SIDEBAR_HEADER + UNDER_FIELD);
        }
        let end = if self.right {
            self.sidebar_width
        } else {
            layout::CARD_INSET
        };
        (
            Side::Right(end + space::SMALL),
            layout::CARD_TOP + layout::TOOLBAR_HEIGHT + space::TIGHT,
        )
    }
}

pub struct BookmarkDialogView {
    host: Host,
    request: DialogRequest,
    name: Entity<TextInput>,
    url: Entity<TextInput>,
    space_id: Option<String>,
    folder: Option<String>,
    expanded: HashSet<String>,
    pub anchor: Anchor,
}

impl BookmarkDialogView {
    pub fn new(
        host: Host,
        request: DialogRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let b = host.store(cx);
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
            Dialog::Editor { .. } => "",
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
        host.observe_in(window, cx, |this: &mut Self, _, cx| {
            if let Dialog::Page { bookmark_id } = &this.request.dialog
                && !this
                    .host
                    .store(cx)
                    .bookmarks
                    .nodes
                    .contains_key(bookmark_id)
            {
                this.close(cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            host,
            request,
            name,
            url,
            space_id,
            folder,
            expanded,
            anchor: Anchor::default(),
        }
    }

    pub fn request(&self) -> &DialogRequest {
        &self.request
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let request = self.request.clone();
        self.host.close_bookmark_dialog(&request, cx);
    }

    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let (name, url) = (
            self.name.read(cx).text().to_owned(),
            self.url.read(cx).text().to_owned(),
        );
        let (dialog, folder) = (self.request.dialog.clone(), self.folder.clone());
        match dialog {
            Dialog::Editor { .. } => {
                let mut saved = false;
                self.host.edit(cx, |b| {
                    saved = save_editor(b, &dialog, &name, &url, folder.as_deref())
                });
                if !saved {
                    return;
                }
            }
            _ => self
                .host
                .edit(cx, |b| finish_panel(b, &dialog, &name, folder.as_deref())),
        }
        self.close(cx);
    }

    /// The panel's Escape and its backdrop: the page's bookmark as named so far is kept (BookmarkDialog's `done`);
    /// the sheet's cancel.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.request.dialog {
            Dialog::Page { .. } => self.submit(window, cx),
            _ => self.close(cx),
        }
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if let Dialog::Page { bookmark_id } = self.request.dialog.clone() {
            self.host.edit(cx, |b| b.remove_bookmark(&bookmark_id));
        }
        self.close(cx);
    }

    /// New Folder asks for the name (BookmarkDialog's `prompt`), then makes it in the chosen folder and chooses it.
    fn start_folder(&mut self, cx: &mut Context<Self>) {
        let options = PromptOptions::new("New Folder", "Create")
            .placeholder("Folder name")
            .within(&self.request.window_id);
        let view = cx.entity().downgrade();
        self.host.prompt(
            options,
            cx,
            Box::new(move |title, cx| {
                if title.is_empty() {
                    return;
                }
                let _ = view.update(cx, |this, cx| this.create_folder(&title, cx));
            }),
        );
    }

    fn create_folder(&mut self, title: &str, cx: &mut Context<Self>) {
        let Some(space) = self.space_id.clone() else {
            return;
        };
        let parent = self.folder.clone();
        let mut made = String::new();
        self.host.edit(cx, |b| {
            made = b.add_bookmark_folder(&space, title, parent.as_deref(), None)
        });
        if let Some(parent) = parent {
            self.expanded.insert(parent);
        }
        self.folder = Some(made);
        cx.notify();
    }

    fn toggle_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
        }
        cx.notify();
    }

    /// The folders to file it in, each opened by its chevron.
    fn tree(&self, r: &Roles, cx: &mut Context<Self>) -> AnyElement {
        let b = self.host.store(cx);
        let rows = self
            .space_id
            .as_ref()
            .and_then(|s| b.bookmarks.roots.get(s))
            .map(|roots| folder_rows(&b.bookmarks, roots, &self.expanded))
            .unwrap_or_default();
        let nested = rows.iter().any(|row| row.has_children);
        let rows = rows.into_iter().map(|row| {
            let (choose, toggle) = (row.id.clone(), row.id.clone());
            let open = self.expanded.contains(&row.id);
            let side = IconButtonSize::Small.side();
            let chevron = row.has_children.then(|| {
                let (icon, name) = if open {
                    ("chevron.down", "Hide Folders")
                } else {
                    ("chevron.right", "Show Folders")
                };
                IconButton::new(
                    SharedString::from(format!("open-{}", row.id)),
                    icon,
                    name,
                    r,
                )
                .size(IconButtonSize::Small)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_folder(&toggle, cx);
                }))
            });
            let lead = div()
                .pl(px(row.depth as f32 * space::BLOCK))
                .flex()
                .items_center()
                .gap(px(space::TIGHT))
                .when(nested, |d| d.child(div().size(px(side)).children(chevron)))
                .child(
                    Icon::new("folder")
                        .size(TextRole::Body.size())
                        .color(ink(r.icon)),
                );
            MenuRow::new(
                SharedString::from(format!("folder-{}", row.id)),
                row.title,
                r,
            )
            .role(gpui::Role::TreeItem)
            .lead(lead)
            .selected(self.folder.as_ref() == Some(&row.id))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.folder = Some(choose.clone());
                cx.notify();
            }))
        });
        well(r)
            .child(
                div()
                    .id("dialog-tree")
                    .min_h(px(MenuRow::HEIGHT * 3.))
                    .max_h(px(TREE_HEIGHT))
                    .overflow_y_scroll()
                    .p(px(space::TIGHT))
                    .children(rows),
            )
            .into_any_element()
    }

    /// Adds, edits or renames a bookmark or a folder, in the middle of the window.
    fn editor(
        &self,
        theme: &Theme,
        folder: bool,
        editing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &solid_look(SurfaceRole::Sheet, theme);
        let r = &look.roles;
        let valid = editor_valid(
            self.host.store(cx),
            folder,
            self.name.read(cx).text(),
            self.url.read(cx).text(),
        );
        let heading = editor_heading(folder, editing);
        let mut question = Question::new(heading, look)
            .detail(labelled(r, "Name", Field::new(&self.name, r), None))
            .answer(
                Button::new("sheet-cancel", "Cancel", r)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .answer(
                Button::new("sheet-save", "Save", r)
                    .kind(ButtonKind::Main)
                    .disabled(!valid)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            );
        if !folder {
            question = question.detail(labelled(r, "Address", Field::new(&self.url, r), None));
        }
        if !folder || !editing {
            question = question.detail(labelled(r, "Folder", self.tree(r, cx), None));
        }
        Modal::new("bookmark-sheet", heading, look, SHEET_WIDTH)
            .on_dismiss({
                let view = cx.entity();
                move |window, cx| view.update(cx, |this, cx| this.dismiss(window, cx))
            })
            .starts_on(&self.name.focus_handle(cx))
            .child(question)
            .into_any_element()
    }

    /// ⌘D's panel, beside the address: the page's bookmark, or a folder of the window's pages.
    fn panel(&self, theme: &Theme, dialog: &Dialog, cx: &mut Context<Self>) -> AnyElement {
        let look = &solid_look(SurfaceRole::Popover, theme);
        let r = &look.roles;
        let (heading, name) = match dialog {
            Dialog::AllTabs { tabs, .. } => (
                SharedString::from(format!("Bookmark {} Tabs", tabs.len())),
                "Folder name",
            ),
            _ => ("Bookmark Added".into(), "Name"),
        };
        let page = matches!(dialog, Dialog::Page { .. });
        let (away, done) = if page {
            (
                Button::new("panel-remove", "Remove", r)
                    .on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
                "Done",
            )
        } else {
            (
                Button::new("panel-cancel", "Cancel", r)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                "Save",
            )
        };
        let question = Question::new(heading.clone(), look)
            .detail(labelled(r, name, Field::new(&self.name, r), None))
            .detail(labelled(r, "Folder", self.tree(r, cx), None))
            .lead(Some(
                Button::new("panel-new-folder", "New Folder", r)
                    .on_click(cx.listener(|this, _, _, cx| this.start_folder(cx))),
            ))
            .answer(away)
            .answer(
                Button::new("panel-done", done, r)
                    .kind(ButtonKind::Main)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            );
        let (side, top) = self.anchor.place();
        Popover::new("bookmark-panel", heading, look, side, top)
            .width(PANEL_WIDTH)
            .on_dismiss({
                let view = cx.entity();
                move |window, cx| view.update(cx, |this, cx| this.dismiss(window, cx))
            })
            .starts_on(&self.name.focus_handle(cx))
            .child(question)
            .into_any_element()
    }
}

impl Render for BookmarkDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.request.window_id, window);
        let roles = theme.roles(bay_theme::design::Ground::Panel);
        for input in [&self.name, &self.url] {
            style_field(input, &roles, cx);
        }
        let body = match self.request.dialog.clone() {
            Dialog::Editor {
                bookmark_id,
                folder,
                ..
            } => self.editor(&theme, folder, bookmark_id.is_some(), cx),
            dialog => self.panel(&theme, &dialog, cx),
        };
        div()
            .absolute()
            .inset_0()
            .key_context("BookmarkDialog")
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.submit(window, cx)))
            .child(body)
    }
}
