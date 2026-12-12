//! Settings › Plugins (components/settings/panes/Plugins.tsx): the plugins in Bay's plugins folder, each on or off, its
//! details and settings, Add Plugin…, and the folders there Bay can't run. crate::plugins runs them and keeps what's on.

use std::collections::BTreeMap;

use crate::platform::files::FileAction;
use crate::platform::files::file_action;
use bay_plugins::manifest::Setting;
use bay_runtime::plugin_host::status_text;
use bay_runtime::plugin_resources::inspector;
use bay_runtime::plugins_pane::summary;
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use crate::plugins::{self, Entry, recovery};
use crate::settings::SettingsWindow;
use crate::settings::controls::centered;
use crate::settings::controls::{group, icon_row, row, toggle};
use crate::settings::kit::{self, Choice, push_button, rich_row};

/// What Plugins keeps while Settings is open: the details sheet.
#[derive(Default)]
pub struct PluginsPane {
    pub sheet: Option<PluginSheet>,
}

/// A plugin's details while they show: its text and secret settings' fields, by key.
pub struct PluginSheet {
    id: String,
    fields: BTreeMap<String, Entity<TextInput>>,
    _blurs: Vec<Subscription>,
    // Dropping the sheet cancels the diagnostics refresh task.
    _refresh: gpui::Task<()>,
}

fn open_sheet(
    view: &mut SettingsWindow,
    entry: &Entry,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) {
    let id = entry.manifest.id.clone();
    let mut fields = BTreeMap::new();
    let mut blurs = Vec::new();
    for setting in &entry.manifest.settings {
        match setting.kind.as_str() {
            "text" => {
                let value = setting_value(&id, setting);
                let field = kit::text_field("", value.as_str().unwrap_or_default(), cx);
                let focus = field.focus_handle(cx);
                blurs.push(cx.on_blur(&focus, window, |view, _, cx| save_texts(view, cx)));
                fields.insert(setting.key.clone(), field);
            }
            "secret" => {
                let field = kit::text_field("", "", cx);
                field.update(cx, |field, cx| field.set_masked(true, cx));
                fields.insert(setting.key.clone(), field);
            }
            _ => {}
        }
    }
    view.slot::<PluginsPane>().sheet = Some(PluginSheet {
        id,
        fields,
        _blurs: blurs,
        _refresh: cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }),
    });
    cx.notify();
}

pub(super) fn close_sheet(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    save_texts(view, cx);
    view.slot::<PluginsPane>().sheet = None;
    cx.notify();
}

