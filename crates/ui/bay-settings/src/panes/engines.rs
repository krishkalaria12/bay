//! The page engines: Advanced's group and the Site rules and Streaming sites pages it opens, with the rows Privacy shows
//! for WebKit's warnings and passkeys.

use super::kit;
use super::pane_state::EngineRuleSheet;
use crate::Host;
use crate::SettingsWindow;
use crate::controls::{
    Choice, field_box, first_group, group, icon_row, page_row, row, row_with, section_header,
    set_setting, setting_toggle, status_row, switch_row,
};
use bay_platform::webkit;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::passwords::{PasskeyAccess, PasskeyStatus};
use bay_state::store::{CHROMIUM, PROTECTED_VIDEO_SITES, WEBKIT, site_from_input};
use bay_theme::design::{Roles, space};
use gpui::{AnyElement, Context, div, prelude::*, px};
use serde_json::{Value, json};

const ENGINES: &[(&str, &str)] = &[(CHROMIUM, "Chromium"), (WEBKIT, "WebKit")];
const MODES: &[(&str, &str)] = &[
    ("automatic", "Automatic"),
    (CHROMIUM, "Chromium"),
    (WEBKIT, "WebKit"),
];
const FALLBACKS: &[(&str, &str)] = &[
    ("move", "Move to WebKit"),
    ("ask", "Ask"),
    ("stay", "Stay in Chromium"),
];

fn choices(options: &[(&str, &str)]) -> Vec<Choice> {
    options
        .iter()
        .map(|(v, t)| Choice::Option((*v).into(), (*t).into()))
        .collect()
}

fn pop_up(
    host: &Host,
    key: &'static str,
    setting: Setting,
    current: &str,
    options: &[(&str, &str)],
    off: bool,
    roles: &Roles,
) -> AnyElement {
    let host = host.clone();
    kit::pop_up_control(
        format!("setting-{key}"),
        setting.title(),
        choices(options),
        current,
        roles,
        move |value, cx| set_setting(&host, key, json!(value), cx),
    )
    .disabled(off)
    .into_any_element()
}

