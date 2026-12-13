//! Settings › Engines (components/settings/panes/Engines.tsx): mode, default engine, site rules, protected video,
//! switching preferences, WebKit warnings and passkey access.

use bay_platform::webkit;
use bay_runtime::settings_panes::passwords::{PasskeyAccess, PasskeyStatus};
use bay_state::store::{CHROMIUM, PROTECTED_VIDEO_SITES, WEBKIT, site_from_input};
use bay_theme::Theme;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use serde_json::{Value, json};

use super::kit::{self, Choice};
use super::pane_state::EngineRuleSheet;
use crate::Host;
use crate::SettingsWindow;
use crate::controls::{group, icon_row, row, section_header, set_setting, setting_toggle, toggle};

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

fn setting(
    host: &Host,
    key: &'static str,
    current: &str,
    options: &[(&str, &str)],
    width: f32,
    off: bool,
    theme: &Theme,
) -> AnyElement {
    let host = host.clone();
    kit::pop_up(
        format!("setting-{key}"),
        choices(options),
        current,
        width,
        off,
        theme,
        move |value, cx| set_setting(&host, key, json!(value), cx),
    )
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

pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let (mode, default, fallback, streaming, mut sites) = {
        let settings = &host.store(cx).settings;
        (
            settings.engine_mode().to_owned(),
            settings.default_engine().to_owned(),
            settings
                .str("protectedVideoFallback")
                .unwrap_or("move")
                .to_owned(),
            settings.value("streamingInWebKit") != Some(&Value::Bool(false)),
            settings
                .value("siteEngines")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect::<Vec<_>>(),
        )
    };
    sites.sort_by(|a, b| a.0.cmp(&b.0));
    let automatic = mode == "automatic";
    let why = match mode.as_str() {
        CHROMIUM => {
            "Every page opens in Chromium. Streaming sites whose video needs FairPlay won't play."
        }
        WEBKIT => {
            "Every page opens in WebKit, except Bay's own pages and extensions' pages. WebKit pages have no extensions, and a few ads get through there."
        }
        _ => {
            "Most pages open in the default engine. Streaming sites open in WebKit to play protected video, and your site rules apply."
        }
    };
    let mut out = vec![
        section_header(theme, "Engines", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Pages open in",
                    Some(why),
                    Some(setting(
                        &host,
                        "engineMode",
                        &mode,
                        MODES,
                        130.,
                        false,
                        theme,
                    )),
                ),
                row(
                    theme,
                    "Default engine",
                    Some(if automatic {
                        "Pages without a rule open here."
                    } else {
                        "Used in Automatic mode."
                    }),
                    Some(setting(
                        &host,
                        "defaultEngine",
                        &default,
                        &[(CHROMIUM, "Chromium (recommended)"), (WEBKIT, "WebKit")],
                        180.,
                        !automatic,
                        theme,
                    )),
                ),
            ],
        ),
    ];
    let add = crate::controls::button(
        "engine-rule-add",
        "Add Rule…",
        crate::controls::ButtonKind::Default,
        Some("plus"),
        automatic,
        theme,
    )
    .when(automatic, |d| {
        d.on_click(cx.listener(|view, _, window, cx| open_rule(view, None, window, cx)))
    })
    .into_any_element();
    out.push(kit::header_with_action(
        theme,
        "Site rules",
        Some(if automatic {
            "A rule covers the site's subdomains too."
        } else {
            "Rules apply in Automatic mode."
        }),
        vec![add],
    ));
    let stream_switch = toggle("setting-streamingInWebKit", streaming, !automatic, theme)
        .aria_label("Streaming sites")
        .when(automatic, |d| {
            d.on_click({
                let host = host.clone();
                move |_, _, cx| set_setting(&host, "streamingInWebKit", json!(!streaming), cx)
            })
        })
        .into_any_element();
    let streaming_text = format!(
        "{} and {} more open in WebKit, which has the FairPlay their protected video needs.",
        PROTECTED_VIDEO_SITES[..3].join(", "),
        PROTECTED_VIDEO_SITES.len() - 3
    );
    let mut rules = vec![icon_row(
        theme,
        super::site_icon(&host, "https://www.netflix.com", theme, cx),
        "Streaming sites",
        Some(&streaming_text),
        Some(stream_switch),
    )];
    for (site, engine) in sites {
        let current = engine.as_str().unwrap_or(WEBKIT);
        let (s, name) = (host.clone(), site.clone());
        let picker = kit::pop_up(
            format!("engine-site-{site}"),
            choices(ENGINES),
            current,
            110.,
            !automatic,
            theme,
            move |value, cx| s.edit(cx, |b| b.set_site_rule(&name, Some(value), None)),
        );
        let edit_site = site.clone();
        let edit = kit::icon_button(
            format!("engine-edit-{site}"),
            "pencil",
            "Edit",
            false,
            theme,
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
            theme,
        )
        .on_click(move |_, _, cx| s.edit(cx, |b| b.set_site_rule(&name, None, None)))
        .into_any_element();
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .children([picker, edit, remove])
            .into_any_element();
        rules.push(icon_row(
            theme,
            super::site_icon(&host, &format!("https://{site}"), theme, cx),
            &site,
            Some("And its subdomains"),
            Some(controls),
        ));
    }
    out.push(group(theme, rules));
    out.extend([section_header(theme,"Protected video",None), group(theme,vec![row(theme,"When protected video won't play",Some("When a Chromium page's DRM video stalls, WebKit can usually play it."),Some(setting(&host,"protectedVideoFallback",&fallback,FALLBACKS,150.,false,theme)))]),
        section_header(theme,"Switching engines",None),group(theme,vec![
            setting_toggle(&host,theme,"engineSwitchKeepsPage","Keep the page in view while the other engine loads",Some("The page stays on screen until the other engine shows it, at the same scroll position and zoom."),cx),
            setting_toggle(&host,theme,"engineSwitchCarriesSignIns","Bring sign-ins along",Some("Copies the site's cookies and storage to the other engine, so you stay signed in. Never in private windows."),cx),
        ]),section_header(theme,"WebKit pages",None)]);
    let mut rows = vec![setting_toggle(
        &host,
        theme,
        "webKitFraudWarnings",
        "Warn about deceptive sites",
        Some(
            "Shows a warning before a page WebKit knows to be deceptive or harmful. WebKit checks with Safe Browsing through Apple.",
        ),
        cx,
    )];
    rows.extend(passkeys(view, theme, cx));
    rows.push(
        super::kit::pressable_row(
            "engine-differences",
            theme,
            row(theme, "How engines differ", None, None),
        )
        .aria_label("How engines differ")
        .on_click(cx.listener(|view, _, _, cx| {
            view.pane_state.engine_differences = true;
            cx.notify();
        }))
        .into_any_element(),
    );
    out.push(group(theme, rows));
    out
}

