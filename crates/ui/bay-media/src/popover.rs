//! Media's popovers: the share picker and the cast picker over a tab's page, and the window's Media Tabs list. Each is
//! a view of its own, so it takes the keyboard when it opens (Esc closes it, ↩ shares).

use bay_theme::Theme;
use bay_theme::design::Ground;
use bay_widgets::ui::{Popover, Side, SurfaceLook, SurfaceRole, surface_look};
use gpui::{AnyElement, Context, KeyDownEvent, Render, SharedString, Window, div, prelude::*};

use crate::{Host, MediaWindow};

/// What a popover shows, and for whom.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Share { tab_id: String },
    Cast { tab_id: String },
    Sessions { window_id: String },
}

/// A popover's contents, its place, and the opening it belongs to (a new request or dialog opens it again).
pub struct Panel {
    pub name: SharedString,
    pub look: SurfaceLook,
    pub side: Side,
    pub top: f32,
    pub width: f32,
    pub opening: String,
    pub body: AnyElement,
}

pub struct MediaPopover {
    pub host: Host,
    kind: Kind,
    pub theme: Theme,
    /// The pane's size, or the window's for the Media Tabs list.
    pub area: (f32, f32),
    pub sidebar_right: bool,
}

/// The popover over its area, when it has something to show.
pub fn show<W: MediaWindow>(
    view: &W,
    kind: Kind,
    theme: &Theme,
    area: (f32, f32),
    sidebar_right: bool,
    cx: &mut Context<W>,
) -> AnyElement {
    let known = view.media_host().media(cx).popovers.get(&kind).cloned();
    let entity = known.unwrap_or_else(|| {
        let host = view.media_host();
        let entity = cx.new(|_| MediaPopover {
            host,
            kind: kind.clone(),
            theme: theme.clone(),
            area,
            sidebar_right,
        });
        let kept = entity.clone();
        view.media_host()
            .cache(cx, |host| host.media.popovers.insert(kind, kept));
        entity
    });
    entity.update(cx, |popover, _| {
        popover.theme = theme.clone();
        popover.area = area;
        popover.sidebar_right = sidebar_right;
    });
    div().absolute().inset_0().child(entity).into_any_element()
}

impl MediaPopover {
    fn dismiss(&self, cx: &mut Context<Self>) {
        let kind = self.kind.clone();
        self.host.change(cx, |host| match &kind {
            Kind::Share { tab_id } => super::answer_share(host, tab_id, None),
            Kind::Cast { tab_id } => super::close_cast(host, tab_id),
            Kind::Sessions { window_id } => super::players::close_session_list(host, window_id),
        });
    }

    /// Return shares what's chosen.
    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Kind::Share { tab_id } = self.kind.clone() else {
            return;
        };
        if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
            self.host.change(cx, |host| {
                super::share_selected(host, &tab_id);
            });
            cx.stop_propagation();
        }
    }
}

impl Render for MediaPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tools = surface_look(SurfaceRole::Popover, &self.theme, window);
        let panel = match self.kind.clone() {
            // What a page asks for is solid, as its other questions are.
            Kind::Share { tab_id } => super::share::panel(self, &tab_id, cx),
            Kind::Cast { tab_id } => super::cast::panel(self, &tab_id, tools, cx),
            Kind::Sessions { window_id } => {
                super::players::sessions_panel(self, &window_id, tools, cx)
            }
        };
        let Some(panel) = panel else {
            return div();
        };
        let id = SharedString::from(format!("media-popover:{}", panel.opening));
        let over_window = matches!(self.kind, Kind::Sessions { .. });
        let behind = over_window.then(|| self.theme.roles(Ground::Window).ground[1]);
        let view = cx.entity();
        div()
            .absolute()
            .inset_0()
            .on_key_down(cx.listener(|this, event, _, cx| this.key(event, cx)))
            .child(
                Popover::new(id, panel.name, &panel.look, panel.side, panel.top)
                    .width(panel.width)
                    .rises(over_window)
                    .behind(behind)
                    .on_dismiss(move |_, cx| view.update(cx, |this, cx| this.dismiss(cx)))
                    .child(panel.body),
            )
    }
}