/// What a setting is now: what the person set, or its default.
fn setting_value(id: &str, setting: &Setting) -> Value {
    plugins::setting(id, &setting.key).unwrap_or_else(|| setting.default.clone())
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
        .filter(|s| s.kind == "text")
        .filter_map(|s| {
            let text = sheet.fields.get(&s.key)?.read(cx).text().to_owned();
            (setting_value(&sheet.id, s).as_str() != Some(text.as_str()))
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
    match plugins::set_secret(&id, key, Some(&secret), cx) {
        Ok(()) => field.update(cx, |f, cx| f.set_text("", cx)),
        Err(error) => eprintln!("bay: plugin {id}'s {key} wasn't kept: {error}"),
    }
    cx.notify();
}

fn plugin_row(entry: &Entry, theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let manifest = &entry.manifest;
    let id = manifest.id.clone();
    let on = entry.enabled;
    let details = crate::settings::controls::push_button(
        SharedString::from(format!("plugin-details-{id}")),
        "Details…",
        false,
        theme,
    )
    .on_click(cx.listener({
        let entry = entry.clone();
        move |this, _, window, cx| open_sheet(this, &entry, window, cx)
    }))
    .into_any_element();
    let switch = toggle(
        SharedString::from(format!("plugin-on-{id}")),
        on,
        false,
        theme,
    )
    .aria_label(SharedString::from(manifest.name.clone()))
    .on_click(move |_, _, cx| plugins::set_enabled(&id, !on, cx))
    .into_any_element();
    let icon = centered()
        .size(px(20.))
        .child(
            Icon::new("puzzlepiece.extension")
                .size(14.)
                .color(color(&theme.text_secondary)),
        )
        .into_any_element();
    icon_row(
        theme,
        icon,
        &format!("{} {}", manifest.name, manifest.version),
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
                .gap(px(6.))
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
    theme: &Theme,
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
        .child(crate::settings::controls::field_box(theme, field, None))
        .into_any_element()
}

/// A setting in a plugin's details (SettingRow): a switch, a pop-up, a text field, or a secret with Forget and Save.
fn setting_row(
    id: &str,
    setting: &Setting,
    field: Option<&Entity<TextInput>>,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let about = setting.description.as_deref();
    let value = setting_value(id, setting);
    let (pid, key) = (id.to_owned(), setting.key.clone());
    let control = match (setting.kind.as_str(), field) {
        ("toggle", _) => {
            let on = value == Value::Bool(true);
            toggle(
                SharedString::from(format!("plugin-setting-{id}-{key}")),
                on,
                false,
                theme,
            )
            .aria_label(SharedString::from(setting.title.clone()))
            .when_some(about, |d, hint| {
                d.aria_description(SharedString::from(hint.to_owned()))
            })
            .on_click(move |_, _, cx| set(&pid, &key, json!(!on), cx))
            .into_any_element()
        }
        ("choice", _) => kit::pop_up(
            format!("plugin-choice-{id}-{key}"),
            setting
                .options
                .iter()
                .map(|o| Choice::Option(o.value.clone(), o.title.clone()))
                .collect(),
            value.as_str().unwrap_or_default(),
            120.,
            false,
            theme,
            move |v, cx| set(&pid, &key, json!(v), cx),
        ),
        ("secret", Some(field)) => {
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
                push_button(
                    SharedString::from(format!("plugin-forget-{id}-{key}")),
                    "Forget",
                    false,
                    false,
                    theme,
                    move |_, cx| {
                        let _ = plugins::set_secret(&pid, &k2, None, cx);
                    },
                )
            });
            let save = push_button(
                SharedString::from(format!("plugin-save-{id}-{key}")),
                "Save",
                false,
                empty,
                theme,
                move |_, cx| {
                    let _ = this.update(cx, |view, cx| save_secret(view, &key, cx));
                },
            );
            let field = setting_field(
                field,
                150.,
                theme,
                move |view, cx| save_secret(view, &k1, cx),
                cx,
            );
            let about = about.unwrap_or(if kept {
                "Kept in the Keychain"
            } else {
                "Not set"
            });
            let controls = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(field)
                .children(forget)
                .child(save)
                .into_any_element();
            return row(theme, &setting.title, Some(about), Some(controls));
        }
        (_, Some(field)) => setting_field(field, 180., theme, save_texts, cx),
        (_, None) => return row(theme, &setting.title, about, None),
    };
    row(theme, &setting.title, about, Some(control))
}

/// A plugin's details (PluginSheet), while they show.
pub(super) fn plugin_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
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
    let fields = sheet.fields.clone();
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
    let small = |text: String, ink: &str, top: f32| {
        div()
            .mt(px(top))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(color(ink))
            .child(SharedString::from(text))
            .into_any_element()
    };
    let reload_id = manifest.id.clone();
    let reload = push_button(
        "plugin-reload",
        "Reload",
        false,
        !entry.enabled || recovery::safe_mode() || plugins::halted(),
        theme,
        move |_, cx| recovery::restart(&reload_id, cx),
    );
    let enabled = entry.enabled;
    let id = manifest.id.clone();
    let switch = push_button(
        "plugin-toggle",
        if enabled { "Disable" } else { "Enable" },
        false,
        false,
        theme,
        move |_, cx| plugins::set_enabled(&id, !enabled, cx),
    );
    let mut body = vec![
        kit::sheet_title(format!("{} {}", manifest.name, manifest.version)),
        div()
            .mt(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().child(SharedString::from(format!(
                "Inspector · v{}",
                manifest.manifest_version
            ))))
            .child(reload)
            .child(switch)
            .into_any_element(),
    ];
    let heading = |title: &'static str| {
        div()
            .mt(px(12.))
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(title)
            .into_any_element()
    };
    let mut details = vec![heading("Runtime activity")];
    if let Some(error) = entry.error {
        details.push(small(
            inspector::status(&manifest, &error),
            &theme.text_primary,
            6.,
        ));
    }
    details.extend(recovery::diagnostics(&manifest.id).into_iter().map(|line| {
        kit::note(&line, 11., &theme.text_secondary)
            .font_family(bay_widgets::tokens::mono_font())
            .mt(px(3.))
            .into_any_element()
    }));
    let contributions = plugins::ui::contributions(&manifest);
    if !contributions.is_empty() {
        details.push(heading("Contribution controls"));
    }
    for (key, off) in contributions {
        let id = manifest.id.clone();
        let button = push_button(
            SharedString::from(format!("mute-{key}")),
            if off { "Unmute" } else { "Mute" },
            false,
            false,
            theme,
            {
                let key = key.clone();
                move |_, cx| {
                    if let Err(e) = plugins::ui::mute(&id, &key, !off, cx) {
                        eprintln!("bay: {e}");
                    }
                }
            },
        );
        details.push(
            div()
                .mt(px(6.))
                .flex()
                .items_center()
                .child(div().flex_1().child(key))
                .child(button)
                .into_any_element(),
        );
    }
    details.extend([
        small(byline, &theme.text_secondary, 12.),
        heading("Access and contributions"),
    ]);
    details.extend(
        summary(&serde_json::to_value(&manifest).unwrap_or(Value::Null))
            .into_iter()
            .map(|line| small(format!("• {line}"), &theme.text_secondary, 3.)),
    );
    let settings: Vec<AnyElement> = manifest
        .settings
        .iter()
        .map(|s| setting_row(&manifest.id, s, fields.get(&s.key), theme, cx))
        .collect();
    if !settings.is_empty() {
        details.push(
            div()
                .mt(px(14.))
                .child(group(theme, settings))
                .into_any_element(),
        );
    }
    body.push(
        div()
            .id(SharedString::from(format!(
                "plugin-details-scroll-{}",
                manifest.id
            )))
            .mt(px(8.))
            .max_h(px(380.))
            .overflow_y_scroll()
            .children(details)
            .into_any_element(),
    );
    let remove = {
        let (this, id) = (cx.entity().downgrade(), manifest.id.clone());
        kit::destructive_button("plugin-remove", "Remove Plugin", theme, move |_, cx| {
            let _ = this.update(cx, |view, cx| {
                view.slot::<PluginsPane>().sheet = None;
                cx.notify();
            });
            plugins::delete(&id, cx);
        })
    };
    body.push(
        div()
            .mt(px(18.))
            .flex()
            .gap(px(8.))
            .child(remove)
            .child(div().flex_1())
            .child(
                crate::settings::controls::push_button("plugin-done", "Done", true, theme)
                    .on_click(cx.listener(|this, _, _, cx| close_sheet(this, cx))),
            )
            .into_any_element(),
    );
    Some(kit::sheet(
        "plugin-sheet",
        460.,
        theme,
        body,
        close_sheet,
        cx,
    ))
}

