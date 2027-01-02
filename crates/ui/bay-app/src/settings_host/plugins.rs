//! Settings › Plugins (components/settings/panes/Plugins.tsx): the plugins in Bay's plugins folder, each on or off, its
//! details and settings, Add Plugin…, and the folders there Bay can't run. The plugin service owns their state.

use super::mods;
use crate::settings::SettingsWindow;
use crate::settings::controls::{
    Choice, centered, empty_row, field_box, first, group, icon_row, loading_row, next_group, row,
    section_header, switch_row,
};
use crate::settings::kit::{self, rich_row};
use bay_platform::files::FileAction;
use bay_platform::files::file_action;
use bay_plugins::manifest::{Setting, SettingKind};
use bay_plugins_ui::{self as plugins, Entry, recovery};
use bay_runtime::plugin_host::status_text;
use bay_runtime::plugin_resources::inspector;
use bay_runtime::plugins_pane::summary;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{self, Switch, ink};
use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What Plugins keeps while Settings is open: the details sheet.
#[derive(Default)]
pub struct PluginsPane {
    pub sheet: Option<PluginSheet>,
    pub filter: mods::Filter,
}

/// A plugin's details while they show: its text and secret settings' fields, by key.
pub struct PluginSheet {
    id: String,
    fields: BTreeMap<String, Entity<TextInput>>,
    secret_status: BTreeMap<String, &'static str>,
    _blurs: Vec<Subscription>,
    // Dropping the sheet cancels the diagnostics refresh task.
    _refresh: Option<gpui::Task<()>>,
}

