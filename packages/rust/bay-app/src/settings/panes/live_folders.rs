//! Settings › Live Folders (components/settings/panes). Not drawn yet: it says it comes later.

use bay_theme::Theme;
use gpui::{AnyElement, Context};

use crate::settings::SettingsWindow;
use crate::settings::controls::not_yet;

pub(super) fn pane(
    _view: &mut SettingsWindow,
    theme: &Theme,
    _cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let item = bay_runtime::settings_nav::item_of("liveFolders");
    vec![not_yet(theme, item.icon, item.title)]
}
