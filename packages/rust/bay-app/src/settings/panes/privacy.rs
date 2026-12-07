//! Settings › Privacy (components/settings/panes/Privacy.tsx, OwnFilters.tsx, SecureDns.tsx, ShareDiagnostics.tsx):
//! content blocking and its lists, sites without blocking, Secure DNS, site permissions, apps allowed to open links,
//! zoom levels and diagnostics.

use bay_runtime::settings_panes::privacy::{
    self as model, AppAllowance, Blocker, CATEGORIES, SecureDns,
};
use bay_runtime::settings_panes::without_scheme;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::MenuItem;
use bay_widgets::text_input::{TextInput, TextSubmitted};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::data::{self, Sheet, ask, blocker};
use super::kit::{self, Kind};
use super::site_icon;
use crate::prompts::{ConfirmOptions, SETTINGS, when_confirmed_in};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, icon_row, row, section_header, toggle};

/// A site's permissions (SiteSheet): its settings once read, and what Clear Site Data did.
pub struct SiteSheet {
    profile: String,
    origin: String,
    rows: Option<Vec<model::SiteSettingRow>>,
    status: String,
}

/// Add Filter List (AddListSheet).
pub struct AddListSheet {
    url: Entity<TextInput>,
    title: Entity<TextInput>,
    error: Option<String>,
    adding: bool,
}

/// My Filters (MyFiltersSheet): the rules, None until read, in a multi-line field.
pub struct MyFiltersSheet {
    input: Entity<TextInput>,
    loaded: bool,
    saving: bool,
    status: Option<String>,
}

/// NextDNS's configuration or a custom provider (TemplateSheet).
pub struct DnsSheet {
    nextdns: bool,
    entry: Entity<TextInput>,
    error: Option<String>,
}

const SHARING_TOGGLE: &str = "Share anonymous crash reports and usage stats";
const SHARING_SUMMARY: &str = "Crashes, errors, rough feature counts and speed. Never the sites you visit, anything you type or search, or what's in your tabs.";
const WHATS_SENT: &str = "What's Sent";

pub(super) fn keyboard_field(view: &SettingsWindow, window: &gpui::Window, cx: &gpui::App) -> bool {
    use gpui::Focusable;
    match view.data.sheet.as_ref() {
        Some(Sheet::AddList(sheet)) => [&sheet.url, &sheet.title]
            .iter()
            .any(|f| f.focus_handle(cx).is_focused(window)),
        Some(Sheet::DnsTemplate(sheet)) => sheet.entry.focus_handle(cx).is_focused(window),
        _ => false,
    }
}

const SENT: [(&str, &[&str]); 5] = [
    (
        "With everything",
        &[
            "A random install ID, made on this computer (a new one each time sharing is turned back on)",
            "App version and build, operating system version, processor architecture, engine version",
            "Whether it's a test build",
        ],
    ),
    (
        "Crashes and errors",
        &[
            "The error's type and message, with web addresses, paths, file names, quoted text and long numbers taken out",
            "Function names, script file names and line numbers from the stack trace",
            "After a crash: the exception type and name (never its message), and the function names where it was thrown and on the crashing thread, from this app's crash report",
            "Warning and error log lines, cleaned the same way",
        ],
    ),
    (
        "Usage",
        &[
            "Launches, updates, and whether the last session ended cleanly",
            "How many tabs and windows you open (a count, not which)",
            "Opening split view, switching spaces and opening the command bar",
            "The kind of command bar row you pick: history, bookmark, tab, address, search, calculator, emoji or action",
            "Installing an extension, turning sync on or off, translating a page, and which Settings sections you open",
        ],
    ),
    (
        "Speed",
        &[
            "Time to the first window, space switch time, and command bar speed (a sample of keystrokes)",
            "Memory use and the number of tabs, once an hour",
        ],
    ),
    (
        "Never",
        &[
            "Web addresses, site names or page titles",
            "Anything you type or search for",
            "History, bookmarks, passwords or what's in your tabs",
            "Space, extension or file names",
            "Screen recordings",
        ],
    ),
];

/// Reads what the pane shows that it hasn't yet.
fn load(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    if view.data.blocker.want("") {
        blocker("state", json!({}), cx, |this, answer, _| {
            this.data.blocker.answer("", Blocker::parse(&answer));
        });
    }
    if view.data.dns.want("") {
        let shell = view.shell.clone();
        let (tx, rx) = futures::channel::oneshot::channel::<Value>();
        let (mode_tx, mode_rx) = futures::channel::oneshot::channel::<Value>();
        shell.update(cx, |shell, _| {
            shell.engine.call(
                "nn_prefs_get",
                "",
                json!({ "name": "dns_over_https.mode" }),
                move |a| {
                    let _ = mode_tx.send(a);
                },
            );
            shell.engine.call(
                "nn_prefs_get",
                "",
                json!({ "name": "dns_over_https.templates" }),
                move |a| {
                    let _ = tx.send(a);
                },
            );
        });
        cx.spawn(async move |this, cx| {
            let (mode, templates) = (mode_rx.await, rx.await);
            let dns = match (mode, templates) {
                (Ok(m), Ok(t)) if m.get("error").is_none() && t.get("error").is_none() => {
                    Some(SecureDns::from_prefs(&m, &t))
                }
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.data.dns.answer("", dns);
                cx.notify();
            });
        })
        .detach();
    }
    let sites = data::profile_of(view, &kit::shown_space(view, "privacy.sites", cx), cx);
    if view.data.origins.want(&sites) {
        let key = sites.clone();
        ask(
            view,
            "nn_site_settings_origins",
            &sites,
            json!({}),
            cx,
            move |this, a, _| {
                this.data.origins.answer(&key, model::origins(&a));
            },
        );
    }
    let apps = data::profile_of(view, &kit::shown_space(view, "privacy.apps", cx), cx);
    if view.data.apps.want(&apps) {
        let key = apps.clone();
        ask(
            view,
            "nn_external_apps_allowances",
            &apps,
            json!({}),
            cx,
            move |this, a, _| {
                this.data.apps.answer(&key, AppAllowance::parse_list(&a));
            },
        );
    }
    let zoom = data::profile_of(view, &kit::shown_space(view, "privacy.zoom", cx), cx);
    if view.data.zoom.want(&zoom) {
        let key = zoom.clone();
        // A private window's zoom levels go with it.
        if key.starts_with("incognito") {
            view.data.zoom.answer(&key, Vec::new());
        } else {
            ask(
                view,
                "nn_zoom_list",
                &zoom,
                json!({}),
                cx,
                move |this, a, _| {
                    this.data.zoom.answer(&key, model::zoom_rows(&a));
                },
            );
        }
    }
}

