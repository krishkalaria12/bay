//! Settings › Shortcuts (components/settings/panes/Shortcuts.tsx): the menu bar's actions by menu, each with its
//! keys, searched and filtered; a click records new keys, which the menu bar takes at once.

use bay_runtime::shortcuts::{
    self as keys, Combo, Filter, MenuShortcut, Overrides, effective, format_shortcut,
};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use super::pane_state::{RecordTarget, Recording};
use super::parts::{self, Choice, WARNING, description, push_button, rich_row};
use crate::app::Shell;
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, section_header, set_setting};

/// The person's shortcuts, as the store has them.
pub(super) fn overrides(shell: &Entity<Shell>, cx: &App) -> Overrides {
    keys::overrides_of(shell.read(cx).store.settings.value("shortcuts"))
}

fn save(shell: &Entity<Shell>, overrides: &Overrides, cx: &mut App) {
    set_setting(shell, "shortcuts", keys::overrides_value(overrides), cx);
}

/// Sets an action's keys (None: back to its own).
fn set_shortcut(shell: &Entity<Shell>, id: &str, combo: Option<&Combo>, cx: &mut App) {
    let next = keys::with_shortcut(&overrides(shell, cx), id, combo);
    save(shell, &next, cx);
}

/// Starts recording for `target`: the next key pressed in the app is given to `done`, Escape alone stops.
pub(super) fn start_recording(
    view: &mut SettingsWindow,
    target: RecordTarget,
    cx: &mut Context<SettingsWindow>,
    done: impl Fn(&mut SettingsWindow, Combo, &mut Context<SettingsWindow>) + 'static,
) {
    let this = cx.entity().downgrade();
    let intercept = cx.intercept_keystrokes(move |event, _, cx| {
        let k = &event.keystroke;
        let m = k.modifiers;
        let combo = keys::recorded_combo(&k.key, m.control, m.alt, m.shift, m.platform, m.function);
        if keys::menu_key(&k.key).is_none() {
            return;
        }
        cx.stop_propagation();
        let _ = this.update(cx, |view, cx| {
            view.pane_state.recording = None;
            if let Some(combo) = combo {
                done(view, combo, cx);
            }
            cx.notify();
        });
    });
    view.pane_state.recording = Some(Recording {
        target,
        _keys: intercept,
    });
    cx.notify();
}

/// An action's field (ShortcutField): its keys, "Type Shortcut" while recording, a clear button on hover; plain text
/// for keys AppKit owns.
#[allow(clippy::too_many_arguments)]
pub(super) fn shortcut_field(
    view: &SettingsWindow,
    field_id: &str,
    label: &str,
    combo: &Combo,
    remappable: bool,
    recording: bool,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
    record: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    clear: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
) -> AnyElement {
    let form = form_colors(theme.dark);
    let text = if recording {
        "Type Shortcut".to_owned()
    } else {
        format_shortcut(combo)
    };
    if !remappable {
        return div()
            .id(SharedString::from(format!("keys-{field_id}")))
            .min_w(px(110.))
            .flex()
            .justify_end()
            .tooltip(bay_widgets::tooltip("(not remappable)"))
            .text_size(px(13.))
            .text_color(color(&theme.text_tertiary))
            .child(SharedString::from(if text.is_empty() {
                "—".to_owned()
            } else {
                text
            }))
            .into_any_element();
    }
    let hovered = view.pane_state.hovered_field.as_deref() == Some(field_id);
    let owned_id = field_id.to_owned();
    let accent = form.accent;
    div()
        .id(SharedString::from(format!("keys-{field_id}")))
        .relative()
        .child(crate::settings::controls::probe(format!(
            "shortcut-{field_id}"
        )))
        .min_w(px(110.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .bg(color(&if recording {
            format!("{accent}33")
        } else if hovered {
            form.control_hover.to_owned()
        } else {
            form.control.to_owned()
        }))
        .border(px(if recording { 1.5 } else { 1. }))
        .border_color(color(if recording {
            accent
        } else {
            form.control_border
        }))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!("Shortcut for {label}")))
        .aria_value(SharedString::from(text.clone()))
        .aria_description("Press to record a shortcut")
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
        .on_hover(cx.listener(move |this, on: &bool, _, cx| {
            let now = on.then(|| owned_id.clone());
            if this.pane_state.hovered_field != now
                && (*on || this.pane_state.hovered_field.as_ref() == Some(&owned_id))
            {
                this.pane_state.hovered_field = now;
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _, _, cx| record(this, cx)))
        .when(recording, |d| {
            d.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.pane_state.recording = None;
                cx.notify();
            }))
        })
        .child(
            div()
                .flex_1()
                .flex()
                .justify_center()
                .text_size(px(13.))
                .text_color(color(if recording {
                    accent
                } else if text.is_empty() {
                    &theme.text_tertiary
                } else {
                    &theme.text_primary
                }))
                .child(SharedString::from(if text.is_empty() {
                    "None".to_owned()
                } else {
                    text
                })),
        )
        .when(hovered && !recording && !combo.key.is_empty(), |d| {
            d.child(
                div()
                    .id(SharedString::from(format!("clear-{field_id}")))
                    .focusable()
                    .tab_stop(true)
                    .keyboard_click_on_key_down()
                    .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(bay_widgets::tooltip("Remove Shortcut"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        clear(this, cx);
                    }))
                    .child(
                        Icon::new("xmark.circle.fill")
                            .size(11.)
                            .color(color(&theme.text_tertiary)),
                    ),
            )
        })
        .into_any_element()
}

