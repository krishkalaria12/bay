//! What floats: dialogs, sheets, popovers, palettes and toasts, each with one corner, edge and depth.

use bay_theme::design::{Depth, Roles, corner};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window,
    div, px,
};

use super::{ink, shadow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceRole {
    /// A question in the middle of the window.
    Dialog,
    /// A longer form over the window.
    Sheet,
    /// Beside the control that opened it.
    Popover,
    /// The command bar and the other large panels over a page.
    Palette,
    /// Something that happened, at the window's edge.
    Toast,
}

impl SurfaceRole {
    pub const ALL: [Self; 5] = [
        Self::Dialog,
        Self::Sheet,
        Self::Popover,
        Self::Palette,
        Self::Toast,
    ];

    pub const fn corner(self) -> f32 {
        match self {
            Self::Dialog | Self::Sheet => corner::DIALOG,
            Self::Popover | Self::Toast => corner::CARD,
            Self::Palette => corner::PALETTE,
        }
    }

    pub const fn depth(self) -> Depth {
        match self {
            Self::Dialog | Self::Sheet | Self::Palette => Depth::Modal,
            Self::Popover | Self::Toast => Depth::Floating,
        }
    }
}

/// A floating surface round its children. It adds no padding.
#[derive(IntoElement)]
pub struct Surface {
    role: SurfaceRole,
    roles: Roles,
    children: Vec<AnyElement>,
}

impl Surface {
    pub fn new(role: SurfaceRole, roles: &Roles) -> Self {
        Self {
            role,
            roles: *roles,
            children: Vec::new(),
        }
    }
}

impl ParentElement for Surface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Surface {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let r = self.roles;
        div()
            .occlude()
            .rounded(px(self.role.corner()))
            .bg(ink(r.panel))
            .border(px(1.))
            .border_color(ink(r.panel_edge))
            .shadow(shadow(self.role.depth(), r.dark))
            .children(self.children)
    }
}