/// Runs content blocker changes in order, stopping at one that fails, then reads the blocker again: a change that
/// failed changed nothing (or only those before it).
fn blocker_steps(steps: Vec<(&'static str, Value)>, cx: &mut Context<SettingsWindow>) {
    cx.spawn(async move |this, cx| {
        for (command, args) in steps {
            let (tx, rx) = futures::channel::oneshot::channel::<Value>();
            crate::platform::privacy::content_blocker(command, args, move |a| {
                let _ = tx.send(a);
            });
            if rx.await.map_or(true, |a| a.get("error").is_some()) {
                break;
            }
        }
        let _ = this.update(cx, |this, cx| {
            this.data.blocker.reset();
            cx.notify();
        });
    })
    .detach();
}

fn toggle_category(
    view: &SettingsWindow,
    category: &str,
    on: bool,
    cx: &mut Context<SettingsWindow>,
) {
    let Some(Some(state)) = view.data.blocker.value.as_ref() else {
        return;
    };
    let (lists, enabled) = state.category_change(category, on);
    let mut steps: Vec<(&'static str, Value)> = lists
        .into_iter()
        .map(|(id, on)| ("setList", json!({ "id": id, "enabled": on })))
        .collect();
    if let Some(enabled) = enabled {
        steps.push(("setEnabled", json!({ "enabled": enabled })));
    }
    if on || category != "ads" {
        return blocker_steps(steps, cx);
    }
    let options = ConfirmOptions::new(
        "Turn Off Ad Blocker?",
        "Bay's Ad Blocker hides ads so pages load faster and feel cleaner.",
        "Turn Off",
    )
    .within(SETTINGS);
    when_confirmed_in(options, cx, |_, cx| blocker_steps(steps, cx));
}

/// A list turned on turns the blocker on too (enableFilterList).
fn toggle_list(view: &SettingsWindow, id: &str, on: bool, cx: &mut Context<SettingsWindow>) {
    let blocker_off = matches!(view.data.blocker.value.as_ref(), Some(Some(b)) if !b.enabled);
    let mut steps = vec![("setList", json!({ "id": id, "enabled": on }))];
    if on && blocker_off {
        steps.push(("setEnabled", json!({ "enabled": true })));
    }
    blocker_steps(steps, cx);
}

pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    load(view, cx);
    let state = view.data.blocker.value.clone().flatten();
    let ready = state.is_some();
    let mut out = vec![section_header(
        theme,
        "Content blocking",
        Some(if cfg!(target_os = "macos") {
            "Built on EasyList and EasyPrivacy. Blocking happens on this Mac."
        } else {
            "Built on EasyList and EasyPrivacy. Blocking happens on this device."
        }),
    )];
    let mut rows: Vec<AnyElement> = CATEGORIES
        .iter()
        .filter_map(|c| {
            let title = c.toggle?;
            let on = state.as_ref().is_some_and(|s| s.category_on(c.id));
            let id = c.id;
            let switch = toggle(SharedString::from(format!("block-{id}")), on, !ready, theme)
                .aria_label(title)
                .when(ready, |t| {
                    t.on_click(
                        cx.listener(move |this, _, _, cx| toggle_category(this, id, !on, cx)),
                    )
                })
                .into_any_element();
            Some(row(theme, title, None, Some(switch)))
        })
        .collect();
    rows.push(row(
        theme,
        "Advanced Settings",
        Some("Block common components found across the web by using additional rules and filters."),
        Some(
            kit::button("filter-lists", "Advanced…", Kind::Plain, ready, theme)
                .when(ready, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        this.data.sheet = Some(Sheet::FilterLists);
                        cx.notify();
                    }))
                })
                .into_any_element(),
        ),
    ));
    out.push(group(theme, rows));
    out.extend(own_filters(view, state.as_ref(), theme, cx));
    if let Some(s) = state.as_ref() {
        out.extend(host_section(
            view,
            theme,
            "Sites without blocking",
            "Turned off from a site's controls. Blocking applies to subdomains too.",
            &s.allowed_hosts,
            "setAllowed",
            cx,
        ));
        out.extend(host_section(
            view,
            theme,
            "Blocked sites you allowed",
            "You chose to visit these despite a filter list. Bay still blocks ads on them.",
            &s.allowed_pages,
            "setPageAllowed",
            cx,
        ));
    }
    out.extend(secure_dns(view, theme, cx));
    out.extend(site_permissions(view, theme, cx));
    out.extend(app_links(view, theme, cx));
    out.extend(zoom_levels(view, theme, cx));
    if let Some(s) = state.as_ref() {
        out.push(
            kit::note(&s.rules_loaded(), 11.5, &theme.text_tertiary)
                .line_height(px(13.))
                .mt(px(14.))
                .into_any_element(),
        );
    }
    out.extend(diagnostics(theme, cx));
    out
}

