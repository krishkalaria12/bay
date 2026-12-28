//! Settings › Plugins › Mods: the mods that change how Bay's own windows look, in the order that decides between them,
//! the ones Bay comes with, and the preview a mod is added from. The plugin service owns their state
//! (bay_plugins_ui::mods).

use bay_plugins::manifest::Manifest;
use bay_plugins::styles::{StyleProperty, StyleValue};
use bay_plugins_ui::mods::{self, Listed, Offer, property_name, style_line, value_name};
use bay_plugins_ui::{self as plugins, Entry, Status, recovery};
use bay_runtime::plugin_host::front_public_window;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::ui::{self, Segmented, Switch};
use gpui::{AnyElement, App, Context, Role, SharedString, div, prelude::*, px};

use super::plugins::{PluginsPane, close_sheet, open_sheet};
use crate::settings::SettingsWindow;
use crate::settings::controls::{empty_row, group, loading_row, next_group, row, status_row};
use crate::settings::kit;

const SHEET: f32 = 460.;
/// A color a mod names.
const DOT: f32 = 12.;

/// A sheet over Settings, called `name` by a screen reader.
fn sheet(
    id: &'static str,
    name: String,
    roles: &Roles,
    body: Vec<AnyElement>,
    close: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let panel = kit::sheet_panel(id, id, SHEET, roles, body)
        .role(Role::Dialog)
        .aria_label(SharedString::from(name));
    kit::sheet_over(id, roles, panel, close, cx)
}

/// What the plugins page lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    Plugins,
    Mods,
}