pub(super) fn open_sheet(
    view: &mut SettingsWindow,
    entry: &Entry,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) {
    let id = entry.manifest.id.clone();
    let mut fields = BTreeMap::new();
    let mut blurs = Vec::new();
    for setting in &entry.manifest.settings {
        match &setting.kind {
            SettingKind::Text { .. } => {
                let value = plugins::setting(&id, setting);
                let field = kit::text_field("", value.as_str().unwrap_or_default(), cx);
                let focus = gpui::Focusable::focus_handle(&field, cx);
                blurs.push(cx.on_blur(&focus, window, |view, _, cx| save_texts(view, cx)));
                fields.insert(setting.key.clone(), field);
            }
            SettingKind::Secret { .. } => {
                let field = kit::text_field("", "", cx);
                field.update(cx, |field, cx| field.set_masked(true, cx));
                fields.insert(setting.key.clone(), field);
            }
            _ => {}
        }
    }
    let is_mod = entry.manifest.is_mod();
    let refresh_id = id.clone();
    let _refresh = (!is_mod).then(|| {
        let mut last_diagnostics = recovery::diagnostics(&refresh_id);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep_going = this.update_in(cx, |view, window, cx| {
                    let showing = view.nav.pane == "plugins"
                        && view
                            .slot_ref::<PluginsPane>()
                            .and_then(|pane| pane.sheet.as_ref())
                            .is_some_and(|sheet| sheet.id == refresh_id);
                    if !showing {
                        return false;
                    }
                    if !window.is_window_active() {
                        return true;
                    }
                    let next = recovery::diagnostics(&refresh_id);
                    if next != last_diagnostics {
                        last_diagnostics = next;
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
    });
    view.slot::<PluginsPane>().sheet = Some(PluginSheet {
        id,
        fields,
        secret_status: Default::default(),
        _blurs: blurs,
        _refresh,
    });
    cx.notify();
}

pub(super) fn close_sheet(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    save_texts(view, cx);
    view.slot::<PluginsPane>().sheet = None;
    cx.notify();
}

fn set(id: &str, key: &str, value: Value, cx: &mut gpui::App) {
    if let Err(error) = plugins::set_setting(id, key, value, cx) {
        eprintln!("bay: plugin {id}'s {key} wasn't saved: {error}");
    }
}

/// Saves the text settings whose fields say something else than what's saved.
fn save_texts(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(sheet) = &view.slot::<PluginsPane>().sheet else {
        return;
    };
    let Some(entry) = plugins::entries()
        .into_iter()
        .find(|e| e.manifest.id == sheet.id)
    else {
        return;
    };
    let changed: Vec<(String, String)> = entry
        .manifest
        .settings
        .iter()
        .filter(|s| matches!(s.kind, SettingKind::Text { .. }))
        .filter_map(|s| {
            let text = sheet.fields.get(&s.key)?.read(cx).text().to_owned();
            (plugins::setting(&sheet.id, s).as_str() != Some(text.as_str()))
                .then(|| (s.key.clone(), text))
        })
        .collect();
    for (key, text) in changed {
        set(&entry.manifest.id, &key, json!(text), cx);
    }
}

/// Keeps what a secret setting's field has in the Keychain, and empties the field.
fn save_secret(view: &mut SettingsWindow, key: &str, cx: &mut Context<SettingsWindow>) {
    let Some((id, field)) = view
        .slot::<PluginsPane>()
        .sheet
        .as_ref()
        .and_then(|s| Some((s.id.clone(), s.fields.get(key)?.clone())))
    else {
        return;
    };
    let secret = field.read(cx).text().to_owned();
    if secret.is_empty() {
        return;
    }
    let Some(sheet) = view.slot::<PluginsPane>().sheet.as_mut() else {
        return;
    };
    if sheet.secret_status.get(key) == Some(&"Saving…") {
        return;
    }
    sheet.secret_status.insert(key.to_owned(), "Saving…");
    let answer = plugins::set_secret(&id, key, Some(&secret), cx);
    let key = key.to_owned();
    let secret = zeroize::Zeroizing::new(secret);
    cx.spawn(async move |this, cx| {
        let saved = match answer {
            Ok(reply) => reply.await == Ok(true),
            Err(_) => false,
        };
        let _ = this.update(cx, |view, cx| {
            let Some(sheet) = view.slot::<PluginsPane>().sheet.as_mut() else {
                return;
            };
            if sheet.fields.get(&key) != Some(&field) {
                return;
            }
            if saved {
                sheet.secret_status.remove(&key);
                if field.read(cx).text() == secret.as_str() {
                    field.update(cx, |f, cx| f.set_text("", cx));
                }
            } else {
                sheet
                    .secret_status
                    .insert(key, "Couldn’t save this secret.");
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn plugin_row(entry: &Entry, roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let manifest = &entry.manifest;
    let id = manifest.id.clone();
    let on = entry.enabled;
    let details = kit::button(
        SharedString::from(format!("plugin-details-{id}")),
        "Details…",
        kit::Kind::Normal,
        true,
        roles,
    )
    .on_click(cx.listener({
        let entry = entry.clone();
        move |this, _, window, cx| open_sheet(this, &entry, window, cx)
    }))
    .into_any_element();
    let switch = Switch::new(
        SharedString::from(format!("plugin-on-{id}")),
        manifest.name.clone(),
        on,
        roles,
    )
    .on_click(move |_, _, cx| plugins::set_enabled(&id, !on, cx))
    .into_any_element();
    let icon = centered()
        .size(px(20.))
        .child(
            Icon::new("puzzlepiece.extension")
                .size(14.)
                .color(ink(roles.text_second)),
        )
        .into_any_element();
    icon_row(
        roles,
        icon,
        format!("{} {}", manifest.name, manifest.version),
        Some(&status_text(
            on,
            entry.status,
            entry
                .error
                .as_deref()
                .map(|e| inspector::status(manifest, e))
                .as_deref(),
            &manifest.description,
        )),
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(details)
                .child(switch)
                .into_any_element(),
        ),
    )
}

/// A setting's field in its row: ↩ saves it.
fn setting_field(
    field: &Entity<TextInput>,
    width: f32,
    roles: &Roles,
    save: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div()
        .w(px(width))
        .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "enter" {
                cx.stop_propagation();
                save(view, cx);
            }
        }))
        .child(field_box(roles, field, None))
        .into_any_element()
}

/// A setting in a plugin's details (SettingRow): a switch, a pop-up, a text field, or a secret with Forget and Save.
fn setting_row(
    id: &str,
    setting: &Setting,
    field: Option<&Entity<TextInput>>,
    status: Option<&str>,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let about = setting.description.as_deref();
    let value = plugins::setting(id, setting);
    let (pid, key) = (id.to_owned(), setting.key.clone());
    let control = match (&setting.kind, field) {
        (SettingKind::Toggle { .. }, _) => {
            let on = value == Value::Bool(true);
            Switch::new(
                SharedString::from(format!("plugin-setting-{id}-{key}")),
                setting.title.clone(),
                on,
                roles,
            )
            .about(about.map(|hint| SharedString::from(hint.to_owned())))
            .on_click(move |_, _, cx| set(&pid, &key, json!(!on), cx))
            .into_any_element()
        }
        (SettingKind::Choice { options, .. }, _) => kit::pop_up_control(
            format!("plugin-choice-{id}-{key}"),
            setting.title.clone(),
            options
                .iter()
                .map(|o| Choice::Option(o.value.clone(), o.title.clone()))
                .collect(),
            value.as_str().unwrap_or_default(),
            roles,
            move |v, cx| set(&pid, &key, json!(v), cx),
        )
        .into_any_element(),
        (SettingKind::Secret { .. }, Some(field)) => {
            let kept = plugins::secret_set(id, &key);
            let empty = field.read(cx).text().is_empty();
            let placeholder = if kept {
                "••••••••"
            } else {
                "Paste it here"
            };
            field.update(cx, |f, cx| f.set_placeholder(placeholder, cx));
            let (k1, k2) = (key.clone(), key.clone());
            let this = cx.entity().downgrade();
            let forget = kept.then(|| {
                kit::action(
                    SharedString::from(format!("plugin-forget-{id}-{key}")),
                    "Forget",
                    kit::Kind::Normal,
                    true,
                    roles,
                    move |_, _, cx| {
                        let _ = plugins::set_secret(&pid, &k2, None, cx);
                    },
                )
            });
            let save = kit::action(
                SharedString::from(format!("plugin-save-{id}-{key}")),
                "Save",
                kit::Kind::Normal,
                !empty,
                roles,
                move |_, _, cx| {
                    let _ = this.update(cx, |view, cx| save_secret(view, &key, cx));
                },
            );
            let field = setting_field(
                field,
                150.,
                roles,
                move |view, cx| save_secret(view, &k1, cx),
                cx,
            );
            let about = status.or(about).unwrap_or(if kept {
                if cfg!(target_os = "macos") {
                    "Kept in the Keychain"
                } else if cfg!(target_os = "windows") {
                    "Kept in Credential Manager"
                } else {
                    "Kept in the keyring"
                }
            } else {
                "Not set"
            });
            let controls = div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(field)
                .children(forget)
                .child(save)
                .into_any_element();
            return row(roles, &setting.title, Some(about), Some(controls));
        }
        (_, Some(field)) => setting_field(field, 180., roles, save_texts, cx),
        (_, None) => return row(roles, &setting.title, about, None),
    };
    row(roles, &setting.title, about, Some(control))
}

/// A plugin's details (PluginSheet), while they show.
pub fn plugin_sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let sheet = view.slot::<PluginsPane>().sheet.as_ref()?;
    let Some(entry) = plugins::entries()
        .into_iter()
        .find(|p| p.manifest.id == sheet.id)
    else {
        view.slot::<PluginsPane>().sheet = None;
        return None;
    };
    if entry.manifest.is_mod() {
        return Some(mods::details(view, &entry, roles, cx));
    }
    let fields = sheet.fields.clone();
    let status = sheet.secret_status.clone();
    let manifest = entry.manifest;
    let byline = [
        manifest.description.clone(),
        manifest
            .author
            .as_ref()
            .map(|a| format!("By {a}"))
            .unwrap_or_default(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let small = |text: &str, color, top: f32| kit::note(text, color).mt(px(top)).into_any_element();
    let reload_id = manifest.id.clone();
    let reload = kit::action(
        "plugin-reload",
        "Reload",
        kit::Kind::Normal,
        entry.enabled && !recovery::safe_mode() && !plugins::halted(),
        roles,
        move |_, _, cx| recovery::restart(&reload_id, cx),
    );
    let enabled = entry.enabled;
    let id = manifest.id.clone();
    let switch = kit::action(
        "plugin-toggle",
        if enabled { "Turn Off" } else { "Turn On" },
        kit::Kind::Normal,
        true,
        roles,
        move |_, _, cx| plugins::set_enabled(&id, !enabled, cx),
    );
    let mut body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .child(div().flex_1().min_w_0().child(kit::sheet_title(format!(
                "{} {}",
                manifest.name, manifest.version
            ))))
            .child(reload)
            .child(switch)
            .into_any_element(),
        kit::note(&byline, roles.text_second)
            .mt(px(space::TIGHT))
            .into_any_element(),
    ];
    let heading = |title: &'static str| {
        ui::text(TextRole::Label, roles.text, title)
            .mt(px(space::ROW))
            .into_any_element()
    };
    let mut details = Vec::new();
    if let Some(error) = entry.error {
        details.push(small(
            &inspector::status(&manifest, &error),
            roles.problem,
            space::LABEL,
        ));
    }
    let settings: Vec<AnyElement> = manifest
        .settings
        .iter()
        .map(|s| {
            setting_row(
                &manifest.id,
                s,
                fields.get(&s.key),
                status.get(&s.key).copied(),
                roles,
                cx,
            )
        })
        .collect();
    if !settings.is_empty() {
        details.push(
            div()
                .mt(px(space::ROW))
                .child(group(roles, settings))
                .into_any_element(),
        );
    }
    details.push(heading("What it can do"));
    details.extend(
        summary(&serde_json::to_value(&manifest).unwrap_or(Value::Null))
            .into_iter()
            .map(|line| small(&format!("• {line}"), roles.text_second, space::HAIR)),
    );
    let parts: Vec<AnyElement> = plugins::ui::contributions(&manifest)
        .into_iter()
        .map(|(key, off)| {
            let id = manifest.id.clone();
            let name = key.clone();
            switch_row(
                roles,
                SharedString::from(format!("mute-{key}")),
                &key,
                None,
                !off,
                true,
                move |_, _, cx| {
                    if let Err(e) = plugins::ui::mute(&id, &name, !off, cx) {
                        eprintln!("bay: {e}");
                    }
                },
            )
        })
        .collect();
    if !parts.is_empty() {
        details.push(heading("What it adds to Bay"));
        details.push(
            div()
                .mt(px(space::LABEL))
                .child(group(roles, parts))
                .into_any_element(),
        );
    }
    details.push(heading("Activity"));
    details.extend(recovery::diagnostics(&manifest.id).into_iter().map(|line| {
        kit::note(&line, roles.text_second)
            .font_family(bay_widgets::tokens::mono_font())
            .mt(px(space::HAIR))
            .into_any_element()
    }));
    body.push(
        div()
            .id(SharedString::from(format!(
                "plugin-details-scroll-{}",
                manifest.id
            )))
            .mt(px(space::SMALL))
            .min_h_0()
            .overflow_y_scroll()
            .children(details)
            .into_any_element(),
    );
    let remove = {
        let (this, id) = (cx.entity().downgrade(), manifest.id.clone());
        kit::sheet_action(
            "plugin-remove",
            "Remove Plugin",
            kit::Kind::Destructive,
            true,
            roles,
            move |_, _, cx| {
                let _ = this.update(cx, |view, cx| {
                    view.slot::<PluginsPane>().sheet = None;
                    cx.notify();
                });
                plugins::delete(&id, cx);
            },
        )
    };
    let done = kit::sheet_action(
        "plugin-done",
        "Done",
        kit::Kind::Main,
        true,
        roles,
        cx.listener(|this, _, _, cx| close_sheet(this, cx)),
    );
    body.push(kit::buttons(vec![remove], vec![done]));
    Some(kit::sheet(
        "plugin-sheet",
        460.,
        roles,
        body,
        close_sheet,
        cx,
    ))
}

/// How many plugins are added, for the row that opens the page.
pub fn added() -> usize {
    plugins::entries().len()
}

/// The switch that pauses plugins and mods alike, and why it couldn't be saved.
fn safe_mode_rows(roles: &Roles) -> Vec<AnyElement> {
    let paused = recovery::safe_mode();
    let forced = recovery::forced();
    let explanation = if forced {
        "BAY_PLUGIN_SAFE_MODE is set. Restart Bay without it to use the saved setting."
    } else if paused {
        "Every plugin and mod is paused. Turn off the one causing trouble before you leave Safe Mode."
    } else {
        "Pauses every plugin and mod until you turn it off. Your choices and their settings are kept."
    };
    let mut rows = vec![switch_row(
        roles,
        "plugin-safe-mode",
        "Plugin Safe Mode",
        Some(explanation),
        paused,
        !forced,
        move |_, _, cx| recovery::set_safe_mode(!paused, cx),
    )];
    if let Some(error) = recovery::error() {
        rows.push(row(
            roles,
            "Recovery setting unavailable",
            Some(&error),
            None,
        ));
    }
    rows
}

/// The folders Bay can't read, and why.
fn problem_folders(roles: &Roles, problems: &[(String, String)]) -> Vec<AnyElement> {
    if problems.is_empty() {
        return Vec::new();
    }
    let again = kit::action(
        "plugins-check-again",
        "Check Again",
        kit::Kind::Normal,
        true,
        roles,
        |_, _, cx| plugins::reload(cx),
    );
    let header = kit::header_with_action(
        roles,
        "Folders Bay can’t run",
        Some("They’re in the plugins folder, but this Bay can’t read them as plugins."),
        vec![again],
    );
    let folders = group(
        roles,
        problems
            .iter()
            .map(|(folder, error)| {
                rich_row(
                    roles,
                    SharedString::from(folder.clone()),
                    Some(kit::description(roles, error.clone(), Some(roles.problem))),
                    Vec::new(),
                )
            })
            .collect(),
    );
    vec![header, folders]
}

/// Settings › Extensions & Apps › Plugins.
pub fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let (entries, problems) = (plugins::entries(), plugins::problems());
    let entries: Vec<Entry> = entries
        .into_iter()
        .filter(|e| !e.manifest.is_mod())
        .collect();
    let (shown, filter) = mods::filter(view, roles, cx);
    let halted = plugins::halted();
    let actions = vec![
        kit::action(
            "plugins-reveal",
            bay_runtime::downloads::show_file_title(),
            kit::Kind::Normal,
            plugins::root().is_some(),
            roles,
            |_, _, _| {
                if let Some(root) = plugins::root() {
                    let _ = std::fs::create_dir_all(&root);
                    file_action(FileAction::Reveal, &root.to_string_lossy());
                }
            },
        ),
        kit::action(
            "plugins-add",
            "Add Plugin…",
            kit::Kind::Main,
            !halted && plugins::root().is_some(),
            roles,
            |_, _, cx| plugins::add::choose(cx),
        ),
    ];
    let safe_mode = safe_mode_rows(roles);
    let filter = first(div().child(filter)).into_any_element();
    if shown == mods::Filter::Mods {
        let mut out = vec![filter];
        out.extend(mods::pane(roles, cx));
        out.push(next_group(roles, safe_mode));
        out.extend(problem_folders(roles, &problems));
        return out;
    }
    let header = kit::header_with_action(
        roles,
        "Added to Bay",
        Some("Bay shows what a plugin can do before it’s added."),
        actions,
    );
    let mut out = vec![filter, header];
    if halted {
        out.push(group(
            roles,
            vec![row(
                roles,
                "Bay turned plugins off for this release",
                Some("Advanced says why. They start again when Bay turns them back on."),
                None,
            )],
        ));
    }
    let rows = if entries.is_empty() {
        vec![if plugins::loaded() {
            empty_row(
                roles,
                "No plugins yet",
                Some("Add a plugin’s folder, or install one below. Bay keeps its own copy."),
            )
        } else {
            loading_row(roles)
        }]
    } else {
        entries.iter().map(|e| plugin_row(e, roles, cx)).collect()
    };
    out.push(if halted {
        next_group(roles, rows)
    } else {
        group(roles, rows)
    });
    out.push(next_group(roles, safe_mode));
    out.push(section_header(
        roles,
        "Plugin catalog",
        Some("Signed examples that come with Bay."),
    ));
    let versions = plugins::distribution::versions();
    let catalog = bay_runtime::plugin_catalog::CATALOG
        .iter()
        .map(|item| {
            let id = item.id;
            let current = entries.iter().find(|entry| entry.manifest.id == id);
            let update = current.is_some();
            let version = versions.get(id);
            let status = match (version, current) {
                (None, _) => "Unavailable",
                (Some(_), None) => "Install…",
                (Some(_), Some(old)) if !old.catalog => "Not from here",
                (Some(v), Some(old))
                    if bay_runtime::plugin_catalog::newer(v, &old.manifest.version) =>
                {
                    "Update"
                }
                _ => "Installed",
            };
            let control = if matches!(status, "Install…" | "Update") {
                kit::action(
                    SharedString::from(format!("catalog-{id}")),
                    status,
                    kit::Kind::Normal,
                    !halted,
                    roles,
                    move |_, _, cx| plugins::distribution::select(id, update, cx),
                )
            } else {
                kit::description(roles, status, None)
            };
            let title =
                version.map_or_else(|| item.name.to_owned(), |v| format!("{} {}", item.name, v));
            let description = if current.is_some_and(|old| !old.catalog) {
                "You have one from somewhere else. Remove it to install this one."
            } else {
                item.description
            };
            row(roles, &title, Some(description), Some(control))
        })
        .collect();
    out.push(group(roles, catalog));
    out.extend(problem_folders(roles, &problems));
    out
}