/// Your lists and filters (OwnFilters).
fn own_filters(
    view: &SettingsWindow,
    state: Option<&Blocker>,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let ready = state.is_some();
    let add = crate::settings::controls::button(
        "add-list",
        "Add List…",
        crate::settings::controls::ButtonKind::Default,
        Some("plus"),
        ready,
        theme,
    )
    .when(ready, |b| {
        b.on_click(cx.listener(|this, _, window, cx| {
            let url = kit::new_field("https://example.com/filters.txt", "", cx);
            let title = kit::new_field("My list", "", cx);
            gpui::Focusable::focus_handle(url.read(cx), cx).focus(window, cx);
            this.data.sheet = Some(Sheet::AddList(AddListSheet {
                url,
                title,
                error: None,
                adding: false,
            }));
            cx.notify();
        }))
    })
    .into_any_element();
    let mut rows: Vec<AnyElement> = Vec::new();
    for l in state.into_iter().flat_map(|s| s.own_lists()) {
        let (id, on, url) = (l.id.clone(), l.enabled, l.url.clone().unwrap_or_default());
        let check = {
            let id = id.clone();
            crate::settings::controls::checkbox(SharedString::from(format!("own-{id}")), on, theme)
                .aria_label(SharedString::from(l.title.clone()))
                .on_click(cx.listener(move |this, _, _, cx| toggle_list(this, &id, !on, cx)))
        };
        let remove = {
            let id = id.clone();
            kit::icon_button(
                SharedString::from(format!("own-remove-{id}")),
                "trash",
                "Remove",
                theme,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                blocker_steps(vec![("removeList", json!({ "id": id }))], cx)
            }))
        };
        rows.push(
            div()
                .min_h(px(40.))
                .px(px(12.))
                .py(px(9.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(site_icon(&view.shell, &url, theme, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div().flex().items_center().gap(px(7.)).child(check).child(
                                div()
                                    .text_size(px(13.))
                                    .child(SharedString::from(l.title.clone())),
                            ),
                        )
                        .child(
                            kit::note(
                                &format!("{url} · {}", model::filters_text(l.filters)),
                                11.5,
                                &theme.text_secondary,
                            )
                            .mt(px(2.)),
                        ),
                )
                .child(remove)
                .into_any_element(),
        );
    }
    let edit = kit::button("my-filters", "Edit…", Kind::Plain, ready, theme)
        .when(ready, |b| {
            b.on_click(cx.listener(|this, _, window, cx| open_my_filters(this, window, cx)))
        })
        .into_any_element();
    rows.push(row(
        theme,
        "My filters",
        Some(&model::my_filters_description(
            state.and_then(Blocker::my_filters),
        )),
        Some(edit),
    ));
    vec![
        kit::header(
            theme,
            "Your lists and filters",
            Some("Lists you add update with the built-in ones."),
            Some(add),
        ),
        group(theme, rows),
    ]
}

/// Sites the blocker leaves alone, each with Block Again.
fn host_section(
    view: &SettingsWindow,
    theme: &Theme,
    title: &str,
    description: &str,
    hosts: &[String],
    command: &'static str,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    if hosts.is_empty() {
        return Vec::new();
    }
    let rows = hosts
        .iter()
        .map(|host| {
            let h = host.clone();
            let again = kit::button(
                SharedString::from(format!("{command}-{host}")),
                "Block Again",
                Kind::Plain,
                true,
                theme,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                let args = json!({ "host": h, "allowed": false, "remember": false });
                blocker_steps(vec![(command, args)], cx)
            }))
            .into_any_element();
            icon_row(
                theme,
                site_icon(&view.shell, &format!("https://{host}"), theme, cx),
                host,
                None,
                Some(again),
            )
        })
        .collect();
    vec![
        section_header(theme, title, Some(description)),
        group(theme, rows),
    ]
}

fn apply_dns(view: &SettingsWindow, mode: &str, templates: &str, cx: &mut Context<SettingsWindow>) {
    let (mode, templates) = (mode.to_owned(), templates.to_owned());
    let templates = if mode == "secure" {
        templates
    } else {
        String::new()
    };
    ask(
        view,
        "nn_prefs_set",
        "",
        json!({ "name": "dns_over_https.templates", "value": templates }),
        cx,
        move |this, _, cx| {
            ask(
                this,
                "nn_prefs_set",
                "",
                json!({ "name": "dns_over_https.mode", "value": mode }),
                cx,
                |this, _, _| this.data.dns.reset(),
            );
        },
    );
}

