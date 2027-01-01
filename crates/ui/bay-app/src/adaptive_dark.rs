//! Adaptive Dark Mode (bay_state::store::adaptive_dark): the engine hears the choices whenever they or the app's
//! appearance change, and Site Controls, the View menu and the command bar turn a site on or off.

use bay_engine::api::calls::AdaptiveDarkSet;
use bay_state::Browser;
use bay_state::store::adaptive_dark::{self as choices, ToggleSiteError};
use gpui::{App, WindowAppearance};

use crate::app::Shell;

/// What the engine is told: whether Bay is dark, the setting and each site's own choice.
fn plan(b: &Browser, app_dark: bool) -> AdaptiveDarkSet {
    let sites = choices::sites(&b.settings).into_iter();
    AdaptiveDarkSet {
        dark: app_dark,
        everywhere: choices::everywhere(&b.settings),
        sites: sites
            .filter_map(|(site, on)| Some((site, on.as_bool()?)))
            .collect(),
    }
}

/// Nothing is ever darkened: the setting is off and no site is turned on.
fn never_adapts(plan: &AdaptiveDarkSet) -> bool {
    !plan.everywhere && !plan.sites.values().any(|on| *on)
}

/// Whether the plan goes to the engine: when it changed, and never before the feature is first used, so an install
/// that never turns it on never calls the engine.
fn should_send(sent: Option<&AdaptiveDarkSet>, next: &AdaptiveDarkSet) -> bool {
    match sent {
        Some(sent) => sent != next,
        None => !never_adapts(next),
    }
}

/// Whether Bay is dark now: its appearance setting, else the system's.
pub fn app_dark(b: &Browser, cx: &App) -> bool {
    match b.settings.str("appearance") {
        Some("dark") => true,
        Some("light") => false,
        _ => matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

/// Tells the engine the plan when it changed. An engine without the service answers with an error: pages then don't
/// adapt, and nothing else changes.
pub fn follow(shell: &mut Shell, cx: &App) {
    let plan = plan(&shell.store, app_dark(&shell.store, cx));
    if !should_send(shell.adaptive_dark_sent.as_ref(), &plan) {
        return;
    }
    shell.engine.ask("", plan.clone(), |answer| {
        if let Err(refused) = answer {
            let why = refused.message;
            eprintln!("bay: Adaptive Dark Mode didn't apply: {why}");
        }
    });
    shell.adaptive_dark_sent = Some(plan);
}

/// Whether a tab's site can be turned on or off: Bay is dark, the window isn't private (the list is saved), and the
/// tab is a Chromium web page (WebKit pages don't adapt).
pub fn offered(b: &Browser, tab_id: &str, app_dark: bool) -> bool {
    let Some(tab) = b.tabs.get(tab_id) else {
        return false;
    };
    app_dark
        && !b.windows.get(&tab.window_id).is_some_and(|w| w.incognito)
        && !bay_state::store::is_incognito_space(&tab.space_id)
        && b.tab_engine_str(tab_id) == bay_state::store::CHROMIUM
        && choices::site_of(&tab.url).is_some()
}

/// Whether the tab's site is chosen to adapt (the View menu's checkmark).
pub fn chosen(b: &Browser, tab_id: &str) -> bool {
    b.tabs.get(tab_id).is_some_and(|tab| {
        choices::site_of(&tab.url).is_some() && choices::chosen_for(&b.settings, &tab.url)
    })
}

/// Turns the tab's site the other way, where it's offered; says so in the window when the list is full.
pub fn toggle_site(shell: &mut Shell, tab_id: &str, cx: &mut App) {
    if !offered(&shell.store, tab_id, app_dark(&shell.store, cx)) {
        return;
    }
    let Some(tab) = shell.store.tabs.get(tab_id) else {
        return;
    };
    let (url, window) = (tab.url.clone(), tab.window_id.clone());
    if shell.store.toggle_adaptive_dark_site(&url) == Err(ToggleSiteError::LimitReached) {
        crate::toast::show(
            cx,
            &window,
            crate::toast::Toast::new("circle.lefthalf.filled", "Adaptive Dark Mode is full")
                .message("Adaptive Dark Mode has reached its site limit."),
        );
    }
}

#[cfg(test)]
mod tests {
    use bay_engine::api::Service;
    use serde_json::{Value, json};

    use super::*;

    fn browser(everywhere: bool, sites: Value) -> Browser {
        let mut b = Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
        b.update_settings([
            (choices::SETTING_KEY.to_owned(), json!(everywhere)),
            (choices::SITES_KEY.to_owned(), sites),
        ]);
        b
    }

    #[test]
    fn an_untouched_install_never_calls_the_engine() {
        let off = plan(&browser(false, json!({})), true);
        assert!(!should_send(None, &off));
        let off_only = plan(&browser(false, json!({"a.example": false})), true);
        assert!(!should_send(None, &off_only));
        let on = plan(&browser(true, json!({})), true);
        assert!(should_send(None, &on));
        assert!(!should_send(Some(&on), &on));
        assert!(should_send(Some(&on), &off));
        let site_on = plan(&browser(false, json!({"a.example": true})), true);
        assert!(should_send(None, &site_on));
    }

    #[test]
    fn the_plan_follows_the_app_appearance() {
        let b = browser(true, json!({}));
        assert!(plan(&b, true).dark);
        let light = plan(&b, false);
        assert!(!light.dark);
        assert!(should_send(Some(&plan(&b, true)), &light));
    }

    #[test]
    fn the_args_carry_no_more_than_the_choices() {
        let plan = plan(&browser(false, json!({"a.example": true})), true);
        assert_eq!(
            plan.to("").args,
            json!({"dark": true, "everywhere": false, "sites": {"a.example": true}})
        );
    }
}
