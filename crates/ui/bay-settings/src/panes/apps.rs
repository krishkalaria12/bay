//! Settings › Extensions & Apps: what adds to Bay, and what may control it.

use crate::controls::{group, page_row, section_header};
use crate::{Place, SettingsWindow};
use bay_theme::design::Roles;
use gpui::{AnyElement, Context};

pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let mut rows = vec![
        page_row(
            roles,
            "extensions",
            Some("From the Chrome Web Store, or a folder."),
            None,
            cx,
        ),
        page_row(
            roles,
            "plugins",
            Some("Commands, sidebar views and themes made for Bay."),
            host.page_value("plugins", cx),
            cx,
        ),
    ];
    rows.extend(host.sections(Place::Boosts, view, roles, cx));
    if bay_platform::capabilities::settings_pane("calendar") {
        rows.push(page_row(
            roles,
            "calendar",
            Some("Your next meeting, and alerts before it starts."),
            None,
            cx,
        ));
    }
    let mut out = vec![section_header(roles, "Add-ons", None), group(roles, rows)];
    out.extend(host.sections(Place::Automation, view, roles, cx));
    out
}