/// Network › Secure DNS (SecureDnsSection): hidden until Chrome's setting is read.
fn secure_dns(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let Some(Some(dns)) = view.data.dns.value.clone() else {
        return Vec::new();
    };
    let choice = dns.choice();
    let shown = model::dns_options()
        .into_iter()
        .find(|(v, _, _)| *v == choice)
        .map_or("", |(_, t, _)| t);
    let this = cx.entity().downgrade();
    let current = dns.templates.clone();
    let mut control = crate::settings::controls::pop_up("secure-dns", shown, 190., theme);
    if dns.managed {
        control = control.opacity(0.45);
    } else {
        control = control.on_click(move |_, window, cx| {
            let items: Vec<MenuItem> = model::dns_options()
                .into_iter()
                .flat_map(|(v, t, sep)| {
                    sep.then(MenuItem::separator)
                        .into_iter()
                        .chain([MenuItem::action(v, t).checked(v == choice)])
                })
                .collect();
            let origin = window.window_handle();
            let (this, current, choice) = (this.clone(), current.clone(), choice.clone());
            crate::platform::menus::show(window, items, cx, move |answer, cx| {
                let Ok(selection) = answer else { return };
                let _ = origin.update(cx, |_, window, cx| {
                    let Some(next) = selection.filter(|c| *c != choice) else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| match next.as_str() {
                        "off" | "automatic" => apply_dns(this, &next, "", cx),
                        "nextdns" | "custom" => {
                            open_dns_sheet(this, next == "nextdns", current, window, cx)
                        }
                        provider => {
                            if let Some(t) = model::provider_template(provider) {
                                apply_dns(this, "secure", t, cx);
                            }
                        }
                    });
                });
            });
        });
    }
    vec![
        section_header(theme, "Network", None),
        group(
            theme,
            vec![row(
                theme,
                "Secure DNS",
                Some(&dns.description()),
                Some(control.into_any_element()),
            )],
        ),
    ]
}

/// Site permissions (SitePermissions): the sites with a setting, each opening its sheet.
fn site_permissions(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let picker = kit::space_picker(view, "privacy.sites", theme, cx);
    let profile = data::profile_of(view, &kit::shown_space(view, "privacy.sites", cx), cx);
    let rows: Vec<AnyElement> = match view.data.origins.value.clone() {
        None => Vec::new(),
        Some(list) if list.is_empty() => vec![row(
            theme,
            "No sites yet",
            Some("Sites appear here after you allow or block something for them."),
            None,
        )],
        Some(list) => list
            .iter()
            .map(|origin| {
                let (o, p) = (origin.clone(), profile.clone());
                kit::pressable_row(
                    SharedString::from(format!("site-{origin}")),
                    theme,
                    icon_row(
                        theme,
                        site_icon(&view.shell, origin, theme, cx),
                        without_scheme(origin),
                        None,
                        None,
                    ),
                )
                .on_click(cx.listener(move |this, _, _, cx| open_site(this, &p, &o, cx)))
                .into_any_element()
            })
            .collect(),
    };
    vec![
        kit::header(
            theme,
            "Site permissions",
            Some("Pop-ups, camera, location and other permissions you've set for sites."),
            picker,
        ),
        group(theme, rows),
    ]
}

fn open_site(
    view: &mut SettingsWindow,
    profile: &str,
    origin: &str,
    cx: &mut Context<SettingsWindow>,
) {
    view.data.sheet = Some(Sheet::Site(SiteSheet {
        profile: profile.to_owned(),
        origin: origin.to_owned(),
        rows: None,
        status: String::new(),
    }));
    load_site(view, cx);
}

fn load_site(view: &SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::Site(site)) = view.data.sheet.as_ref() else {
        return;
    };
    let (profile, origin) = (site.profile.clone(), site.origin.clone());
    ask(
        view,
        "nn_site_settings_get",
        &profile,
        json!({ "origin": origin }),
        cx,
        move |this, a, _| {
            if let Some(Sheet::Site(site)) = this.data.sheet.as_mut()
                && site.origin == origin
            {
                site.rows = Some(model::site_setting_rows(
                    a.get("settings").unwrap_or(&Value::Null),
                ));
            }
        },
    );
}

/// A change to the site's settings, then the sheet and the list read again.
fn site_changed(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    load_site(this, cx);
    this.data.origins.reset();
}

/// Apps allowed to open links (AppLinks).
fn app_links(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let picker = kit::space_picker(view, "privacy.apps", theme, cx);
    let profile = data::profile_of(view, &kit::shown_space(view, "privacy.apps", cx), cx);
    let rows: Vec<AnyElement> = match view.data.apps.value.clone() {
        None => Vec::new(),
        Some(list) if list.is_empty() => vec![row(
            theme,
            "No apps yet",
            Some("Check “Always allow” when a site opens an app, and it shows up here."),
            None,
        )],
        Some(list) => list
            .iter()
            .map(|a| {
                let icon = a
                    .icon
                    .as_deref()
                    .and_then(|i| kit::data_image(&mut view.data.images, i))
                    .map(|img| gpui::img(img).size(px(20.)).into_any_element())
                    .unwrap_or_else(|| site_icon(&view.shell, &a.origin, theme, cx));
                let (p, origin, scheme) = (profile.clone(), a.origin.clone(), a.scheme.clone());
                let remove = kit::button(
                    SharedString::from(format!("app-{}|{}", a.origin, a.scheme)),
                    "Remove",
                    Kind::Plain,
                    true,
                    theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let args = json!({ "origin": origin, "scheme": scheme });
                    ask(
                        this,
                        "nn_external_apps_remove",
                        &p,
                        args,
                        cx,
                        |this, _, _| this.data.apps.reset(),
                    );
                }))
                .into_any_element();
                icon_row(theme, icon, a.title(), Some(&a.description()), Some(remove))
            })
            .collect(),
    };
    vec![
        kit::header(
            theme,
            "Apps allowed to open links",
            Some("Sites that open another app without asking first."),
            picker,
        ),
        group(theme, rows),
    ]
}

