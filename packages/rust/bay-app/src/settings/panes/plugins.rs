//! Settings › Plugins (components/settings/panes/Plugins.tsx): the plugins in Bay's plugins folder, each on or off, its
//! details and settings, Add Plugin…, and the folders there Bay can't run. The folder is read by bay-plugins; which are
//! on and their settings are in plugins.json.

use std::path::PathBuf;

use bay_engine::macos::shell::{FileAction, confirm, file_action};
use bay_runtime::plugins_pane::{self as plugins, PLUGINS_DOC, PluginEntry};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use serde_json::{Value, json};

use super::parts::{self, Choice, push_button, rich_row};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, icon_row, row, toggle};

/// Bay's plugins folder: Plugins beside the documents (PluginFolder.root), when the app has a data folder.
fn root() -> Option<PathBuf> {
    std::env::var_os("BAY_DATA_DIR").map(|dir| PathBuf::from(dir).join("Plugins"))
}

fn saved() -> Option<String> {
    let dir = std::env::var_os("BAY_DATA_DIR")?;
    bay_state::DataDir::new(dir)
        .read(PLUGINS_DOC)
        .ok()
        .flatten()
}

fn save(text: &str, cx: &mut App) {
    if let Some(dir) = std::env::var_os("BAY_DATA_DIR")
        && let Err(error) = bay_state::DataDir::new(dir).write(PLUGINS_DOC, text)
    {
        eprintln!("bay: plugins.json couldn't be saved: {error}");
    }
    cx.refresh_windows();
}

fn list() -> (Vec<PluginEntry>, Vec<plugins::Problem>) {
    let listed = root().map_or(Value::Null, |r| bay_plugins::files::list(&r));
    plugins::entries(&listed, saved().as_deref())
}