fn open_rule(
    view: &mut SettingsWindow,
    editing: Option<String>,
    _window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let engine = editing
        .as_ref()
        .and_then(|site| {
            view.host
                .store(cx)
                .settings
                .value("siteEngines")?
                .get(site)?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| WEBKIT.into());
    let site = kit::text_field("figma.com", editing.as_deref().unwrap_or_default(), cx);
    view.pane_state.engine_rule = Some(EngineRuleSheet {
        editing,
        site,
        engine,
        error: None,
    });
    cx.notify();
}

fn save_rule(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(rule) = &view.pane_state.engine_rule else {
        return;
    };
    let Some(site) = site_from_input(rule.site.read(cx).text()) else {
        if let Some(rule) = view.pane_state.engine_rule.as_mut() {
            rule.error = Some("Enter a site, like figma.com.".into());
        }
        return cx.notify();
    };
    let (engine, editing) = (rule.engine.clone(), rule.editing.clone());
    view.host.edit(cx, |b| {
        b.set_site_rule(&site, Some(&engine), editing.as_deref())
    });
    view.pane_state.engine_rule = None;
    cx.notify();
}

/// Advanced's Engines: which engine pages open in, and what a switch between the two keeps. Nothing with one engine.
pub(super) fn sections(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if !bay_platform::capabilities::CURRENT.webkit_pages {
        return Vec::new();
    }
    let host = view.host.clone();
    let (mode, default) = {
        let settings = &host.store(cx).settings;
        (
            settings.engine_mode().to_owned(),
            settings.default_engine().to_owned(),
        )
    };
    let automatic = mode == "automatic";
    let why = match mode.as_str() {
        CHROMIUM => {
            "Every page opens in Chromium. Streaming sites whose video needs FairPlay won’t play."
        }
        WEBKIT => {
            "Every page opens in WebKit, except Bay’s own pages and extensions’ pages. WebKit pages have no extensions, and a few ads get through there."
        }
        _ => {
            "Most pages open in the default engine. Streaming sites open in WebKit to play protected video, and your site rules apply."
        }
    };
    let rules = site_engines(&host, cx).len();
    let rows = vec![
        row(
            roles,
            Setting::EngineMode,
            Some(why),
            Some(pop_up(
                &host,
                "engineMode",
                Setting::EngineMode,
                &mode,
                MODES,
                false,
                roles,
            )),
        ),
        row(
            roles,
            Setting::DefaultEngine,
            Some(if automatic {
                "Pages without a rule open here."
            } else {
                "Used in Automatic mode."
            }),
            Some(pop_up(
                &host,
                "defaultEngine",
                Setting::DefaultEngine,
                &default,
                &[(CHROMIUM, "Chromium (recommended)"), (WEBKIT, "WebKit")],
                !automatic,
                roles,
            )),
        ),
        page_row(
            roles,
            "siteRules",
            Some("Sites that always open in one engine."),
            Some(if rules == 0 {
                "None".to_owned()
            } else {
                rules.to_string()
            }),
            cx,
        ),
        page_row(
            roles,
            "streaming",
            Some("Netflix and others whose video is protected."),
            None,
            cx,
        ),
        setting_toggle(
            &host,
            roles,
            "engineSwitchCarriesSignIns",
            Setting::EngineSignIns,
            Some(
                "Copies the site’s cookies and storage to the other engine, so you stay signed in. Never in Incognito windows.",
            ),
            cx,
        ),
        setting_toggle(
            &host,
            roles,
            "engineSwitchKeepsPage",
            Setting::EngineSwitchKeepsPage,
            Some(
                "The page stays on screen until the other engine shows it, at the same scroll position and zoom.",
            ),
            cx,
        ),
        row_with(roles, Setting::EngineDifferences, |row| {
            row.opens().on_click(
                "engine-differences",
                cx.listener(|view, _, _, cx| {
                    view.pane_state.engine_differences = true;
                    cx.notify();
                }),
            )
        }),
    ];
    vec![section_header(roles, "Engines", None), group(roles, rows)]
}

/// Whether rules and the streaming sites decide anything: only in Automatic mode.
fn automatic(host: &Host, cx: &gpui::App) -> bool {
    host.store(cx).settings.engine_mode() == "automatic"
}

/// The sites with a rule and the engine each opens in, by name.
fn site_engines(host: &Host, cx: &gpui::App) -> Vec<(String, Value)> {
    let mut sites: Vec<(String, Value)> = host
        .store(cx)
        .settings
        .value("siteEngines")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect();
    sites.sort_by(|a, b| a.0.cmp(&b.0));
    sites
}

/// Site rules: each site that always opens in one engine.
pub(super) fn site_rules(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let automatic = automatic(&host, cx);
    let add = kit::button(
        "engine-rule-add",
        "Add Rule…",
        kit::Kind::Normal,
        automatic,
        roles,
    )
    .icon("plus")
    .on_click(cx.listener(|view, _, window, cx| open_rule(view, None, window, cx)))
    .into_any_element();
    let mut rules = Vec::new();
    for (site, engine) in site_engines(&host, cx) {
        let current = engine.as_str().unwrap_or(WEBKIT);
        let (s, name) = (host.clone(), site.clone());
        let picker = kit::pop_up_control(
            format!("engine-site-{site}"),
            format!("Engine for {site}"),
            choices(ENGINES),
            current,
            roles,
            move |value, cx| s.edit(cx, |b| b.set_site_rule(&name, Some(value), None)),
        )
        .disabled(!automatic)
        .into_any_element();
        let edit_site = site.clone();
        let edit = kit::icon_button(
            format!("engine-edit-{site}"),
            "pencil",
            "Edit",
            false,
            roles,
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            open_rule(view, Some(edit_site.clone()), window, cx)
        }))
        .into_any_element();
        let (s, name) = (host.clone(), site.clone());
        let remove = kit::icon_button(
            format!("engine-remove-{site}"),
            "trash",
            "Remove",
            false,
            roles,
        )
        .on_click(move |_, _, cx| s.edit(cx, |b| b.set_site_rule(&name, None, None)))
        .into_any_element();
        let controls = div()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .children([picker, edit, remove])
            .into_any_element();
        rules.push(icon_row(
            roles,
            super::site_icon(&host, &format!("https://{site}"), roles, cx),
            &site,
            Some("And its subdomains"),
            Some(controls),
        ));
    }
    if rules.is_empty() {
        rules.push(row(
            roles,
            "No rules yet",
            Some("Add a site to always open it in Chromium or WebKit."),
            None,
        ));
    }
    vec![
        kit::header_with_action(
            roles,
            "Your sites",
            Some(if automatic {
                "A rule covers the site’s subdomains too."
            } else {
                "Rules apply in Automatic mode."
            }),
            vec![add],
        ),
        group(roles, rules),
    ]
}