/// Zoom levels (ZoomLevels): only when a site has one.
fn zoom_levels(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let Some(levels) = view.data.zoom.value.clone().filter(|l| !l.is_empty()) else {
        return Vec::new();
    };
    let picker = kit::space_picker(view, "privacy.zoom", theme, cx);
    let profile = data::profile_of(view, &kit::shown_space(view, "privacy.zoom", cx), cx);
    let rows = levels
        .iter()
        .map(|(host, percent)| {
            let (p, h) = (profile.clone(), host.clone());
            let reset = kit::button(
                SharedString::from(format!("zoom-{host}")),
                "Reset",
                Kind::Plain,
                true,
                theme,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let args = json!({ "host": h.to_lowercase(), "level": 0 });
                ask(this, "nn_zoom_set", &p, args, cx, |this, _, _| {
                    this.data.zoom.reset()
                });
            }))
            .into_any_element();
            icon_row(
                theme,
                site_icon(&view.shell, &format!("https://{host}"), theme, cx),
                host,
                Some(percent),
                Some(reset),
            )
        })
        .collect();
    vec![
        kit::header(theme, "Zoom levels", None, picker),
        group(theme, rows),
    ]
}

/// Crash reports and usage (ShareDiagnosticsSection): consent is local and opt-out stops delivery immediately.
fn diagnostics(theme: &Theme, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let mut sections = vec![
        section_header(theme, "Crash reports and usage", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    SHARING_TOGGLE,
                    Some(SHARING_SUMMARY),
                    Some(
                        toggle(
                            "share-diagnostics",
                            crate::telemetry::sharing(),
                            false,
                            theme,
                        )
                        .aria_label(SHARING_TOGGLE)
                        .on_click(|_, _, cx| {
                            crate::telemetry::set_sharing(!crate::telemetry::sharing(), cx)
                        })
                        .into_any_element(),
                    ),
                ),
                kit::pressable_row(
                    "whats-sent",
                    theme,
                    row(
                        theme,
                        WHATS_SENT,
                        Some(if cfg!(target_os = "macos") {
                            "Every field, and what never leaves this Mac."
                        } else {
                            "Every field, and what never leaves this device."
                        }),
                        None,
                    ),
                )
                .aria_label(WHATS_SENT)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.data.sheet = Some(Sheet::WhatsSent);
                    cx.notify();
                }))
                .into_any_element(),
            ],
        ),
    ];
    if let Some(error) = crate::telemetry::error() {
        sections.push(
            kit::note(&error, 11.5, &theme.text_secondary)
                .mt(px(8.))
                .into_any_element(),
        );
    }
    sections
}

// MARK: Sheets

pub(super) fn sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    Some(match view.data.sheet.as_ref()? {
        Sheet::FilterLists => filter_lists_sheet(view, theme, cx),
        Sheet::Site(_) => site_sheet(view, theme, cx),
        Sheet::AddList(_) => add_list_sheet(view, theme, cx),
        Sheet::MyFilters(_) => my_filters_sheet(view, theme, cx),
        Sheet::DnsTemplate(_) => dns_sheet(view, theme, cx),
        Sheet::WhatsSent => whats_sent_sheet(theme, cx),
        _ => return None,
    })
}

/// The NextDNS or Custom DNS Provider sheet (SecureDns TemplateSheet), its field focused and filled from `current`.
pub fn open_dns_sheet(
    view: &mut SettingsWindow,
    nextdns: bool,
    current: String,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let text = if nextdns {
        model::nextdns_id(current.trim())
            .unwrap_or_default()
            .to_owned()
    } else {
        current
    };
    let entry = kit::new_field(
        if nextdns {
            "abc123"
        } else {
            "https://dns.example.com/dns-query{?dns}"
        },
        &text,
        cx,
    );
    gpui::Focusable::focus_handle(entry.read(cx), cx).focus(window, cx);
    view.data.sheet = Some(Sheet::DnsTemplate(DnsSheet {
        nextdns,
        entry,
        error: None,
    }));
    cx.notify();
}

/// Opens My Filters, its field focused and filled once the rules are read.
fn open_my_filters(
    view: &mut SettingsWindow,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let input = kit::new_field("||ads.example.com^", "", cx);
    input.update(cx, |field, cx| field.set_multiline(MY_FILTERS_ROWS, cx));
    cx.subscribe(&input, |view, _, _: &TextSubmitted, cx| {
        save_my_filters(view, cx)
    })
    .detach();
    gpui::Focusable::focus_handle(input.read(cx), cx).focus(window, cx);
    view.data.sheet = Some(Sheet::MyFilters(MyFiltersSheet {
        input: input.clone(),
        loaded: false,
        saving: false,
        status: None,
    }));
    blocker("userFilters", json!({}), cx, move |view, answer, cx| {
        let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_mut() else {
            return;
        };
        if sheet.input != input {
            return;
        }
        let Some(text) = answer
            .get("text")
            .and_then(Value::as_str)
            .filter(|_| answer.get("error").is_none())
        else {
            sheet.status = Some(
                answer
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("The filters couldn't be read. Close this sheet and try again.")
                    .to_owned(),
            );
            return;
        };
        sheet.loaded = true;
        let text = text.to_owned();
        input.update(cx, |field, cx| {
            field.set_text(text, cx);
            field.move_to_end(cx);
        });
    });
    cx.notify();
}