/// The choice between plugins and mods at the top of the page. A preview is reviewed among the mods.
pub fn filter(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> (Filter, AnyElement) {
    let previewing = mods::preview(view.host.store(cx)).is_some();
    let pane = view.slot::<PluginsPane>();
    if previewing {
        pane.filter = Filter::Mods;
    }
    let shown = pane.filter;
    let this = cx.entity().downgrade();
    let pick = Segmented::new(
        "plugins-filter",
        "Shown",
        ["Plugins", "Mods"],
        usize::from(shown == Filter::Mods),
        roles,
    )
    .on_pick(move |at, _, cx| {
        let _ = this.update(cx, |view, cx| {
            view.slot::<PluginsPane>().filter = if at == 1 {
                Filter::Mods
            } else {
                Filter::Plugins
            };
            cx.notify();
        });
    });
    (shown, div().flex().child(pick).into_any_element())
}

fn join(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().collect::<Vec<_>>().join(" · ")
}

/// Who made it, what it changes, and which of that another mod decides.
fn about(listed: &Listed) -> String {
    let entry = &listed.entry;
    let changes = mods::styles(&entry.manifest)
        .into_iter()
        .map(|(property, _)| property_name(property).to_owned());
    let by = entry.manifest.author.iter().map(|a| format!("By {a}"));
    let state = match entry.status {
        Status::Off if !entry.enabled => vec!["Off".to_owned()],
        _ => entry.error.iter().cloned().collect(),
    };
    let overridden = listed
        .overridden
        .iter()
        .map(|(property, winner)| format!("{} set by {winner}", property_name(*property)));
    join(state.into_iter().chain(by).chain(changes).chain(overridden))
}

fn mod_row(
    listed: &Listed,
    (first, last): (bool, bool),
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let Entry {
        manifest, enabled, ..
    } = &listed.entry;
    let (id, on) = (manifest.id.clone(), *enabled);
    let step = |up: bool, disabled: bool| {
        let (word, symbol) = if up {
            ("Up", "chevron.up")
        } else {
            ("Down", "chevron.down")
        };
        let id = id.clone();
        kit::icon_button(
            format!("mod-{}-{id}", word.to_lowercase()),
            symbol,
            &format!("Move {} {word}", manifest.name),
            disabled,
            roles,
        )
        .on_click(move |_, _, cx| mods::shift(&id, up, cx))
    };
    let details = kit::button(
        SharedString::from(format!("mod-details-{id}")),
        "Details…",
        kit::Kind::Normal,
        true,
        roles,
    )
    .on_click(cx.listener({
        let entry = listed.entry.clone();
        let conflict = !listed.overridden.is_empty();
        move |this, _, window, cx| {
            if conflict {
                mods::conflict_shown();
            }
            open_sheet(this, &entry, window, cx);
        }
    }));
    let said = about(listed);
    let switch = {
        let id = id.clone();
        Switch::new(
            SharedString::from(format!("mod-on-{id}")),
            manifest.name.clone(),
            on,
            roles,
        )
        .about(Some(SharedString::from(said.clone())))
        .on_click(move |_, _, cx| plugins::set_enabled(&id, !on, cx))
    };
    let controls = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .child(
            div()
                .flex()
                .child(step(true, first))
                .child(step(false, last)),
        )
        .child(details)
        .child(switch)
        .into_any_element();
    row(
        roles,
        format!("{} {}", manifest.name, manifest.version),
        Some(&said),
        Some(controls),
    )
}

/// What the page lists for Mods, under the filter.
pub fn pane(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    let halted = mods::halted();
    let paused = halted || recovery::safe_mode();
    let listed = mods::listed();
    let button = |id: &'static str, title: &str, enabled: bool, press: fn(&mut App)| {
        kit::action(
            id,
            title,
            kit::Kind::Normal,
            enabled,
            roles,
            move |_, _, cx| press(cx),
        )
    };
    let actions = vec![
        button("mods-undo", "Undo", mods::can_undo(), mods::undo),
        button("mods-reset", "Reset Mods", mods::can_reset(), mods::reset),
        kit::action(
            "mods-add",
            "Add Folder…",
            kit::Kind::Main,
            !paused && plugins::root().is_some(),
            roles,
            |_, _, cx| plugins::add::choose(cx),
        ),
    ];
    let mut out = vec![kit::header_with_action(
        roles,
        "Mods you added",
        Some("When two change the same thing, the higher one wins."),
        actions,
    )];
    if let Some(error) = mods::damaged() {
        out.push(group(
            roles,
            vec![row(
                roles,
                "Bay is using its own look",
                Some(&format!("{error}. Reset Mods starts a new list.")),
                None,
            )],
        ));
    }
    if halted {
        out.push(group(
            roles,
            vec![row(
                roles,
                "Bay turned mods off for this release",
                Some("Advanced says why. Your choices are kept for when they’re back."),
                None,
            )],
        ));
    }
    let rows = if listed.is_empty() {
        vec![if plugins::loaded() {
            empty_row(
                roles,
                "No mods yet",
                Some("Preview one below. A mod only changes how Bay looks, and runs no code."),
            )
        } else {
            loading_row(roles)
        }]
    } else {
        let last = listed.len() - 1;
        listed
            .iter()
            .enumerate()
            .map(|(at, listed)| mod_row(listed, (at == 0, at == last), roles, cx))
            .collect()
    };
    out.push(if out.len() > 1 {
        next_group(roles, rows)
    } else {
        group(roles, rows)
    });
    out.push(kit::header(
        roles,
        "Comes with Bay",
        Some("Each shows in your front window before you add it."),
        None,
    ));
    let offered = mods::offered()
        .into_iter()
        .map(|offered| {
            let manifest = offered.manifest;
            let control = match offered.state {
                Offer::New | Offer::Update => kit::action(
                    SharedString::from(format!("mod-choose-{}", manifest.id)),
                    if offered.state == Offer::New {
                        "Preview…"
                    } else {
                        "Update…"
                    },
                    kit::Kind::Normal,
                    !paused,
                    roles,
                    |_, _, cx| mods::choose(&manifest.id, cx),
                ),
                Offer::Installed => kit::description(roles, "Added", None),
                Offer::Taken => kit::description(roles, "Not from here", None),
            };
            let about = if offered.state == Offer::Taken {
                "You have one from somewhere else. Remove it to add this one."
            } else {
                &manifest.description
            };
            row(roles, &manifest.name, Some(about), Some(control))
        })
        .collect();
    out.push(group(roles, offered));
    out
}