/// Streaming sites: opening them where their video plays, and what to do when one doesn't.
pub(super) fn streaming(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let (on, fallback) = {
        let settings = &host.store(cx).settings;
        (
            settings.value("streamingInWebKit") != Some(&Value::Bool(false)),
            settings
                .str("protectedVideoFallback")
                .unwrap_or("move")
                .to_owned(),
        )
    };
    let automatic = automatic(&host, cx);
    let mut about = format!(
        "{} and {} more need WebKit’s FairPlay for their protected video.",
        PROTECTED_VIDEO_SITES[..3].join(", "),
        PROTECTED_VIDEO_SITES.len() - 3
    );
    if !automatic {
        about.push_str(" Used in Automatic mode.");
    }
    let fallback = pop_up(
        &host,
        "protectedVideoFallback",
        Setting::ProtectedVideoFallback,
        &fallback,
        FALLBACKS,
        false,
        roles,
    );
    vec![first_group(
        roles,
        vec![
            switch_row(
                roles,
                "setting-streamingInWebKit",
                Setting::ProtectedMedia,
                Some(&about),
                on,
                automatic,
                move |_, _, cx| set_setting(&host, "streamingInWebKit", json!(!on), cx),
            ),
            row(
                roles,
                Setting::ProtectedVideoFallback,
                Some("When a Chromium page’s DRM video stalls, WebKit can usually play it."),
                Some(fallback),
            ),
        ],
    )]
}

/// Privacy's switch for WebKit's own warnings; None without WebKit pages.
pub(super) fn fraud_warnings(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    bay_platform::capabilities::CURRENT.webkit_pages.then(|| {
        setting_toggle(
            &view.host,
            roles,
            "webKitFraudWarnings",
            Setting::WebKitFraudWarnings,
            Some(
                "Shows a warning before a page WebKit knows to be deceptive or harmful. WebKit checks with Safe Browsing through Apple.",
            ),
            cx,
        )
    })
}

/// Reads whether Bay may use the Mac's passkeys, once each time a page that says so shows.
pub(super) fn read_passkeys(view: &mut SettingsWindow) {
    if bay_platform::capabilities::CURRENT.webkit_pages && !view.pane_state.asked_passkeys {
        view.pane_state.asked_passkeys = true;
        view.pane_state.passkey_access = PasskeyAccess::parse(&webkit::passkey_access());
    }
}

/// The Passkeys row, once its access is known; None without WebKit pages.
pub(super) fn passkeys(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    read_passkeys(view);
    let status = view.pane_state.passkey_access?.status;
    let why = match status {
        PasskeyStatus::Unavailable => {
            "This build can’t use passkeys from the Passwords app or other Mac providers. In Chromium, you can still use a phone or security key."
        }
        PasskeyStatus::NotConfigured => {
            "Set up iCloud Keychain or another passkey provider in System Settings."
        }
        PasskeyStatus::Ask => {
            "Allow Bay to use passkeys from the Passwords app and other passkey providers in Chromium and WebKit."
        }
        PasskeyStatus::Denied => {
            "Off. Turn Bay on in System Settings › Privacy & Security › Passkeys Access for Web Browsers."
        }
        PasskeyStatus::Authorized => {
            "Websites can use passkeys saved on this Mac in Chromium and WebKit."
        }
    };
    let button = if status == PasskeyStatus::Ask {
        let this = cx.entity().downgrade();
        Some(kit::action(
            "engine-passkeys-allow",
            "Allow Passkeys…",
            kit::Kind::Normal,
            !view.pane_state.asking_passkeys,
            roles,
            move |_, _, cx| {
                let Ok(period) = this.update(cx, |view, cx| {
                    view.pane_state.asking_passkeys = true;
                    cx.notify();
                    view.host.sharing_period()
                }) else {
                    return;
                };
                let this = this.clone();
                let (to, answer) = futures::channel::oneshot::channel();
                webkit::request_passkey_access(move |a| {
                    let _ = to.send(a);
                });
                cx.spawn(async move |cx| {
                    let access = answer.await.ok().as_ref().and_then(PasskeyAccess::parse);
                    let _ = this.update(cx, |view, cx| {
                        if let Some(access) = access {
                            view.pane_state.passkey_access = Some(access);
                            view.host.finished(
                                period,
                                bay_host::FeatureOutcome::PasskeyAccessRequested(
                                    access.status == PasskeyStatus::Authorized,
                                ),
                            );
                        } else {
                            view.pane_state.asked_passkeys = false;
                        }
                        view.pane_state.asking_passkeys = false;
                        cx.notify();
                    });
                })
                .detach();
            },
        ))
    } else if status == PasskeyStatus::Denied {
        Some(kit::action(
            "engine-passkeys-settings",
            "Open System Settings",
            kit::Kind::Normal,
            true,
            roles,
            |_, _, _| {
                bay_platform::desktop::open_url(
                    "x-apple.systempreferences:com.apple.preference.security",
                    |_| (),
                );
            },
        ))
    } else {
        None
    };
    Some(status_row(roles, Setting::Passkeys, why, button))
}

