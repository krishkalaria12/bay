//! The command bar must only advertise contributions of a running, authorized instance.
use super::{MODEL, Source, Status, host, recovery, run_choice, toolbar};
use bay_runtime::bar_actions::{BarAction, addons};
use bay_runtime::plugin_browser;
use bay_state::Browser;
use gpui::App;

pub fn revision() -> u64 {
    MODEL.with_borrow(|m| m.action_revision)
}

pub fn actions(b: &Browser, window: &str) -> Vec<BarAction> {
    let Ok(scope) = plugin_browser::scope(b) else {
        return Vec::new();
    };
    if scope.0 != window || recovery::safe_mode() {
        return Vec::new();
    }
    let Some(grants) = super::approvals() else {
        return Vec::new();
    };
    let has_page = host::command_page(b, window, None).is_some();
    MODEL.with_borrow(|m| {
        let mut rows = Vec::new();
        if m.halted {
            return rows;
        }
        for entry in &m.entries {
            let id = &entry.manifest.id;
            let Some(live) = m.running.get(id) else {
                continue;
            };
            if !entry.enabled
                || entry.status != Status::Running
                || !live.ready
                || m.deleting.contains(id)
            {
                continue;
            }
            if !addons::plugin_in_scope(
                &live.package.manifest,
                &scope,
                live.portable.as_ref().and_then(|p| p.scope.as_ref()),
            ) || !bay_runtime::plugin_install::still_approved(&grants, &live.package)
            {
                continue;
            }
            rows.extend(addons::plugin(&live.package.manifest, has_page, |button| {
                toolbar::title(button, m.toolbar.get(&host::key(id, &button.id)))
            }));
        }
        rows
    })
}

pub fn press(window: &str, id: &str, cx: &mut App) -> bool {
    let Some(desktop) = MODEL.with_borrow(|m| m.desktop.clone()) else {
        return false;
    };
    if !actions(desktop.store(cx), window)
        .iter()
        .any(|row| row.id == id)
    {
        return false;
    }
    if let Some((plugin, button)) = id
        .strip_prefix(addons::BUTTON)
        .and_then(|s| s.split_once(':'))
    {
        toolbar::press(window, plugin, button, cx);
        true
    } else {
        run_choice(window, id, Source::CommandBar, None, cx)
    }
}