/// Rows My Filters' field shows (260 points, less its padding, in 17-point lines).
const MY_FILTERS_ROWS: usize = 13;

fn save_my_filters(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_mut() else {
        return;
    };
    if !sheet.loaded || sheet.saving {
        return;
    }
    sheet.saving = true;
    let input = sheet.input.clone();
    let text = input.read(cx).text().to_owned();
    blocker(
        "setUserFilters",
        json!({ "text": text }),
        cx,
        move |view, answer, _| {
            let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_mut() else {
                return;
            };
            if sheet.input != input {
                return;
            }
            match answer["error"].as_str() {
                Some(error) => {
                    sheet.saving = false;
                    sheet.status = Some(error.to_owned());
                }
                None => {
                    view.data.sheet = None;
                    view.data.blocker.reset();
                }
            }
        },
    );
    cx.notify();
}

/// Import…: a text file's rules after those in the field.
fn import_my_filters(cx: &mut Context<SettingsWindow>) {
    let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            return;
        };
        let Some(imported) = paths.first().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return;
        };
        let _ = this.update(cx, |view, cx| {
            if let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_ref() {
                let joined = model::join_filters(sheet.input.read(cx).text(), &imported);
                sheet.input.update(cx, |field, cx| {
                    field.set_text(joined, cx);
                    field.move_to_end(cx);
                });
            }
        });
    })
    .detach();
}

/// Export…: the rules saved as a text file ("Exported." once written).
fn export_my_filters(view: &SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_ref() else {
        return;
    };
    let text = sheet.input.read(cx).text().to_owned();
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&home, Some("Bay filters.txt"));
    cx.spawn(async move |this, cx| {
        let saved = match chosen.await {
            Ok(Ok(Some(path))) => std::fs::write(path, text).is_ok(),
            _ => false,
        };
        let _ = this.update(cx, |view, cx| {
            if let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_mut() {
                sheet.status = saved.then(|| "Exported.".to_owned());
                cx.notify();
            }
        });
    })
    .detach();
}

/// My Filters (MyFiltersSheet): the rules in a monospaced multi-line field, with Import…, Export… and Save.
fn my_filters_sheet(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let (input, loaded, saving) = (sheet.input.clone(), sheet.loaded, sheet.saving);
    let status = sheet.status.clone().unwrap_or_default();
    let has_text = !input.read(cx).text().is_empty();
    let placeholder = bay_widgets::color(&theme.text_tertiary).into();
    input.update(cx, |field, cx| field.style(placeholder, 12., cx));
    let form = form_colors(theme.dark);
    let body = vec![
        kit::sheet_title("My Filters"),
        kit::note(MY_FILTERS_HELP, 12., &theme.text_secondary)
            .mt(px(4.))
            .line_height(px(16.))
            .into_any_element(),
        div()
            .mt(px(12.))
            .h(px(260.))
            .rounded(px(7.))
            .p(px(4.))
            .bg(bay_widgets::color(form.field))
            .border(px(1.))
            .border_color(bay_widgets::color(form.field_border))
            .font_family(crate::tokens::mono_font())
            .text_color(bay_widgets::color(&theme.text_primary))
            .child(input)
            .into_any_element(),
        div()
            .mt(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                kit::button("my-filters-import", "Import…", Kind::Plain, loaded, theme)
                    .when(loaded, |b| {
                        b.on_click(cx.listener(|_, _, _, cx| import_my_filters(cx)))
                    }),
            )
            .child(
                kit::button("my-filters-export", "Export…", Kind::Plain, has_text, theme)
                    .when(has_text, |b| {
                        b.on_click(cx.listener(|view, _, _, cx| export_my_filters(view, cx)))
                    }),
            )
            .child(
                kit::note(&status, 11.5, &theme.text_tertiary)
                    .flex_1()
                    .min_w_0(),
            )
            .child(kit::close_button(
                "my-filters-cancel",
                "Cancel",
                Kind::Plain,
                theme,
                cx,
            ))
            .child(
                kit::button(
                    "my-filters-save",
                    if saving { "Saving…" } else { "Save" },
                    Kind::Primary,
                    loaded && !saving,
                    theme,
                )
                .when(loaded && !saving, |b| {
                    b.on_click(cx.listener(|view, _, _, cx| save_my_filters(view, cx)))
                }),
            )
            .into_any_element(),
    ];
    kit::sheet_frame("my-filters", 560., theme, body, cx)
}

const MY_FILTERS_HELP: &str = "One rule a line, in adblock syntax: ||ads.example.com^ blocks a host, example.com##.banner hides an element, @@||example.com^ allows one.";