pub(super) fn sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    if view.pane_state.engine_differences {
        let rows = [
            ("Sign-ins", "Each engine keeps its own cookies and site data in every space. With Bring sign-ins along on, a switch copies the site’s sign-in to the other engine."),
            ("Extensions", "Extensions run only in Chromium. Pages they open stay in Chromium in every mode."),
            ("Ad blocking", "Both engines use your filter lists. WebKit pages get their network and element-hiding rules; script-based filters can’t run there, so a few ads get through."),
            ("DevTools", "DevTools open only on Chromium pages."),
            ("Shared", "Tabs, history, bookmarks, passwords and settings are the same in both engines."),
        ].into_iter().map(|(title,text)| row(roles,title,Some(text),None)).collect();
        let done = kit::sheet_action(
            "engine-differences-done",
            "Done",
            kit::Kind::Main,
            true,
            roles,
            cx.listener(|view, _, _, cx| {
                view.pane_state.engine_differences = false;
                cx.notify();
            }),
        );
        return Some(kit::sheet(
            "engine-differences-sheet",
            460.,
            roles,
            vec![
                kit::sheet_title("How engines differ"),
                div()
                    .mt(px(space::ROW))
                    .child(group(roles, rows))
                    .into_any_element(),
                kit::buttons(Vec::new(), vec![done]),
            ],
            |view, _| view.pane_state.engine_differences = false,
            cx,
        ));
    }
    let rule = view.pane_state.engine_rule.as_ref()?;
    let engine = rule.engine.clone();
    let this = cx.entity().downgrade();
    let picker = kit::pop_up_control(
        "engine-rule-engine",
        "Engine",
        choices(ENGINES),
        &engine,
        roles,
        move |value, cx| {
            let _ = this.update(cx, |view, cx| {
                if let Some(rule) = view.pane_state.engine_rule.as_mut() {
                    rule.engine = value.into();
                }
                cx.notify();
            });
        },
    )
    .into_any_element();
    let error = rule.error.clone();
    let mut body = vec![
        kit::sheet_title(if rule.editing.is_some() {
            "Edit site rule"
        } else {
            "Add site rule"
        }),
        kit::labelled(roles, "Site", field_box(roles, &rule.site, None), None),
        kit::labelled(
            roles,
            "Opens in",
            div().flex().child(picker).into_any_element(),
            None,
        ),
    ];
    if let Some(error) = error {
        body.push(
            kit::note(&error, roles.problem)
                .mt(px(space::ITEM))
                .into_any_element(),
        );
    }
    let cancel = kit::sheet_action(
        "engine-rule-cancel",
        "Cancel",
        kit::Kind::Normal,
        true,
        roles,
        cx.listener(|view, _, _, cx| {
            view.pane_state.engine_rule = None;
            cx.notify();
        }),
    );
    let save = kit::sheet_action(
        "engine-rule-save",
        if rule.editing.is_some() {
            "Save"
        } else {
            "Add"
        },
        kit::Kind::Main,
        true,
        roles,
        cx.listener(|view, _, _, cx| save_rule(view, cx)),
    );
    body.push(kit::buttons(Vec::new(), vec![cancel, save]));
    let sheet = kit::sheet(
        "engine-rule-sheet",
        400.,
        roles,
        body,
        |view, _| view.pane_state.engine_rule = None,
        cx,
    );
    Some(
        div()
            .absolute()
            .inset_0()
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                use gpui::Focusable;
                if !view
                    .pane_state
                    .engine_rule
                    .as_ref()
                    .is_some_and(|rule| rule.site.focus_handle(cx).is_focused(window))
                {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => {
                        cx.stop_propagation();
                        save_rule(view, cx);
                    }
                    "escape" => {
                        cx.stop_propagation();
                        view.pane_state.engine_rule = None;
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .child(sheet)
            .into_any_element(),
    )
}