/// Settings › Plugins (PluginsPane).
pub(super) fn pane(
    _view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let (entries, problems) = (plugins::entries(), plugins::problems());
    let halted = plugins::halted();
    let actions = vec![
        push_button(
            "plugins-reveal",
            "Show in Finder",
            false,
            plugins::root().is_none(),
            theme,
            |_, _| {
                if let Some(root) = plugins::root() {
                    let _ = std::fs::create_dir_all(&root);
                    file_action(FileAction::Reveal, &root.to_string_lossy());
                }
            },
        ),
        push_button(
            "plugins-add",
            "Add Plugin…",
            true,
            halted || plugins::root().is_none(),
            theme,
            |_, cx| plugins::add::choose(cx),
        ),
    ];
    let mut out = vec![kit::header_with_action(
        theme,
        "Plugins",
        Some(
            "Review each plugin’s access before adding it. Open Details to inspect activity, reload a plugin or change its settings.",
        ),
        actions,
    )];
    let paused = recovery::safe_mode();
    let forced = recovery::forced();
    let explanation = if forced {
        "BAY_PLUGIN_SAFE_MODE is set. Restart Bay without it to use the saved setting."
    } else if paused {
        "All plugins are paused. Disable any problem plugins before leaving Safe Mode."
    } else {
        "Pause all plugins until you turn Safe Mode off. Your enabled plugins and settings stay saved."
    };
    let safe_mode = toggle("plugin-safe-mode", paused, forced, theme)
        .aria_label("Plugin Safe Mode")
        .when(!forced, |control| {
            control.on_click(move |_, _, cx| {
                recovery::set_safe_mode(!paused, cx);
            })
        })
        .into_any_element();
    let mut recovery_rows = vec![row(
        theme,
        "Plugin Safe Mode",
        Some(explanation),
        Some(safe_mode),
    )];
    if let Some(error) = recovery::error() {
        recovery_rows.push(row(
            theme,
            "Recovery setting unavailable",
            Some(&error),
            None,
        ));
    }
    out.push(group(theme, recovery_rows));
    if halted {
        out.push(group(
            theme,
            vec![row(
                theme,
                "Bay turned plugins off for this release",
                Some("Settings › Advanced says why. They start again when Bay turns them back on."),
                None,
            )],
        ));
    }
    let rows = if entries.is_empty() {
        vec![row(
            theme,
            if plugins::loaded() {
                "No plugins yet"
            } else {
                "Loading…"
            },
            Some(
                "Add a plugin's folder to try it. Bay keeps a copy, so changing the original changes nothing until you add it again.",
            ),
            None,
        )]
    } else {
        entries.iter().map(|e| plugin_row(e, theme, cx)).collect()
    };
    out.push(group(theme, rows));
    out.push(kit::header_with_action(
        theme,
        "Plugin Catalog",
        Some("These signed examples are bundled with Bay. Review their access before installing."),
        vec![],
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
                (Some(_), Some(old)) if !old.catalog => "ID in use",
                (Some(v), Some(old))
                    if bay_runtime::plugin_catalog::newer(v, &old.manifest.version) =>
                {
                    "Update"
                }
                _ => "Installed",
            };
            let button = push_button(
                SharedString::from(format!("catalog-{id}")),
                status,
                false,
                halted || !matches!(status, "Install…" | "Update"),
                theme,
                move |_, cx| plugins::distribution::select(id, update, cx),
            );
            let title =
                version.map_or_else(|| item.name.to_owned(), |v| format!("{} {}", item.name, v));
            let description = if current.is_some_and(|old| !old.catalog) {
                "A plugin from another source uses this ID. Remove it before switching to the catalog."
            } else {
                item.description
            };
            row(theme, &title, Some(description), Some(button))
        })
        .collect();
    out.push(group(theme, catalog));
    if !problems.is_empty() {
        let again = div()
            .id("plugins-check-again")
            .child(crate::settings::controls::push_button(
                "plugins-check-again-button",
                "Check Again",
                false,
                theme,
            ))
            .on_click(|_, _, cx| plugins::reload(cx))
            .into_any_element();
        out.push(kit::header_with_action(
            theme,
            "Folders Bay Can't Run",
            Some("These folders in the plugins folder aren't plugins this Bay reads."),
            vec![again],
        ));
        out.push(group(
            theme,
            problems
                .iter()
                .map(|(folder, error)| {
                    rich_row(
                        theme,
                        SharedString::from(folder.clone()),
                        Some(kit::description(theme, error.clone(), None)),
                        Vec::new(),
                    )
                })
                .collect(),
        ));
    }
    out
}