fn line(text: &str, roles: &Roles) -> AnyElement {
    kit::note(text, roles.text_second)
        .mt(px(space::HAIR))
        .into_any_element()
}

fn heading(title: &'static str, roles: &Roles) -> AnyElement {
    ui::text(TextRole::Label, roles.text, title)
        .mt(px(space::ROW))
        .into_any_element()
}

/// Why the front regular window doesn't show all of the mod.
fn hidden_reason(view: &SettingsWindow, manifest: &Manifest, cx: &App) -> Option<&'static str> {
    let b = view.host.store(cx);
    let window = front_public_window(b)?;
    mods::hidden_reason(b, &window, &mods::styles(manifest))
}

/// A property and what it's set to, with the colors shown beside their numbers and a font that isn't installed said so.
fn described(property: StyleProperty, value: &StyleValue, cx: &App) -> String {
    let line = style_line(property, value);
    match value {
        StyleValue::Font(font) if bay_widgets::fonts::family(font, cx).is_none() => {
            format!("{line} (not on this computer, so Bay keeps its own)")
        }
        _ => line,
    }
}

/// The colors a value names, as dots.
fn dots(value: &StyleValue, roles: &Roles) -> Vec<AnyElement> {
    let colors = match value {
        StyleValue::Color(color) => std::slice::from_ref(color),
        StyleValue::Colors(colors) => colors,
        _ => &[],
    };
    colors
        .iter()
        .map(|color| {
            div()
                .flex_none()
                .size(px(DOT))
                .rounded_full()
                .border_1()
                .border_color(ui::ink(roles.field_edge))
                .bg(bay_widgets::color(color))
                .into_any_element()
        })
        .collect()
}

/// How a property a mod sets came out.
fn outcome(entry: &Entry, property: StyleProperty) -> String {
    if !entry.enabled {
        return "Off".into();
    }
    match mods::effective(property) {
        None => "Not in effect".into(),
        Some((_, source, _)) if source == entry.manifest.id => "This".into(),
        Some((value, _, source)) => format!("{} from {source}", value_name(property, &value)),
    }
}

/// A mod's details: what it asks for, what each comes out as and which mod decides it.
pub fn details(
    view: &mut SettingsWindow,
    entry: &Entry,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let manifest = &entry.manifest;
    let (id, enabled) = (manifest.id.clone(), entry.enabled);
    let switch = kit::action(
        "mod-toggle",
        if enabled { "Turn Off" } else { "Turn On" },
        kit::Kind::Normal,
        true,
        roles,
        move |_, _, cx| plugins::set_enabled(&id, !enabled, cx),
    );
    let by = manifest.author.iter().map(|a| format!("By {a}"));
    let described = Some(manifest.description.clone()).filter(|d| !d.is_empty());
    let mut body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .child(div().flex_1().min_w_0().child(kit::sheet_title(format!(
                "{} {}",
                manifest.name, manifest.version
            ))))
            .child(switch)
            .into_any_element(),
        kit::note(&join(described.into_iter().chain(by)), roles.text_second)
            .mt(px(space::TIGHT))
            .into_any_element(),
    ];
    let mut shown = Vec::new();
    if let Some(error) = &entry.error {
        shown.push(
            kit::note(error, roles.problem)
                .mt(px(space::LABEL))
                .into_any_element(),
        );
    }
    let rows = mods::styles(manifest)
        .into_iter()
        .map(|(property, value)| {
            let result = outcome(entry, property);
            status_row(
                roles,
                property_name(property),
                &format!("Asks for: {}. Now: {result}", value_name(property, &value)),
                Some(
                    div()
                        .flex()
                        .gap(px(space::TIGHT))
                        .children(dots(&value, roles))
                        .into_any_element(),
                ),
            )
        })
        .collect();
    shown.push(heading("What it changes", roles));
    shown.push(
        div()
            .mt(px(space::LABEL))
            .child(group(roles, rows))
            .into_any_element(),
    );
    if let Some(reason) = hidden_reason(view, manifest, cx).filter(|_| entry.error.is_none()) {
        shown.push(line(reason, roles));
    }
    shown.push(line(
        "It runs no code, and can’t see your pages or tabs.",
        roles,
    ));
    body.push(kit::scrolling("mod-details", shown));
    let (this, id) = (cx.entity().downgrade(), manifest.id.clone());
    let remove = kit::sheet_action(
        "mod-remove",
        "Remove Mod",
        kit::Kind::Destructive,
        true,
        roles,
        move |_, _, cx| {
            let _ = this.update(cx, close_sheet);
            plugins::delete(&id, cx);
        },
    );
    let done = kit::sheet_action(
        "mod-done",
        "Done",
        kit::Kind::Main,
        true,
        roles,
        cx.listener(|this, _, _, cx| close_sheet(this, cx)),
    );
    body.push(kit::buttons(vec![remove], vec![done]));
    sheet(
        "mod-sheet",
        manifest.name.clone(),
        roles,
        body,
        close_sheet,
        cx,
    )
}

