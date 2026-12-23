//! The bookmark folders as a tree, each opened by its chevron: beside the Bookmarks page's list, and in the dialog that
//! files a bookmark. It's one stop for Tab: ↑ and ↓ choose a folder, → opens it and ← closes it.

use std::rc::Rc;

use bay_runtime::bookmarks_page::{FolderRow, FolderStep, folder_step};
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::ui::{ListRow, ink};
use gpui::{
    App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};

/// The side of a chevron's place.
const CHEVRON: f32 = 20.;

/// How a folder stands in the tree.
#[derive(Clone, Copy, Default)]
pub struct FolderState {
    pub chosen: bool,
    pub open: bool,
    /// What's dragged would land in it.
    pub aimed: bool,
}

type OnFolder = Rc<dyn Fn(&str, &mut App)>;
type Dress = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

#[derive(IntoElement)]
pub struct FolderTree {
    id: ElementId,
    roles: Roles,
    rows: Vec<(FolderRow, FolderState)>,
    scroll: ScrollHandle,
    choose: OnFolder,
    toggle: OnFolder,
    dress: Option<Dress>,
}

impl FolderTree {
    /// `choose` picks a folder and `toggle` opens or closes it.
    pub fn new(
        id: impl Into<ElementId>,
        roles: &Roles,
        rows: Vec<FolderRow>,
        state: impl Fn(&str) -> FolderState,
        scroll: &ScrollHandle,
        choose: impl Fn(&str, &mut App) + 'static,
        toggle: impl Fn(&str, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            roles: *roles,
            rows: rows
                .into_iter()
                .map(|row| {
                    let state = state(&row.id);
                    (row, state)
                })
                .collect(),
            scroll: scroll.clone(),
            choose: Rc::new(choose),
            toggle: Rc::new(toggle),
            dress: None,
        }
    }

    /// Its size and padding, and what's dragged over it.
    pub fn dress(mut self, dress: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static) -> Self {
        self.dress = Some(Box::new(dress));
        self
    }
}

impl RenderOnce for FolderTree {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "keyboard"));
        let focus = window
            .use_keyed_state(key, cx, |_, cx| cx.focus_handle().tab_stop(true))
            .read(cx)
            .clone();
        let using = window.last_input_was_keyboard() && focus.is_focused(window);
        let r = self.roles;
        let nested = self.rows.iter().any(|(row, _)| row.has_children);
        let at = self.rows.iter().position(|(_, state)| state.chosen);
        let shape: Vec<_> = self
            .rows
            .iter()
            .map(|(row, state)| (row.depth, row.has_children.then_some(state.open)))
            .collect();
        let ids: Vec<String> = self.rows.iter().map(|(row, _)| row.id.clone()).collect();
        let rows = self
            .rows
            .into_iter()
            .enumerate()
            .map(|(index, (row, state))| {
                let id = |part: &str| SharedString::from(format!("folder-{part}-{}", row.id));
                let chevron = row.has_children.then(|| {
                    let (toggle, folder) = (self.toggle.clone(), row.id.clone());
                    div()
                        .id(id("open"))
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(if state.open {
                                "chevron.down"
                            } else {
                                "chevron.right"
                            })
                            .size(12.)
                            .color(ink(r.icon)),
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            toggle(&folder, cx);
                        })
                });
                let lead = div()
                    .pl(px(row.depth as f32 * space::BLOCK))
                    .flex()
                    .items_center()
                    .gap(px(space::TIGHT))
                    .when(nested, |d| {
                        d.child(div().size(px(CHEVRON)).children(chevron))
                    })
                    .child(
                        Icon::new("folder")
                            .size(TextRole::Body.size())
                            .color(ink(r.icon)),
                    );
                let (choose, folder) = (self.choose.clone(), row.id.clone());
                let (level, open) = (row.depth + 1, row.has_children.then_some(state.open));
                ListRow::new(id("row"), row.title, &r)
                    .role(Role::TreeItem)
                    .lead(lead)
                    .selected(state.chosen)
                    .aimed(state.aimed)
                    .current(using && at == Some(index))
                    .dress(move |d| {
                        d.aria_level(level)
                            .when_some(open, |d, open| d.aria_expanded(open))
                    })
                    .on_click(move |_, _, cx| choose(&folder, cx))
            });
        let rows: Vec<_> = rows.collect();
        let (choose, toggle, scroll) = (self.choose, self.toggle, self.scroll.clone());
        div()
            .id(self.id)
            .role(Role::Tree)
            .aria_label("Folders")
            .track_focus(&focus)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_key_down(move |event, _, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match folder_step(&event.keystroke.key, at, &shape) {
                    Some(FolderStep::Choose(to)) => {
                        scroll.scroll_to_item(to);
                        choose(&ids[to], cx);
                    }
                    Some(FolderStep::Toggle(at)) => toggle(&ids[at], cx),
                    None => return,
                }
                cx.stop_propagation();
            })
            .children(rows)
            .when_some(self.dress, |d, dress| dress(d))
    }
}