/// Advanced Ad Block Settings (FilterListsSheet): every list by category, each with its checkbox.
fn filter_lists_sheet(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let state = view
        .data
        .blocker
        .value
        .clone()
        .flatten()
        .unwrap_or_default();
    let mut sections: Vec<AnyElement> = Vec::new();
    for c in CATEGORIES {
        let lists: Vec<_> = state.lists_in(c.id).cloned().collect();
        if lists.is_empty() {
            continue;
        }
        sections.push(section_header(theme, c.section, None));
        sections.push(group(
            theme,
            lists
                .iter()
                .map(|l| {
                    let (id, on) = (l.id.clone(), l.enabled);
                    let check = div()
                        .id(SharedString::from(format!("list-{id}")))
                        .role(gpui::Role::CheckBox)
                        .aria_label(SharedString::from(l.title.clone()))
                        .aria_toggled(if on {
                            gpui::Toggled::True
                        } else {
                            gpui::Toggled::False
                        })
                        .focusable()
                        .tab_stop(true)
                        .keyboard_click_on_key_down()
                        .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(crate::pages::checkbox_mark(
                            SharedString::from(format!("list-box-{id}")),
                            on,
                            theme,
                        ))
                        .child(
                            div()
                                .text_size(px(13.))
                                .child(SharedString::from(l.title.clone())),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| toggle_list(this, &id, !on, cx)),
                        );
                    div()
                        .px(px(12.))
                        .py(px(9.))
                        .flex()
                        .flex_col()
                        .child(check)
                        .child(
                            kit::note(&model::list_description(l), 11.5, &theme.text_secondary)
                                .line_height(px(15.))
                                .mt(px(2.)),
                        )
                        .into_any_element()
                })
                .collect(),
        ));
    }
    let body =
        vec![
        kit::sheet_title("Advanced Ad Block Settings"),
        kit::note(
            "Block common components found across the web by using additional rules and filters.",
            12.,
            &theme.text_secondary,
        )
        .mt(px(4.))
        .line_height(gpui::relative(1.23))
        .into_any_element(),
        div()
            .id("filter-lists-scroll")
            .mt(px(8.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .children(sections)
            .into_any_element(),
        div()
            .mt(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                kit::note(&state.footnote(), 11.5, &theme.text_tertiary)
                    .line_height(gpui::relative(1.23))
                    .flex_1()
                    .min_w_0(),
            )
            .child(kit::close_button("filter-lists-done", "Done", Kind::Primary, theme, cx))
            .into_any_element(),
    ];
    kit::sheet_frame("filter-lists", 500., theme, body, cx)
}

fn site_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(Sheet::Site(site)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let (profile, origin, status) = (
        site.profile.clone(),
        site.origin.clone(),
        site.status.clone(),
    );
    let rows: Vec<AnyElement> = site
        .rows
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            let (p, o) = (profile.clone(), origin.clone());
            let kind = r.kind;
            let options = model::SITE_VALUES
                .iter()
                .map(|(v, t)| ((*v).to_owned(), (*t).to_owned()))
                .collect();
            let this = cx.entity().downgrade();
            let control = kit::pop_up(
                SharedString::from(format!("site-setting-{kind}")),
                options,
                &r.chosen,
                100.,
                theme,
                move |value, cx| {
                    let args = json!({ "origin": o, "type": kind, "value": value });
                    let p = p.clone();
                    let _ = this.update(cx, |this, cx| {
                        ask(this, "nn_site_settings_set", &p, args, cx, |this, _, cx| {
                            site_changed(this, cx)
                        });
                    });
                },
            );
            row(theme, r.title, r.description.as_deref(), Some(control))
        })
        .collect();
    let reset = {
        let (p, o) = (profile.clone(), origin.clone());
        kit::button("site-reset", "Reset Permissions", Kind::Plain, true, theme).on_click(
            cx.listener(move |this, _, _, cx| {
                ask(
                    this,
                    "nn_site_settings_reset",
                    &p,
                    json!({ "origin": o }),
                    cx,
                    |this, _, cx| site_changed(this, cx),
                );
            }),
        )
    };
    let clear = {
        let (p, o) = (profile.clone(), origin.clone());
        kit::button("site-clear", "Clear Site Data", Kind::Plain, true, theme).on_click(
            cx.listener(move |this, _, _, cx| {
                ask(
                    this,
                    "nn_site_data_clear",
                    &p,
                    json!({ "origin": o }),
                    cx,
                    |this, a, _| {
                        if let Some(Sheet::Site(site)) = this.data.sheet.as_mut() {
                            site.status = model::cleared_text(&a);
                        }
                    },
                );
            }),
        )
    };
    let body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(site_icon(&view.shell, &origin, theme, cx))
            .child(
                div()
                    .flex_1()
                    .child(kit::sheet_title(without_scheme(&origin))),
            )
            .into_any_element(),
        div()
            .id("site-scroll")
            .mt(px(12.))
            .max_h(px(380.))
            .overflow_y_scroll()
            .child(group(theme, rows))
            .into_any_element(),
        div()
            .mt(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(reset)
            .child(clear)
            .child(
                kit::note(&status, 12., &theme.text_secondary)
                    .flex_1()
                    .min_w_0(),
            )
            .child(kit::close_button(
                "site-done",
                "Done",
                Kind::Primary,
                theme,
                cx,
            ))
            .into_any_element(),
    ];
    kit::sheet_frame("site", 460., theme, body, cx)
}