fn action_row(
    view: &SettingsWindow,
    items: &[MenuShortcut],
    overrides: &Overrides,
    item: &MenuShortcut,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let shell = view.shell.clone();
    let (text, clash) = keys::row_description(items, overrides, item);
    let mut controls = Vec::new();
    if overrides.contains_key(&item.id) {
        let (shell, id) = (shell.clone(), item.id.clone());
        controls.push(
            parts::icon_button(
                format!("reset-{}", item.id),
                "arrow.uturn.backward",
                "Reset to Default",
                false,
                theme,
            )
            .on_click(move |_, _, cx| set_shortcut(&shell, &id, None, cx))
            .into_any_element(),
        );
    }
    let target = RecordTarget::Action(item.id.clone());
    let recording = view.pane_state.recording(&target);
    let record = {
        let (shell, item) = (shell.clone(), item.clone());
        move |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            let (shell, item) = (shell.clone(), item.clone());
            start_recording(view, target.clone(), cx, move |_, combo, cx| {
                let kept = keys::recorded(&item, combo);
                set_shortcut(&shell, &item.id, kept.as_ref(), cx);
            });
        }
    };
    let clear = {
        let item = item.clone();
        move |_: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            set_shortcut(&shell, &item.id, keys::cleared(&item).as_ref(), cx);
        }
    };
    controls.push(shortcut_field(
        view,
        &item.id,
        &item.title,
        &effective(item, overrides),
        item.remappable,
        recording,
        theme,
        cx,
        record,
        clear,
    ));
    rich_row(
        theme,
        SharedString::from(item.title.clone()),
        text.map(|t| description(theme, t, clash.then_some(WARNING))),
        controls,
    )
}

/// Settings › Shortcuts (ShortcutsPane).
pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let query = view
        .pane_state
        .shortcut_query
        .get_or_insert_with(|| parts::text_field("Search actions", "", cx))
        .clone();
    let shell = view.shell.clone();
    let items = crate::menu_bar::shortcut_list(&shell.read(cx).store);
    let overrides = overrides(&shell, cx);
    let filter = view.pane_state.shortcut_filter;
    let typed = query.read(cx).text().to_owned();
    let shown = keys::shown(&items, &overrides, &typed, filter);
    let menus = keys::menus(&shown);
    let this = cx.entity().downgrade();
    let filter_pop_up = parts::pop_up(
        "shortcut-filter",
        Filter::CHOICES
            .iter()
            .map(|(v, t)| Choice::Option((*v).to_owned(), (*t).to_owned()))
            .collect(),
        filter.id(),
        170.,
        false,
        theme,
        move |v, cx| {
            let _ = this.update(cx, |view, cx| {
                view.pane_state.shortcut_filter = Filter::of(v);
                cx.notify();
            });
        },
    );
    let reset_all = {
        let shell = shell.clone();
        push_button(
            "reset-all-shortcuts",
            "Reset All Shortcuts",
            false,
            overrides.is_empty(),
            theme,
            move |_, cx| save(&shell, &Overrides::new(), cx),
        )
    };
    let mut out = vec![
        div()
            .mt(px(20.))
            .text_size(px(12.5))
            .line_height(px(17.))
            .text_color(color(&theme.text_secondary))
            .child("Perform common actions in Bay faster and from anywhere. Select an action to customize its keyboard shortcut.")
            .into_any_element(),
        div()
            .mt(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().child(crate::settings::controls::search_field(theme, &query, cx)))
            .child(filter_pop_up)
            .child(reset_all)
            .into_any_element(),
    ];
    if shown.is_empty() {
        out.push(
            div()
                .mt(px(30.))
                .flex()
                .justify_center()
                .text_size(px(13.))
                .text_color(color(&theme.text_tertiary))
                .child("No matching actions")
                .into_any_element(),
        );
    }
    for menu in menus {
        out.push(section_header(theme, &menu, None));
        let rows = shown
            .iter()
            .filter(|i| i.path.first().map(String::as_str).unwrap_or_default() == menu)
            .map(|item| action_row(view, &items, &overrides, item, theme, cx))
            .collect();
        out.push(group(theme, rows));
    }
    out
}
