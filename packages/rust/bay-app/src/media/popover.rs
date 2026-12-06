//! Media's popovers: the share picker and the cast picker over a tab's page, and the window's Media Tabs list. Each is
//! a view of its own, so it takes the keyboard when it opens (Esc closes it, ↩ shares).

use std::time::Duration;

use bay_theme::Theme;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Entity, FocusHandle, KeyDownEvent, MouseButton,
    Render, Window, div, prelude::*, px,
};

use crate::app::Shell;
use crate::window::BrowserWindow;

/// What a popover shows, and for whom.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Share { tab_id: String },
    Cast { tab_id: String },
    Sessions { window_id: String },
}

/// A popover's contents, its place, and the opening it belongs to (a new request or dialog opens it again).
pub struct Panel {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub opening: String,
    pub body: AnyElement,
}

pub struct MediaPopover {
    pub shell: Entity<Shell>,
    kind: Kind,
    pub theme: Theme,
    /// The pane's size, or the window's for the Media Tabs list.
    pub area: (f32, f32),
    pub sidebar_right: bool,
    focus: FocusHandle,
    /// The opening last given the keyboard, so each takes it once.
    focused: Option<String>,
}

/// The popover over its area, when it has something to show.
pub fn show(
    view: &BrowserWindow,
    kind: Kind,
    theme: &Theme,
    area: (f32, f32),
    sidebar_right: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let known = view.shell.read(cx).media.popovers.get(&kind).cloned();
    let entity = known.unwrap_or_else(|| {
        let shell = view.shell.clone();
        let entity = cx.new(|cx| MediaPopover {
            shell,
            kind: kind.clone(),
            theme: theme.clone(),
            area,
            sidebar_right,
            focus: cx.focus_handle(),
            focused: None,
        });
        let kept = entity.clone();
        view.shell
            .update(cx, |shell, _| shell.media.popovers.insert(kind, kept));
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
        self.shell.update(cx, |shell, cx| {
            match &kind {
                Kind::Share { tab_id } => super::answer_share(shell, tab_id, None),
                Kind::Cast { tab_id } => super::close_cast(shell, tab_id),
                Kind::Sessions { .. } => shell.media.state.session_list = None,
            }
            if let Kind::Sessions { window_id } = &kind
                && let Some(tab) = shell.store.active_tab_id(window_id, None)
                && let Some(live) = shell.live(&tab)
            {
                live.page().command("focus");
            }
            shell.changed(cx);
        });
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.dismiss(cx),
            "enter" => {
                let Kind::Share { tab_id } = self.kind.clone() else {
                    return;
                };
                self.shell.update(cx, |shell, cx| {
                    super::share_selected(shell, &tab_id);
                    shell.changed(cx);
                });
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for MediaPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = match self.kind.clone() {
            Kind::Share { tab_id } => super::share::panel(self, &tab_id, cx),
            Kind::Cast { tab_id } => super::cast::panel(self, &tab_id, cx),
            Kind::Sessions { window_id } => super::players::sessions_panel(self, &window_id, cx),
        };
        let Some(panel) = panel else {
            return div();
        };
        if self.focused.as_deref() != Some(panel.opening.as_str()) {
            self.focused = Some(panel.opening.clone());
            window.focus(&self.focus, cx);
        }
        let right_origin = matches!(self.kind, Kind::Cast { .. });
        div()
            .absolute()
            .inset_0()
            .child(
                // The rest of the area: a click there closes the popover and goes no further.
                div()
                    .id("media-popover-away")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.dismiss(cx);
                        }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(panel.left))
                    .child(
                        super::kit::popover("media-popover", panel.width, &self.theme)
                            .track_focus(&self.focus)
                            .on_key_down(cx.listener(|this, event, _, cx| this.key(event, cx)))
                            .child(panel.body),
                    )
                    .with_animation(
                        gpui::SharedString::from(format!("media-popover:{}", panel.opening)),
                        Animation::new(Duration::from_millis(170))
                            .with_easing(|t| 1. - (1. - t).powi(3)),
                        move |d, t| {
                            d.opacity(t)
                                .scale(0.94 + 0.06 * t)
                                .transform_origin(gpui::point(
                                    if right_origin { 1. } else { 0. },
                                    0.,
                                ))
                                .top(px(panel.top - 4. * (1. - t)))
                        },
                    ),
            )
    }
}