/// The mod being previewed: what it changes, seen in the browser window beside Settings, before it's added.
pub fn preview_sheet(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let preview = mods::preview(view.host.store(cx))?;
    let manifest = &preview.manifest;
    let version = match &preview.update {
        Some(old) if *old != manifest.version => format!("{old} to {}", manifest.version),
        _ => format!("Version {}", manifest.version),
    };
    let by = manifest.author.iter().map(|a| format!("By {a}"));
    let look = Segmented::new(
        "mod-look",
        "Shown in the window",
        ["Original", "Preview"],
        usize::from(preview.shown),
        roles,
    )
    .on_pick(|at, _, cx| mods::show(at == 1, cx));
    let title = if preview.update.is_some() {
        format!("Update “{}”?", manifest.name)
    } else {
        format!("Add “{}”?", manifest.name)
    };
    let mut body = vec![
        kit::sheet_title(title.clone()),
        kit::note(
            &join(
                std::iter::once(version)
                    .chain(by)
                    .chain([preview.source.clone()]),
            ),
            roles.text_second,
        )
        .mt(px(space::TIGHT))
        .into_any_element(),
        div()
            .mt(px(space::ROW))
            .flex()
            .child(look)
            .into_any_element(),
    ];
    if let Some(reason) = preview.hidden {
        body.push(
            kit::note(reason, roles.text_second)
                .mt(px(space::SMALL))
                .into_any_element(),
        );
    }
    let mut changes = vec![heading("What it changes", roles)];
    for (property, value, winner) in &preview.styles {
        let words = format!("• {}", described(*property, value, cx));
        changes.push(
            div()
                .flex()
                .items_center()
                .gap(px(space::LABEL))
                .child(line(&words, roles))
                .children(dots(value, roles))
                .into_any_element(),
        );
        if let Some(winner) = winner {
            changes.push(line(
                &format!("   {winner} is higher in the list and decides this."),
                roles,
            ));
        }
    }
    if !preview.overrides.is_empty() {
        changes.push(heading("What it takes over", roles));
        changes.extend(preview.overrides.iter().map(|(property, loser)| {
            line(
                &format!("• {} from {loser}", property_name(*property)),
                roles,
            )
        }));
    }
    changes.push(line(
        "It runs no code, and can’t see your pages or tabs.",
        roles,
    ));
    body.push(kit::scrolling("mod-changes", changes));
    let cancel = kit::sheet_action(
        "mod-cancel",
        "Cancel",
        kit::Kind::Normal,
        true,
        roles,
        |_, _, cx| mods::cancel(cx),
    );
    let apply = kit::sheet_action(
        "mod-apply",
        "Apply",
        kit::Kind::Main,
        true,
        roles,
        |_, _, cx| mods::apply(cx),
    );
    body.push(kit::buttons(Vec::new(), vec![cancel, apply]));
    Some(sheet(
        "mod-preview",
        title,
        roles,
        body,
        |_, cx| mods::cancel(cx),
        cx,
    ))
}