pub(super) fn passkeys(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    if !bay_platform::capabilities::CURRENT.webkit_pages {
        return None;
    }
    if !view.pane_state.asked_passkeys {
        view.pane_state.asked_passkeys = true;
        view.pane_state.passkey_access = PasskeyAccess::parse(&webkit::passkey_access());
    }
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
        Some(kit::push_button(
            "engine-passkeys-allow",
            "Allow Passkeys…",
            false,
            view.pane_state.asking_passkeys,
            theme,
            move |_, cx| {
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
        Some(kit::push_button(
            "engine-passkeys-settings",
            "Open System Settings",
            false,
            false,
            theme,
            |_, _| {
                bay_platform::desktop::open_url(
                    "x-apple.systempreferences:com.apple.preference.security",
                    |_| (),
                );
            },
        ))
    } else {
        None
    };
    Some(crate::controls::status_row(theme, "Passkeys", why, button))
}

pub(super) fn sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    if view.pane_state.engine_differences {
        let rows = [
            ("Sign-ins", "Each engine keeps its own cookies and site data in every space. With Bring sign-ins along on, a switch copies the site's sign-in to the other engine."),
            ("Extensions", "Extensions run only in Chromium. Pages they open stay in Chromium in every mode."),
            ("Ad blocking", "Both engines use your filter lists. WebKit pages get their network and element-hiding rules; script-based filters can't run there, so a few ads get through."),
            ("DevTools", "DevTools open only on Chromium pages."),
            ("Shared", "Tabs, history, bookmarks, passwords and settings are the same in both engines."),
        ].into_iter().map(|(title,text)| row(theme,title,Some(text),None)).collect();
        let done = crate::controls::push_button("engine-differences-done", "Done", true, theme)
            .on_click(cx.listener(|view, _, _, cx| {
                view.pane_state.engine_differences = false;
                cx.notify();
            }))
            .into_any_element();
        return Some(kit::sheet(
            "engine-differences-sheet",
            460.,
            theme,
            vec![
                kit::sheet_title("How Engines Differ"),
                div()
                    .mt(px(14.))
                    .child(group(theme, rows))
                    .into_any_element(),
                div()
                    .mt(px(18.))
                    .flex()
                    .justify_end()
                    .child(done)
                    .into_any_element(),
            ],
            |view, _| view.pane_state.engine_differences = false,
            cx,
        ));
    }
    let rule = view.pane_state.engine_rule.as_ref()?;
    let engine = rule.engine.clone();
    let this = cx.entity().downgrade();
    let picker = kit::pop_up(
        "engine-rule-engine",
        choices(ENGINES),
        &engine,
        110.,
        false,
        theme,
        move |value, cx| {
            let _ = this.update(cx, |view, cx| {
                if let Some(rule) = view.pane_state.engine_rule.as_mut() {
                    rule.engine = value.into();
                }
                cx.notify();
            });
        },
    );
    let error = rule.error.clone();
    let mut body = vec![
        kit::sheet_title(if rule.editing.is_some() {
            "Edit Site Rule"
        } else {
            "Add Site Rule"
        }),
        kit::labelled(
            theme,
            "Site",
            crate::controls::field_box(theme, &rule.site, None),
            None,
        ),
        div()
            .mt(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().text_size(px(13.)).child("Opens in"))
            .child(picker)
            .into_any_element(),
    ];
    if let Some(error) = error {
        body.push(
            div()
                .mt(px(10.))
                .text_size(px(12.))
                .text_color(bay_widgets::color("#FF453A"))
                .child(SharedString::from(error))
                .into_any_element(),
        );
    }
    let actions = div()
        .mt(px(18.))
        .flex()
        .justify_end()
        .gap(px(8.))
        .child(
            crate::controls::push_button("engine-rule-cancel", "Cancel", false, theme).on_click(
                cx.listener(|view, _, _, cx| {
                    view.pane_state.engine_rule = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            crate::controls::push_button(
                "engine-rule-save",
                if rule.editing.is_some() {
                    "Save"
                } else {
                    "Add"
                },
                true,
                theme,
            )
            .on_click(cx.listener(|view, _, _, cx| save_rule(view, cx))),
        );
    body.push(actions.into_any_element());
    let sheet = kit::sheet(
        "engine-rule-sheet",
        400.,
        theme,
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