pub(super) fn add_list(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::AddList(sheet)) = this.data.sheet.as_mut() else {
        return;
    };
    let url = sheet.url.read(cx).text().trim().to_owned();
    if !model::valid_list_url(&url) {
        sheet.error = Some("Enter the list's address, starting with https://.".to_owned());
        return cx.notify();
    }
    let title = sheet.title.read(cx).text().trim().to_owned();
    sheet.adding = true;
    sheet.error = None;
    blocker(
        "addList",
        json!({ "url": url, "title": title }),
        cx,
        |this, a, _| {
            this.data.blocker.reset();
            match a.get("error").and_then(Value::as_str) {
                Some(error) => {
                    if let Some(Sheet::AddList(sheet)) = this.data.sheet.as_mut() {
                        sheet.adding = false;
                        sheet.error = Some(if error.is_empty() {
                            "Couldn't add the list.".to_owned()
                        } else {
                            error.to_owned()
                        });
                    }
                }
                None => this.data.sheet = None,
            }
        },
    );
    cx.notify();
}

fn add_list_sheet(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Some(Sheet::AddList(sheet)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let form = form_colors(theme.dark);
    let (line, ink) = match &sheet.error {
        Some(e) => (e.clone(), form.destructive.to_owned()),
        None => (
            "Lists in adblock (uBlock Origin, AdGuard) syntax. Only add lists you trust: a list decides what pages can load."
                .to_owned(),
            theme.text_tertiary.clone(),
        ),
    };
    let adding = sheet.adding;
    let body = vec![
        kit::sheet_title("Add Filter List"),
        kit::labelled("Address", &sheet.url, theme),
        kit::labelled("Name (optional)", &sheet.title, theme),
        kit::note(&line, 11.5, &ink)
            .mt(px(10.))
            .line_height(px(15.))
            .into_any_element(),
        kit::buttons(
            Vec::new(),
            vec![
                kit::close_button("add-list-cancel", "Cancel", Kind::Plain, theme, cx),
                kit::button(
                    "add-list-add",
                    if adding { "Adding…" } else { "Add" },
                    Kind::Primary,
                    !adding,
                    theme,
                )
                .when(!adding, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| add_list(this, cx)))
                })
                .into_any_element(),
            ],
        ),
    ];
    kit::sheet_frame("add-list", 460., theme, body, cx)
}

pub(super) fn use_dns(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::DnsTemplate(sheet)) = this.data.sheet.as_mut() else {
        return;
    };
    match model::template_from_entry(sheet.nextdns, sheet.entry.read(cx).text()) {
        Ok(template) => {
            this.data.sheet = None;
            apply_dns(this, "secure", &template, cx);
        }
        Err(e) => sheet.error = Some(e.to_owned()),
    }
    cx.notify();
}

fn dns_sheet(view: &SettingsWindow, theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let Some(Sheet::DnsTemplate(sheet)) = view.data.sheet.as_ref() else {
        return div().into_any_element();
    };
    let form = form_colors(theme.dark);
    let body = vec![
        kit::sheet_title(if sheet.nextdns {
            "NextDNS"
        } else {
            "Custom DNS Provider"
        }),
        kit::labelled(
            if sheet.nextdns {
                "Configuration ID (from my.nextdns.io)"
            } else {
                "DNS-over-HTTPS address"
            },
            &sheet.entry,
            theme,
        ),
        div()
            .when_some(sheet.error.clone(), |d, e| {
                d.child(kit::note(&e, 12., form.destructive).mt(px(10.)))
            })
            .into_any_element(),
        kit::buttons(
            Vec::new(),
            vec![
                kit::close_button("dns-cancel", "Cancel", Kind::Plain, theme, cx),
                kit::button("dns-use", "Use", Kind::Primary, true, theme)
                    .on_click(cx.listener(|this, _, _, cx| use_dns(this, cx)))
                    .into_any_element(),
            ],
        ),
    ];
    kit::sheet_frame("dns", 440., theme, body, cx)
}

fn whats_sent_sheet(theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let sections: Vec<AnyElement> = SENT
        .iter()
        .flat_map(|(title, items)| {
            [
                section_header(theme, title, None),
                group(
                    theme,
                    items
                        .iter()
                        .map(|item| {
                            div()
                                .min_h(px(40.))
                                .px(px(12.))
                                .py(px(9.))
                                .child(kit::note(item, 12.5, &theme.text_primary))
                                .into_any_element()
                        })
                        .collect(),
                ),
            ]
        })
        .collect();
    let body = vec![
        kit::sheet_title(WHATS_SENT),
        kit::note(
            &format!(
                "Only while “{SHARING_TOGGLE}” is on. baybrowser.in counts update checks by version and day, and whether it's this copy's first. Nothing else."
            ),
            12.,
            &theme.text_secondary,
        )
        .line_height(px(16.))
        .mt(px(4.))
        .into_any_element(),
        div()
            .id("whats-sent-scroll")
            .mt(px(4.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .children(sections)
            .into_any_element(),
        div()
            .mt(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                kit::note(
                    if cfg!(target_os = "macos") {
                        "Sent to baybrowser.in with a random ID made on this Mac, and kept on our own servers. No third parties. Turning this off stops it at once and deletes anything waiting to be sent. This setting doesn't sync."
                    } else {
                        "Sent to baybrowser.in with a random ID made on this device, and kept on our own servers. No third parties. Turning this off stops it at once and deletes anything waiting to be sent. This setting doesn't sync."
                    },
                    11.5,
                    &theme.text_tertiary,
                )
                .line_height(px(15.))
                .flex_1()
                .min_w_0(),
            )
            .child(kit::close_button("whats-sent-done", "Done", Kind::Primary, theme, cx))
            .into_any_element(),
    ];
    kit::sheet_frame("whats-sent", 500., theme, body, cx)
}