/// Add Plugin… (addPlugin): the person picks a plugin's folder, Bay copies it in and says what it may do, and it's
/// turned on. A new plugin the person doesn't agree to goes again; an update stays, turned off.
fn add_plugin(cx: &mut App) {
    let Some(root) = root() else { return };
    let Some(folder) = bay_engine::macos::system::choose_folder("Add Plugin") else {
        return;
    };
    let before: Vec<String> = list().0.into_iter().map(|p| p.id).collect();
    if let Err(error) = std::fs::create_dir_all(&root) {
        eprintln!("bay: the plugins folder couldn't be made: {error}");
        return;
    }
    let manifest = match bay_plugins::files::install(&root, std::path::Path::new(&folder)) {
        Ok(m) => m,
        Err(refusal) => {
            confirm("Bay couldn't add the plugin", &refusal.0, "OK", None);
            return cx.refresh_windows();
        }
    };
    let value = serde_json::to_value(&manifest).unwrap_or(Value::Null);
    let lines: Vec<String> = plugins::summary(&value)
        .iter()
        .map(|l| format!("• {l}"))
        .collect();
    let by = manifest
        .author
        .as_ref()
        .map(|a| format!(" by {a}"))
        .unwrap_or_default();
    let message = [
        manifest.description.clone(),
        format!(
            "{} {}{by} runs on its own, apart from your pages and from Bay. It can:",
            manifest.name, manifest.version
        ),
        lines.join("\n"),
        "Settings › Plugins turns it off or removes it.".to_owned(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let update = before.contains(&manifest.id);
    let (agreed, _) = confirm(
        &format!("Add “{}”?", manifest.name),
        &message,
        if update {
            "Update Plugin"
        } else {
            "Add Plugin"
        },
        None,
    );
    if agreed {
        save(
            &plugins::with_enabled(saved().as_deref(), &manifest.id, true),
            cx,
        );
    } else if !update {
        bay_plugins::files::remove(&root, &manifest.id);
    } else {
        save(
            &plugins::with_enabled(saved().as_deref(), &manifest.id, false),
            cx,
        );
    }
    cx.refresh_windows();
}

fn plugin_row(entry: &PluginEntry, theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let id = entry.id.clone();
    let on = entry.enabled;
    let details = crate::pages::button(
        SharedString::from(format!("plugin-details-{id}")),
        "Details…",
        false,
        theme,
    )
    .on_click(cx.listener({
        let id = id.clone();
        move |this, _, _, cx| {
            this.pane_state.plugin_sheet = Some(id.clone());
            cx.notify();
        }
    }))
    .into_any_element();
    let switch = toggle(
        SharedString::from(format!("plugin-on-{id}")),
        on,
        false,
        theme,
    )
    .on_click(move |_, _, cx| save(&plugins::with_enabled(saved().as_deref(), &id, !on), cx))
    .into_any_element();
    let icon = Icon::new("puzzlepiece.extension")
        .size(14.)
        .color(color(&theme.text_secondary))
        .into_any_element();
    icon_row(
        theme,
        icon,
        &format!("{} {}", entry.name, entry.version),
        Some(&plugins::status_text(entry)),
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

/// A setting in a plugin's details (SettingRow): a switch, a pop-up, or its saved text.
fn setting_row(id: &str, setting: &Value, theme: &Theme) -> AnyElement {
    let key = setting
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let title = setting
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let about = setting.get("description").and_then(Value::as_str);
    let value = plugins::setting_value(saved().as_deref(), id, setting);
    let (pid, k) = (id.to_owned(), key.clone());
    let control = match setting.get("type").and_then(Value::as_str) {
        Some("toggle") => {
            let on = value.as_bool() == Some(true);
            toggle(
                SharedString::from(format!("plugin-setting-{id}-{key}")),
                on,
                false,
                theme,
            )
            .on_click(move |_, _, cx| {
                save(
                    &plugins::with_setting(saved().as_deref(), &pid, &k, json!(!on)),
                    cx,
                )
            })
            .into_any_element()
        }
        Some("choice") => {
            let options = setting
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|o| {
                    let field = |f: &str| {
                        o.get(f)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    Choice::Option(field("value"), field("title"))
                })
                .collect();
            let current = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            parts::pop_up(
                format!("plugin-choice-{id}-{key}"),
                options,
                &current,
                150.,
                false,
                theme,
                move |v, cx| {
                    save(
                        &plugins::with_setting(saved().as_deref(), &pid, &k, json!(v)),
                        cx,
                    )
                },
            )
        }
        Some("secret") => {
            return row(
                theme,
                title,
                Some(about.unwrap_or("Kept in the Keychain")),
                None,
            );
        }
        _ => div()
            .text_size(px(13.))
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(
                value.as_str().unwrap_or_default().to_owned(),
            ))
            .into_any_element(),
    };
    row(theme, title, about, Some(control))
}

/// A plugin's details (PluginSheet), while they show.
pub(super) fn plugin_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let id = view.pane_state.plugin_sheet.clone()?;
    let Some(entry) = list().0.into_iter().find(|p| p.id == id) else {
        view.pane_state.plugin_sheet = None;
        return None;
    };
    let byline = [
        entry.description.clone(),
        entry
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
    let mut body = vec![
        parts::sheet_title(format!("{} {}", entry.name, entry.version)),
        small(byline, &theme.text_secondary, 4.),
        div()
            .mt(px(12.))
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child("It can")
            .into_any_element(),
    ];
    body.extend(
        plugins::summary(&entry.manifest)
            .into_iter()
            .map(|line| small(format!("• {line}"), &theme.text_secondary, 3.)),
    );
    let settings: Vec<AnyElement> = entry
        .manifest
        .get("settings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|s| setting_row(&entry.id, s, theme))
        .collect();
    if !settings.is_empty() {
        body.push(
            div()
                .mt(px(14.))
                .child(group(theme, settings))
                .into_any_element(),
        );
    }
    let remove = {
        let (this, id) = (cx.entity().downgrade(), entry.id.clone());
        parts::destructive_button("plugin-remove", "Remove Plugin", theme, move |_, cx| {
            if let Some(root) = root() {
                bay_plugins::files::remove(&root, &id);
            }
            save(&plugins::without_plugin(saved().as_deref(), &id), cx);
            let _ = this.update(cx, |view, cx| {
                view.pane_state.plugin_sheet = None;
                cx.notify();
            });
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
                crate::pages::button("plugin-done", "Done", true, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.pane_state.plugin_sheet = None;
                        cx.notify();
                    },
                )),
            )
            .into_any_element(),
    );
    Some(parts::sheet(
        "plugin-sheet",
        460.,
        theme,
        body,
        |view, _| view.pane_state.plugin_sheet = None,
        cx,
    ))
}

/// Settings › Plugins (PluginsPane).
pub(super) fn pane(
    _view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let (entries, problems) = list();
    let actions = vec![
        push_button(
            "plugins-reveal",
            "Show in Finder",
            false,
            root().is_none(),
            theme,
            |_, _| {
                if let Some(root) = root() {
                    let _ = std::fs::create_dir_all(&root);
                    file_action(FileAction::Reveal, &root.to_string_lossy());
                }
            },
        ),
        push_button(
            "plugins-add",
            "Add Plugin…",
            true,
            root().is_none(),
            theme,
            |_, cx| add_plugin(cx),
        ),
    ];
    let mut out = vec![parts::header_with_action(
        theme,
        "Plugins",
        Some(
            "A plugin is a folder with a manifest.json and a script. Bay runs each in a page of its own, apart from your pages, and it reaches only what its manifest asks for.",
        ),
        actions,
    )];
    let rows = if entries.is_empty() {
        vec![row(
            theme,
            "No plugins yet",
            Some(
                "Add a plugin's folder to try it. Bay keeps a copy, so changing the original changes nothing until you add it again.",
            ),
            None,
        )]
    } else {
        entries.iter().map(|e| plugin_row(e, theme, cx)).collect()
    };
    out.push(group(theme, rows));
    if !problems.is_empty() {
        let again = div()
            .id("plugins-check-again")
            .child(crate::pages::button(
                "plugins-check-again-button",
                "Check Again",
                false,
                theme,
            ))
            .on_click(cx.listener(|_, _, _, cx| cx.notify()))
            .into_any_element();
        out.push(parts::header_with_action(
            theme,
            "Folders Bay Can't Run",
            Some("These folders in the plugins folder aren't plugins this Bay reads."),
            vec![again],
        ));
        out.push(group(
            theme,
            problems
                .iter()
                .map(|p| {
                    rich_row(
                        theme,
                        SharedString::from(p.folder.clone()),
                        Some(parts::description(theme, p.error.clone(), None)),
                        Vec::new(),
                    )
                })
                .collect(),
        ));
    }
    out
}
