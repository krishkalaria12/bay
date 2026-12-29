//! Settings › Privacy & Passwords, and the pages it opens for lists and filters, site permissions, and apps allowed to
//! open links.

use super::data::{self, Sheet, ask, blocker, fetch};
use super::kit::{self, Kind};
use super::site_icon;
use crate::controls::{
    count_on, empty_row, group, icon_row, loading_row, page_row, row, row_with, section_header,
    switch_row,
};
use crate::{Host, SettingsWindow};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::privacy::{
    self as model, AppAllowance, Blocker, CATEGORIES, SecureDns,
};
use bay_runtime::settings_panes::without_scheme;
use bay_theme::design::{Roles, space};
use bay_widgets::MenuItem;
use bay_widgets::text_input::{TextInput, TextSubmitted};
use bay_widgets::ui::{ButtonSize, Row, Select};
use gpui::{AnyElement, Context, Entity, SharedString, div, prelude::*, px};
use serde_json::{Value, json};
use std::rc::Rc;

/// A site's permissions (SiteSheet): its settings once read, and what Clear Site Data did.
pub struct SiteSheet {
    request: Rc<()>,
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

use bay_telemetry::{
    DAILY_SUMMARY, DAILY_TITLE, SHARING_SUMMARY, SHARING_TITLE as SHARING_TOGGLE, disclosure,
};
const WHATS_SENT: &str = "What’s sent";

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

/// Reads the content blocker's state, unless it's read already.
fn load_blocker(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    if view.data.blocker.want("") {
        blocker("state", json!({}), cx, |this, answer, cx| {
            let state = Blocker::parse(&answer);
            if state.as_ref().is_some_and(|s| s.unreadable) {
                bay_host::document_unreadable(BLOCKER_SETTINGS, cx);
            }
            this.data.blocker.answer("", state);
        });
    }
}

/// The content blocker's settings, in the data folder.
const BLOCKER_SETTINGS: &str = "Content Blocker/settings.json";

/// Said while changes to blocking aren't kept: the saved settings can't be read, or the last save failed.
fn unsaved_note(state: Option<&Blocker>, roles: &Roles) -> Option<AnyElement> {
    let state = state?;
    let text = if state.unreadable {
        "Bay couldn’t read your blocking settings, so it’s using the defaults. Changes you make here last until you quit."
    } else if state.unsaved {
        "Your last change to blocking couldn’t be saved. Check that your disk has free space, then try again."
    } else {
        return None;
    };
    Some(
        kit::note(text, roles.problem)
            .mt(px(space::ROW))
            .px(px(space::ROW))
            .into_any_element(),
    )
}

/// Reads the engine's Secure DNS setting, unless it's read already.
fn load_dns(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    if view.data.dns.want("") {
        let (tx, rx) = futures::channel::oneshot::channel::<Value>();
        let (mode_tx, mode_rx) = futures::channel::oneshot::channel::<Value>();
        let host = &view.host;
        host.engine_call(
            "nn_prefs_get",
            "",
            json!({ "name": "dns_over_https.mode" }),
            cx,
            move |a| {
                let _ = mode_tx.send(a);
            },
        );
        host.engine_call(
            "nn_prefs_get",
            "",
            json!({ "name": "dns_over_https.templates" }),
            cx,
            move |a| {
                let _ = tx.send(a);
            },
        );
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
}

/// Reads the sites with a permission and those with a zoom level, for the spaces shown.
fn load_sites(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let sites = data::profile_of(view, &kit::shown_space(view, "privacy.sites", cx), cx);
    let origins = "nn_site_settings_origins";
    fetch(
        view,
        |d| &mut d.origins,
        origins,
        &sites,
        json!({}),
        model::origins,
        cx,
    );
    let zoom = data::profile_of(view, &kit::shown_space(view, "privacy.zoom", cx), cx);
    // A private window's zoom levels go with it.
    if !zoom.starts_with("incognito") {
        fetch(
            view,
            |d| &mut d.zoom,
            "nn_zoom_list",
            &zoom,
            json!({}),
            model::zoom_rows,
            cx,
        );
    } else if view.data.zoom.want(&zoom) {
        view.data.zoom.answer(&zoom, Vec::new());
    }
}

/// Reads the apps that open without asking, for the space shown.
fn load_apps(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let apps = data::profile_of(view, &kit::shown_space(view, "privacy.apps", cx), cx);
    let allowances = "nn_external_apps_allowances";
    fetch(
        view,
        |d| &mut d.apps,
        allowances,
        &apps,
        json!({}),
        AppAllowance::parse_list,
        cx,
    );
}

/// Runs content blocker changes in order, stopping at one that fails, then reads the blocker again: a change that
/// failed changed nothing (or only those before it).
fn blocker_steps(steps: Vec<(&'static str, Value)>, cx: &mut Context<SettingsWindow>) {
    cx.spawn(async move |this, cx| {
        for (command, args) in steps {
            let (tx, rx) = futures::channel::oneshot::channel::<Value>();
            bay_platform::privacy::content_blocker(command, args, move |a| {
                let _ = tx.send(a);
            });
            if rx.await.map_or(true, |a| a.get("error").is_some()) {
                break;
            }
        }
        let _ = this.update(cx, |this, cx| {
            if matches!(this.data.blocker.value.as_ref(), Some(Some(s)) if s.unreadable) {
                let title = "Couldn’t save your blocking settings";
                bay_host::save_refused(BLOCKER_SETTINGS, title, cx);
            }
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
        "Turn off Ad Blocker?",
        "Bay’s Ad Blocker hides ads so pages load faster and feel cleaner.",
        "Turn Off",
    );
    view.host
        .confirm_in(options, cx, |_, cx| blocker_steps(steps, cx));
}

/// Only ordinary lists turn the ad blocker on with them.
fn toggle_list(view: &SettingsWindow, id: &str, on: bool, cx: &mut Context<SettingsWindow>) {
    let enable_blocker = matches!(view.data.blocker.value.as_ref(), Some(Some(b)) if b.enabling_list_turns_on_blocker(id));
    let mut steps = vec![("setList", json!({ "id": id, "enabled": on }))];
    if on && enable_blocker {
        steps.push(("setEnabled", json!({ "enabled": true })));
    }
    blocker_steps(steps, cx);
}

/// Settings › Privacy & Passwords: what's saved, what's blocked, what sites may do, and what Bay sends.
pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    load_blocker(view, cx);
    load_dns(view, cx);
    let state = view.data.blocker.value.clone().flatten();
    let mut saved = vec![
        page_row(
            roles,
            "passwords",
            Some("Your saved logins, and which password manager fills them in."),
            None,
            cx,
        ),
        page_row(
            roles,
            "autofill",
            Some("What Bay fills in forms and at checkout."),
            None,
            cx,
        ),
    ];
    saved.extend(super::engines::passkeys(view, roles, cx));
    let mut blocking: Vec<AnyElement> = CATEGORIES
        .iter()
        .filter_map(|c| {
            let setting = c.toggle?;
            let on = state.as_ref().is_some_and(|s| s.category_on(c.id));
            let id = c.id;
            Some(switch_row(
                roles,
                SharedString::from(format!("block-{id}")),
                setting,
                None,
                on,
                state.is_some(),
                cx.listener(move |this, _, _, cx| toggle_category(this, id, !on, cx)),
            ))
        })
        .collect();
    let phishing = state.as_ref().and_then(|s| {
        s.lists_in("security")
            .find(|l| l.id == "curben-phishing")
            .map(|l| s.list_on(l))
    });
    blocking.push(switch_row(
        roles,
        "block-phishing",
        Setting::BlockPhishing,
        Some("Bay checks addresses on this device even when ad blocking is off or paused."),
        phishing.unwrap_or(false),
        phishing.is_some(),
        cx.listener(move |this, _, _, cx| {
            toggle_list(this, "curben-phishing", phishing == Some(false), cx)
        }),
    ));
    blocking.push(page_row(
        roles,
        "filters",
        Some("Cookie banners, annoyances and scams, your own rules, and sites left alone."),
        state
            .as_ref()
            .map(|s| count_on(s.lists.iter().map(|list| s.list_on(list)))),
        cx,
    ));
    let mut sites = vec![
        page_row(
            roles,
            "sitePermissions",
            Some("Camera, location, pop-ups and zoom levels, site by site."),
            None,
            cx,
        ),
        page_row(
            roles,
            "appLinks",
            Some("Sites that open another app without asking first."),
            None,
            cx,
        ),
    ];
    sites.extend(secure_dns(view, roles, cx));
    sites.extend(super::engines::fraud_warnings(view, roles, cx));
    let mut out = vec![
        section_header(roles, "Passwords and autofill", None),
        group(roles, saved),
        section_header(
            roles,
            "Blocking",
            Some(if cfg!(target_os = "macos") {
                "Built on EasyList and EasyPrivacy. Blocking happens on this Mac."
            } else {
                "Built on EasyList and EasyPrivacy. Blocking happens on this device."
            }),
        ),
        group(roles, blocking),
    ];
    out.extend(unsaved_note(state.as_ref(), roles));
    out.push(section_header(roles, "Sites", None));
    out.push(group(roles, sites));
    out.extend(diagnostics(&view.host, roles, cx));
    out
}

/// Privacy & Passwords › Lists and filters: the person's own, the sites blocking leaves alone, and the built-in lists.
pub(super) fn filters(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    load_blocker(view, cx);
    let state = view.data.blocker.value.clone().flatten();
    let mut out = own_filters(view, state.as_ref(), roles, cx);
    out.extend(unsaved_note(state.as_ref(), roles));
    let Some(state) = state else {
        return out;
    };
    out.extend(host_section(
        view,
        roles,
        "Sites without ad blocking",
        "Pauses include subdomains. Selected phishing and malware lists still apply.",
        &state.allowed_hosts,
        "setAllowed",
        cx,
    ));
    out.extend(host_section(
        view,
        roles,
        "Blocked sites you allowed",
        "You chose to visit these despite a warning. Bay still checks requests from these pages.",
        &state.allowed_pages,
        "setPageAllowed",
        cx,
    ));
    out.extend(built_in_lists(&state, roles, cx));
    let about = format!("{} {}", state.rules_loaded(), state.footnote());
    out.push(
        kit::note(about.trim_end(), roles.text_second)
            .mt(px(space::ROW))
            .px(px(space::ROW))
            .into_any_element(),
    );
    out
}

/// A list's line: how many filters it has, once they're loaded, and whether it's one of Bay's own picks.
fn list_detail(list: &model::FilterList) -> Option<SharedString> {
    if list.filters > 0 {
        return Some(model::list_description(list).into());
    }
    list.default_on.then(|| "On by default".into())
}

/// Every built-in list, each with its checkbox, a group for each kind under its name.
fn built_in_lists(
    state: &Blocker,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let mut out = vec![section_header(
        roles,
        Setting::ContentBlockerFilters,
        Some("The ones on by default suit most people. Turning on more can break sites."),
    )];
    for category in &CATEGORIES {
        let rows: Vec<AnyElement> = state
            .lists_in(category.id)
            .map(|list| {
                let (id, on) = (list.id.clone(), list.enabled);
                Row::new(list.title.clone(), roles)
                    .when_some(list_detail(list), Row::detail)
                    .check(on)
                    .on_click(
                        SharedString::from(format!("list-{id}")),
                        cx.listener(move |this, _, _, cx| toggle_list(this, &id, !on, cx)),
                    )
                    .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        // The heading above has its own room under it.
        let room = if out.len() == 1 {
            space::SMALL
        } else {
            space::GROUP
        };
        out.push(
            kit::note(category.section, roles.text_second)
                .mt(px(room))
                .mb(px(space::TIGHT))
                .px(px(space::ROW))
                .into_any_element(),
        );
        out.push(group(roles, rows));
    }
    out
}

/// Your lists and filters (OwnFilters).
fn own_filters(
    view: &SettingsWindow,
    state: Option<&Blocker>,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let ready = state.is_some();
    let add = kit::button("add-list", "Add List…", kit::Kind::Normal, ready, roles)
        .icon("plus")
        .on_click(cx.listener(|this, _, window, cx| {
            let url = kit::text_field("https://example.com/filters.txt", "", cx);
            let title = kit::text_field("My list", "", cx);
            gpui::Focusable::focus_handle(url.read(cx), cx).focus(window, cx);
            this.data.sheet = Some(Sheet::AddList(AddListSheet {
                url,
                title,
                error: None,
                adding: false,
            }));
            cx.notify();
        }))
        .into_any_element();
    let mut rows: Vec<AnyElement> = Vec::new();
    for l in state.into_iter().flat_map(|s| s.own_lists()) {
        let (id, on, url) = (l.id.clone(), l.enabled, l.url.clone().unwrap_or_default());
        let remove = {
            let id = id.clone();
            kit::remove_button(
                format!("own-remove-{id}"),
                &format!("Remove {}", l.title),
                roles,
                cx.listener(move |_, _, _, cx| {
                    // The row under it would turn the list on or off.
                    cx.stop_propagation();
                    blocker_steps(vec![("removeList", json!({ "id": id }))], cx)
                }),
            )
        };
        rows.push(
            Row::new(l.title.clone(), roles)
                .icon(site_icon(&view.host, &url, roles, cx))
                .detail(SharedString::from(if l.filters > 0 {
                    format!(
                        "{} · {}",
                        without_scheme(&url),
                        model::filters_text(l.filters)
                    )
                } else {
                    without_scheme(&url).to_owned()
                }))
                .control(remove)
                .check(on)
                .on_click(
                    SharedString::from(format!("own-{id}")),
                    cx.listener(move |this, _, _, cx| toggle_list(this, &id, !on, cx)),
                )
                .into_any_element(),
        );
    }
    let edit = kit::action(
        "my-filters",
        "Edit…",
        Kind::Normal,
        ready,
        roles,
        cx.listener(|this, _, window, cx| open_my_filters(this, window, cx)),
    );
    rows.push(row(
        roles,
        Setting::MyFilters,
        Some(&if view.data.blocker.value.is_none() {
            "Loading…".to_owned()
        } else {
            model::my_filters_description(state.and_then(Blocker::my_filters))
        }),
        Some(edit),
    ));
    vec![
        kit::header(
            roles,
            Setting::OwnFilterLists,
            Some("Lists you add update with the built-in ones."),
            Some(add),
        ),
        group(roles, rows),
    ]
}

/// Sites the blocker leaves alone, each with Block Again.
fn host_section(
    view: &SettingsWindow,
    roles: &Roles,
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
            let again = kit::action(
                SharedString::from(format!("{command}-{host}")),
                "Block Again",
                Kind::Normal,
                true,
                roles,
                cx.listener(move |_, _, _, cx| {
                    let args = json!({ "host": h, "allowed": false, "remember": false });
                    blocker_steps(vec![(command, args)], cx)
                }),
            );
            icon_row(
                roles,
                site_icon(&view.host, &format!("https://{host}"), roles, cx),
                host,
                None,
                Some(again),
            )
        })
        .collect();
    vec![
        section_header(roles, title, Some(description)),
        group(roles, rows),
    ]
}

fn apply_dns(view: &SettingsWindow, mode: &str, templates: &str, cx: &mut Context<SettingsWindow>) {
    let secure = mode == "secure";
    let mode = mode.to_owned();
    let set_mode = move |view: &SettingsWindow, cx: &mut Context<SettingsWindow>| {
        ask(
            view,
            "nn_prefs_set",
            "",
            json!({ "name": "dns_over_https.mode", "value": mode }),
            cx,
            |this, _, _| this.data.dns.reset(),
        );
    };
    if !secure {
        return set_mode(view, cx);
    }
    ask(
        view,
        "nn_prefs_set",
        "",
        json!({ "name": "dns_over_https.templates", "value": templates }),
        cx,
        move |this, _, cx| set_mode(this, cx),
    );
}

/// The Secure DNS row (SecureDnsSection): hidden until Chrome's setting is read.
fn secure_dns(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let dns = view.data.dns.value.clone().flatten()?;
    let choice = dns.choice();
    let options = model::dns_options();
    let shown = options
        .iter()
        .find(|(v, _, _)| *v == choice)
        .map_or("", |(_, t, _)| *t);
    let this = cx.entity().downgrade();
    let current = dns.templates.clone();
    // Its choices open a sheet in this window, so it can't be a plain pop_up_control.
    let control = Select::new("secure-dns", Setting::SecureDns.title(), shown, roles)
        .size(ButtonSize::Small)
        .choices(options.iter().map(|(_, title, _)| (*title).into()))
        .disabled(dns.managed)
        .on_click(move |_, window, cx| {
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
            bay_platform::menus::show(window, items, cx, move |answer, cx| {
                let Ok(selection) = answer else { return };
                let _ = origin.update(cx, |_, window, cx| {
                    let Some(next) = selection
                        .filter(|c| *c != choice || matches!(c.as_str(), "nextdns" | "custom"))
                    else {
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
    Some(row(
        roles,
        Setting::SecureDns,
        Some(&dns.description()),
        Some(control.into_any_element()),
    ))
}

/// Privacy & Passwords › Site permissions: the sites with a setting, each opening its sheet, and the zoom levels.
pub(super) fn sites(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    load_sites(view, cx);
    let picker = kit::space_picker(view, "privacy.sites", roles, cx);
    let profile = data::profile_of(view, &kit::shown_space(view, "privacy.sites", cx), cx);
    let rows: Vec<AnyElement> = match view.data.origins.value.clone() {
        None => vec![loading_row(roles)],
        Some(list) if list.is_empty() => vec![empty_row(
            roles,
            "No sites yet",
            Some("A site is listed here once you allow or block something for it."),
        )],
        Some(list) => list
            .iter()
            .map(|origin| {
                let (o, p) = (origin.clone(), profile.clone());
                let icon = site_icon(&view.host, origin, roles, cx);
                row_with(roles, without_scheme(origin), |row| {
                    row.icon(icon).opens().on_click(
                        SharedString::from(format!("site-{origin}")),
                        cx.listener(move |this, _, _, cx| open_site(this, &p, &o, cx)),
                    )
                })
            })
            .collect(),
    };
    let mut out = vec![
        kit::header(
            roles,
            "Sites you allowed or blocked something for",
            Some("Pop-ups, camera, location and other permissions."),
            picker,
        ),
        group(roles, rows),
    ];
    out.extend(zoom_levels(view, roles, cx));
    out
}

fn open_site(
    view: &mut SettingsWindow,
    profile: &str,
    origin: &str,
    cx: &mut Context<SettingsWindow>,
) {
    view.data.sheet = Some(Sheet::Site(SiteSheet {
        request: Rc::new(()),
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
    let (profile, origin, request) = (
        site.profile.clone(),
        site.origin.clone(),
        site.request.clone(),
    );
    ask(
        view,
        "nn_site_settings_get",
        &profile,
        json!({ "origin": origin }),
        cx,
        move |this, a, _| {
            if let Some(Sheet::Site(site)) = this.data.sheet.as_mut()
                && Rc::ptr_eq(&site.request, &request)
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

/// Privacy & Passwords › Apps allowed to open links (AppLinks).
pub(super) fn app_links(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    load_apps(view, cx);
    let picker = kit::space_picker(view, "privacy.apps", roles, cx);
    let profile = data::profile_of(view, &kit::shown_space(view, "privacy.apps", cx), cx);
    let rows: Vec<AnyElement> = match view.data.apps.value.clone() {
        None => vec![loading_row(roles)],
        Some(list) if list.is_empty() => vec![empty_row(
            roles,
            "No apps yet",
            Some("Check “Always allow” when a site opens an app, and it’s listed here."),
        )],
        Some(list) => list
            .iter()
            .map(|a| {
                let icon = a
                    .icon
                    .as_deref()
                    .and_then(|i| kit::data_image(&mut view.data.images, i))
                    .map(|img| gpui::img(img).size(px(20.)).into_any_element())
                    .unwrap_or_else(|| site_icon(&view.host, &a.origin, roles, cx));
                let (p, origin, scheme) = (profile.clone(), a.origin.clone(), a.scheme.clone());
                let remove = kit::remove_button(
                    format!("app-{}|{}", a.origin, a.scheme),
                    &format!("Remove {}", a.title()),
                    roles,
                    cx.listener(move |this, _, _, cx| {
                        let args = json!({ "origin": origin, "scheme": scheme });
                        ask(
                            this,
                            "nn_external_apps_remove",
                            &p,
                            args,
                            cx,
                            |this, _, _| this.data.apps.reset(),
                        );
                    }),
                );
                icon_row(roles, icon, a.title(), Some(&a.description()), Some(remove))
            })
            .collect(),
    };
    vec![
        kit::header(
            roles,
            "Always allowed",
            Some("These sites open another app without asking first."),
            picker,
        ),
        group(roles, rows),
    ]
}

/// Zoom levels (ZoomLevels).
fn zoom_levels(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let picker = kit::space_picker(view, "privacy.zoom", roles, cx);
    let profile = data::profile_of(view, &kit::shown_space(view, "privacy.zoom", cx), cx);
    let rows: Vec<AnyElement> = match view.data.zoom.value.clone() {
        None => vec![loading_row(roles)],
        Some(levels) if levels.is_empty() => vec![empty_row(
            roles,
            "No zoom levels yet",
            Some("Zoom in or out on a site, and it’s listed here."),
        )],
        Some(levels) => levels
            .iter()
            .map(|(host, percent)| {
                let (p, h) = (profile.clone(), host.clone());
                let reset = kit::action(
                    SharedString::from(format!("zoom-{host}")),
                    "Reset",
                    Kind::Normal,
                    true,
                    roles,
                    cx.listener(move |this, _, _, cx| {
                        let args = json!({ "host": h.to_lowercase(), "level": 0 });
                        ask(this, "nn_zoom_set", &p, args, cx, |this, _, _| {
                            this.data.zoom.reset()
                        });
                    }),
                );
                icon_row(
                    roles,
                    site_icon(&view.host, &format!("https://{host}"), roles, cx),
                    host,
                    Some(percent),
                    Some(reset),
                )
            })
            .collect(),
    };
    vec![
        kit::header(roles, Setting::ZoomLevels, None, picker),
        group(roles, rows),
    ]
}

/// Crash reports and usage (ShareDiagnosticsSection): consent is local and opt-out stops delivery immediately.
fn diagnostics(host: &Host, roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let mut sections = vec![
        section_header(roles, Setting::Diagnostics, None),
        group(
            roles,
            vec![
                switch_row(
                    roles,
                    "share-diagnostics",
                    SHARING_TOGGLE,
                    Some(SHARING_SUMMARY),
                    host.sharing(),
                    true,
                    {
                        let host = host.clone();
                        move |_, _, cx| host.set_sharing(!host.sharing(), "settings", cx)
                    },
                ),
                switch_row(
                    roles,
                    "daily-count",
                    DAILY_TITLE,
                    Some(DAILY_SUMMARY),
                    host.daily_count(),
                    true,
                    {
                        let host = host.clone();
                        move |_, _, cx| host.set_daily_count(!host.daily_count(), cx)
                    },
                ),
                row_with(roles, "What’s sent and kept", |row| {
                    row.detail("What Bay collects, when it leaves this device, and for how long.")
                        .opens()
                        .on_click(
                            "whats-sent",
                            cx.listener(|this, _, _, cx| {
                                this.data.sheet = Some(Sheet::WhatsSent);
                                cx.notify();
                            }),
                        )
                }),
                row(
                    roles,
                    "View my data",
                    Some("Save a ZIP of the local copy in Downloads."),
                    Some(kit::action(
                        "export-diagnostics",
                        "Save ZIP",
                        Kind::Normal,
                        true,
                        roles,
                        cx.listener(|this, _, _, cx| this.host.export_diagnostics(cx)),
                    )),
                ),
                if let Some(id) = host.diagnostic_id() {
                    icon_row(roles, kit::diagnostic_avatar(&id), disclosure::name(&id), Some("Your anonymous ID. This name and picture stand for it."), Some(kit::action(
                        "reset-diagnostic-id", "Reset ID", Kind::Normal, true, roles,
                        cx.listener(|this, _, _, cx| {
                            let prompt = ConfirmOptions::new("Reset your anonymous ID?", "This deletes the local copy and pending events, and starts a new session. It does not delete previous reports from the server.", "Reset ID");
                            this.host.confirm_in(prompt, cx, |this,cx| { this.host.reset_diagnostic_id(cx); cx.notify(); });
                        }),
                    )))
                } else {
                    row(
                        roles,
                        "Anonymous ID",
                        Some("No ID has been created on this device."),
                        None,
                    )
                },
            ],
        ),
    ];
    if let Some(error) = host.sharing_error() {
        sections.push(
            kit::note(&error, roles.problem)
                .mt(px(space::SMALL))
                .px(px(space::ROW))
                .into_any_element(),
        );
    }
    sections
}

// MARK: Sheets

pub(super) fn sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    Some(match view.data.sheet.as_ref()? {
        Sheet::Site(site) => site_sheet(site, &view.host, roles, cx),
        Sheet::AddList(sheet) => add_list_sheet(sheet, roles, cx),
        Sheet::MyFilters(sheet) => my_filters_sheet(sheet, roles, cx),
        Sheet::DnsTemplate(sheet) => dns_sheet(sheet, roles, cx),
        Sheet::WhatsSent => whats_sent_sheet(roles, cx),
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
    let entry = kit::text_field(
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
    let input = kit::text_field("||ads.example.com^", "", cx);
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
                    .unwrap_or("The filters couldn’t be read. Close this sheet and try again.")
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
        move |view, answer, cx| {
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
                    sheet.saving = false;
                    if input.read(cx).text() == text {
                        view.data.sheet = None;
                    }
                    view.data.blocker.reset();
                }
            }
        },
    );
    cx.notify();
}

/// Import…: a text file's rules after those in the field.
fn import_my_filters(view: &SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_ref() else {
        return;
    };
    let requested = sheet.input.clone();
    let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |this, cx| {
        let imported = match chosen.await {
            Ok(Ok(Some(paths))) => paths.first().and_then(|p| std::fs::read_to_string(p).ok()),
            Ok(Ok(None)) => return,
            _ => None,
        };
        let _ = this.update(cx, |view, cx| {
            if let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_mut()
                && sheet.input == requested
            {
                let Some(imported) = imported else {
                    sheet.status = Some("Couldn’t import filters.".into());
                    return cx.notify();
                };
                sheet.status = None;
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
    let requested = sheet.input.clone();
    let text = sheet.input.read(cx).text().to_owned();
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&home, Some("Bay filters.txt"));
    cx.spawn(async move |this, cx| {
        let saved = match chosen.await {
            Ok(Ok(Some(path))) => std::fs::write(path, text).is_ok(),
            Ok(Ok(None)) => return,
            _ => false,
        };
        let _ = this.update(cx, |view, cx| {
            if let Some(Sheet::MyFilters(sheet)) = view.data.sheet.as_mut()
                && sheet.input == requested
            {
                sheet.status = Some(
                    if saved {
                        "Exported."
                    } else {
                        "Couldn’t export filters."
                    }
                    .to_owned(),
                );
                cx.notify();
            }
        });
    })
    .detach();
}

/// My Filters (MyFiltersSheet): the rules in a monospaced multi-line field, with Import…, Export… and Save.
fn my_filters_sheet(
    sheet: &MyFiltersSheet,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let (input, loaded, saving) = (sheet.input.clone(), sheet.loaded, sheet.saving);
    let status = sheet.status.clone().unwrap_or_default();
    let has_text = !input.read(cx).text().is_empty();
    let body = vec![
        kit::sheet_title("My Filters"),
        kit::note(MY_FILTERS_HELP, roles.text_second)
            .mt(px(space::TIGHT))
            .into_any_element(),
        kit::text_area(&input, 260., false, roles)
            .mt(px(space::ROW))
            .font_family(bay_widgets::tokens::mono_font())
            .into_any_element(),
        kit::noted_buttons(
            vec![
                kit::sheet_action(
                    "my-filters-import",
                    "Import…",
                    Kind::Normal,
                    loaded,
                    roles,
                    cx.listener(|view, _, _, cx| import_my_filters(view, cx)),
                ),
                kit::sheet_action(
                    "my-filters-export",
                    "Export…",
                    Kind::Normal,
                    has_text,
                    roles,
                    cx.listener(|view, _, _, cx| export_my_filters(view, cx)),
                ),
            ],
            kit::note(&status, roles.text_second),
            vec![
                kit::close_button("my-filters-cancel", "Cancel", Kind::Normal, roles, cx),
                kit::sheet_action(
                    "my-filters-save",
                    if saving { "Saving…" } else { "Save" },
                    Kind::Main,
                    loaded && !saving,
                    roles,
                    cx.listener(|view, _, _, cx| save_my_filters(view, cx)),
                ),
            ],
        ),
    ];
    kit::sheet_frame("my-filters", 560., roles, body, cx)
}

const MY_FILTERS_HELP: &str = "One rule a line, in adblock syntax: ||ads.example.com^ blocks a host, example.com##.banner hides an element, @@||example.com^ allows one.";

fn site_sheet(
    site: &SiteSheet,
    host: &Host,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let request = site.request.clone();
    let (profile, origin, status) = (
        site.profile.clone(),
        site.origin.clone(),
        site.status.clone(),
    );
    let rows: Vec<AnyElement> = match site.rows.clone() {
        None => vec![loading_row(roles)],
        Some(rows) => rows
            .into_iter()
            .map(|r| {
                let (p, o) = (profile.clone(), origin.clone());
                let kind = r.kind;
                let options = model::SITE_VALUES
                    .iter()
                    .map(|(v, t)| kit::Choice::Option((*v).to_owned(), (*t).to_owned()))
                    .collect();
                let this = cx.entity().downgrade();
                let control = kit::pop_up_control(
                    SharedString::from(format!("site-setting-{kind}")),
                    r.title,
                    options,
                    &r.chosen,
                    roles,
                    move |value, cx| {
                        let args = json!({ "origin": o, "type": kind, "value": value });
                        let p = p.clone();
                        let _ = this.update(cx, |this, cx| {
                            ask(this, "nn_site_settings_set", &p, args, cx, |this, _, cx| {
                                site_changed(this, cx)
                            });
                        });
                    },
                )
                .into_any_element();
                row(roles, r.title, r.description.as_deref(), Some(control))
            })
            .collect(),
    };
    let reset = {
        let (p, o) = (profile.clone(), origin.clone());
        kit::sheet_action(
            "site-reset",
            "Reset Permissions",
            Kind::Normal,
            true,
            roles,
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
        kit::sheet_action(
            "site-clear",
            "Clear Site Data",
            Kind::Normal,
            true,
            roles,
            cx.listener(move |this, _, _, cx| {
                let request = request.clone();
                ask(
                    this,
                    "nn_site_data_clear",
                    &p,
                    json!({ "origin": o }),
                    cx,
                    move |this, a, _| {
                        if let Some(Sheet::Site(site)) = this.data.sheet.as_mut()
                            && Rc::ptr_eq(&site.request, &request)
                        {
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
            .gap(px(space::ITEM))
            .child(site_icon(host, &origin, roles, cx))
            .child(
                div()
                    .flex_1()
                    .child(kit::sheet_title(without_scheme(&origin))),
            )
            .into_any_element(),
        kit::scrolling("site-scroll", vec![group(roles, rows)]),
        kit::noted_buttons(
            vec![reset, clear],
            kit::note(&status, roles.text_second),
            vec![kit::close_button(
                "site-done",
                "Done",
                Kind::Main,
                roles,
                cx,
            )],
        ),
    ];
    kit::sheet_frame("site", 460., roles, body, cx)
}

pub(super) fn add_list(this: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(Sheet::AddList(sheet)) = this.data.sheet.as_mut() else {
        return;
    };
    if sheet.adding {
        return;
    }
    let requested = sheet.url.clone();
    let url = sheet.url.read(cx).text().trim().to_owned();
    if !model::valid_list_url(&url) {
        sheet.error = Some("Enter the list’s address, starting with https://.".to_owned());
        return cx.notify();
    }
    let title = sheet.title.read(cx).text().trim().to_owned();
    sheet.adding = true;
    sheet.error = None;
    blocker(
        "addList",
        json!({ "url": url, "title": title }),
        cx,
        move |this, a, _| {
            this.data.blocker.reset();
            let Some(Sheet::AddList(sheet)) = this.data.sheet.as_mut() else {
                return;
            };
            if sheet.url != requested {
                return;
            }
            match a.get("error").and_then(Value::as_str) {
                Some(error) => {
                    sheet.adding = false;
                    sheet.error = Some(if error.is_empty() {
                        "Couldn’t add the list.".to_owned()
                    } else {
                        error.to_owned()
                    });
                }
                None => this.data.sheet = None,
            }
        },
    );
    cx.notify();
}

fn add_list_sheet(
    sheet: &AddListSheet,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let (line, color) = match &sheet.error {
        Some(e) => (e.as_str(), roles.problem),
        None => (
            "Lists in adblock (uBlock Origin, AdGuard) syntax. Only add lists you trust: a list decides what pages can load.",
            roles.text_second,
        ),
    };
    let adding = sheet.adding;
    let body = vec![
        kit::sheet_title("Add filter list"),
        kit::labelled_field(roles, "Address", &sheet.url),
        kit::labelled_field(roles, "Name (optional)", &sheet.title),
        kit::note(line, color)
            .mt(px(space::ITEM))
            .into_any_element(),
        kit::buttons(
            Vec::new(),
            vec![
                kit::close_button("add-list-cancel", "Cancel", Kind::Normal, roles, cx),
                kit::sheet_action(
                    "add-list-add",
                    if adding { "Adding…" } else { "Add" },
                    Kind::Main,
                    !adding,
                    roles,
                    cx.listener(|this, _, _, cx| add_list(this, cx)),
                ),
            ],
        ),
    ];
    kit::sheet_frame("add-list", 460., roles, body, cx)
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

fn dns_sheet(sheet: &DnsSheet, roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let body = vec![
        kit::sheet_title(if sheet.nextdns {
            "NextDNS"
        } else {
            "Custom DNS provider"
        }),
        kit::labelled_field(
            roles,
            if sheet.nextdns {
                "Configuration ID (from my.nextdns.io)"
            } else {
                "DNS-over-HTTPS address"
            },
            &sheet.entry,
        ),
        div()
            .when_some(sheet.error.clone(), |d, e| {
                d.child(kit::note(&e, roles.problem).mt(px(space::ITEM)))
            })
            .into_any_element(),
        kit::buttons(
            Vec::new(),
            vec![
                kit::close_button("dns-cancel", "Cancel", Kind::Normal, roles, cx),
                kit::sheet_action(
                    "dns-use",
                    "Use",
                    Kind::Main,
                    true,
                    roles,
                    cx.listener(|this, _, _, cx| use_dns(this, cx)),
                ),
            ],
        ),
    ];
    kit::sheet_frame("dns", 440., roles, body, cx)
}

fn whats_sent_sheet(roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let sections: Vec<AnyElement> = disclosure::groups()
        .iter()
        .flat_map(
            |disclosure::Group {
                 title,
                 lines: items,
             }| {
                [
                    section_header(roles, *title, None),
                    group(
                        roles,
                        items
                            .iter()
                            .map(|item| {
                                kit::rich_row(roles, kit::note(item, roles.text), None, Vec::new())
                            })
                            .collect(),
                    ),
                ]
            },
        )
        .collect();
    let body = vec![
        kit::sheet_title(WHATS_SENT),
        kit::note("Bay sends diagnostics to baybrowser.in while sharing is on, and one count a day while the daily count is on. With both off, it sends no usage data. Sending a problem report is always your choice.", roles.text_second)
        .mt(px(space::TIGHT))
        .into_any_element(),
        kit::scrolling("whats-sent-scroll", sections),
        kit::noted_buttons(
            Vec::new(),
            kit::note("Bay keeps events for 14 days, crashes, freezes and errors for 90 days, and report attachments for 180 days. Daily totals and reports are kept indefinitely. Turning either switch off clears what it hasn’t sent yet.", roles.text_second),
            vec![kit::close_button("whats-sent-done", "Done", Kind::Main, roles, cx)],
        ),
    ];
    kit::sheet_frame("whats-sent", 500., roles, body, cx)
}
