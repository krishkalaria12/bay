//! Settings › Search & Shortcuts › Keyboard shortcuts: the menu bar's actions by menu, each with its
//! keys, searched and filtered; a click records new keys, which the menu bar takes at once.

use super::kit::{self, description, rich_row};
use super::pane_state::{RecordTarget, Recording};
use crate::Host;
use crate::SettingsWindow;
use crate::controls::{
    Choice, centered, group, search_field, section_header, set_setting, text_in,
};
use bay_runtime::shortcuts::{
    self as keys, Combo, Filter, MenuShortcut, Overrides, effective, format_shortcut,
};
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::Icon;
use bay_widgets::ui::{ButtonSize, Notice, Ring, focus_ring, ink};
use gpui::{AnyElement, App, Context, Rgba, SharedString, div, prelude::*, px};
use std::rc::Rc;

/// The least room a shortcut's keys have.
const FIELD_WIDTH: f32 = 110.;
/// How wide the button that clears them is.
const CLEAR: f32 = 16.;

/// The person's shortcuts, as the store has them.
pub(super) fn overrides(host: &Host, cx: &App) -> Overrides {
    keys::overrides_of(host.store(cx).settings.value("shortcuts"))
}

fn save(host: &Host, overrides: &Overrides, cx: &mut App) {
    set_setting(host, "shortcuts", keys::overrides_value(overrides), cx);
}

/// Sets an action's keys (None: back to its own).
fn set_shortcut(host: &Host, id: &str, combo: Option<&Combo>, cx: &mut App) {
    let next = keys::with_shortcut(&overrides(host, cx), id, combo);
    save(host, &next, cx);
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
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
    record: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    clear: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
) -> AnyElement {
    let text = if recording {
        "Type Shortcut".to_owned()
    } else {
        format_shortcut(combo)
    };
    if !remappable {
        return text_in(TextRole::Body, roles.text_second)
            .id(SharedString::from(format!("keys-{field_id}")))
            .min_w(px(FIELD_WIDTH))
            .flex()
            .justify_center()
            .tooltip(bay_widgets::tooltip(bay_widgets::tokens::hint(
                "macOS keeps these keys",
                "These keys can’t be changed",
            )))
            .child(SharedString::from(if text.is_empty() {
                "—".to_owned()
            } else {
                text
            }))
            .into_any_element();
    }
    let hovered = view.pane_state.hovered_field.as_deref() == Some(field_id);
    let owned_id = field_id.to_owned();
    let accent = ink(roles.accent);
    let radius = corner::SMALL;
    let clears = !recording && !combo.key.is_empty();
    let empty = !recording && combo.key.is_empty();
    let clear = Rc::new(clear);
    let clear_key = clear.clone();
    div()
        .id(SharedString::from(format!("keys-{field_id}")))
        .relative()
        .child(crate::controls::probe(format!("shortcut-{field_id}")))
        .min_w(px(FIELD_WIDTH))
        .h(px(ButtonSize::Small.height()))
        // The clear button has the room beside the keys, so they stay where they are when it shows.
        .px(px(if clears {
            CLEAR + space::TIGHT
        } else {
            space::SMALL
        }))
        .rounded(px(radius))
        .flex()
        .items_center()
        .justify_center()
        .bg(if recording {
            Rgba { a: 0.2, ..accent }
        } else if hovered {
            ink(roles.control_hover)
        } else if empty {
            gpui::transparent_black().into()
        } else {
            ink(roles.control)
        })
        .border(px(1.))
        .border_color(if recording {
            accent
        } else {
            ink(roles.control_edge)
        })
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!("Shortcut for {label}")))
        .aria_value(SharedString::from(text.clone()))
        .aria_description(if clears {
            "Press to record a shortcut, or Delete to remove it"
        } else {
            "Press to record a shortcut"
        })
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(focus_ring(Ring::Around(radius), roles))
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
        .when(clears, |d| {
            d.on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let keys = &event.keystroke;
                if matches!(keys.key.as_str(), "backspace" | "delete") && !keys.modifiers.modified()
                {
                    cx.stop_propagation();
                    clear_key(this, cx);
                }
            }))
        })
        .when(recording, |d| {
            d.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.pane_state.recording = None;
                cx.notify();
            }))
        })
        .child(
            text_in(
                TextRole::Body,
                if text.is_empty() {
                    roles.text_second
                } else {
                    roles.text
                },
            )
            .flex_1()
            .flex()
            .justify_center()
            .child(SharedString::from(if text.is_empty() {
                "None".to_owned()
            } else {
                text
            })),
        )
        .when(hovered && clears, |d| {
            d.child(
                centered()
                    .id(SharedString::from(format!("clear-{field_id}")))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(space::HAIR))
                    .w(px(CLEAR))
                    .role(gpui::Role::Button)
                    .aria_label("Remove Shortcut")
                    .tooltip(bay_widgets::tooltip("Remove Shortcut"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        clear(this, cx);
                    }))
                    .child(
                        Icon::new("xmark.circle.fill")
                            .size(11.)
                            .color(ink(roles.icon)),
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
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let host = view.host.clone();
    let (text, clash) = keys::row_description(items, overrides, item);
    let mut controls = Vec::new();
    if overrides.contains_key(&item.id) {
        let (host, id) = (host.clone(), item.id.clone());
        controls.push(
            kit::icon_button(
                format!("reset-{}", item.id),
                "arrow.uturn.backward",
                "Reset to Default",
                false,
                roles,
            )
            .on_click(move |_, _, cx| set_shortcut(&host, &id, None, cx))
            .into_any_element(),
        );
    }
    let target = RecordTarget::Action(item.id.clone());
    let recording = view.pane_state.recording(&target);
    let record = {
        let (host, item) = (host.clone(), item.clone());
        move |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            let (host, item) = (host.clone(), item.clone());
            start_recording(view, target.clone(), cx, move |_, combo, cx| {
                let kept = keys::recorded(&item, combo);
                set_shortcut(&host, &item.id, kept.as_ref(), cx);
            });
        }
    };
    let clear = {
        let item = item.clone();
        move |_: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            set_shortcut(&host, &item.id, keys::cleared(&item).as_ref(), cx);
        }
    };
    controls.push(shortcut_field(
        view,
        &item.id,
        &item.title,
        &effective(item, overrides),
        item.remappable,
        recording,
        roles,
        cx,
        record,
        clear,
    ));
    div()
        .relative()
        .child(crate::controls::probe(format!("row-shortcut-{}", item.id)))
        .child(rich_row(
            roles,
            SharedString::from(item.title.clone()),
            text.map(|t| description(roles, t, clash.then_some(roles.problem))),
            controls,
        ))
        .into_any_element()
}

/// Keyboard shortcuts, by menu.
pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let query = view
        .pane_state
        .shortcut_query
        .get_or_insert_with(|| kit::text_field("Search actions", "", cx))
        .clone();
    let host = view.host.clone();
    let items = host.menu_shortcuts(host.store(cx));
    let overrides = overrides(&host, cx);
    let filter = view.pane_state.shortcut_filter;
    let typed = query.read(cx).text().to_owned();
    let shown = keys::shown(&items, &overrides, &typed, filter);
    let menus = keys::menus(&shown);
    let this = cx.entity().downgrade();
    let filter_pop_up = kit::pop_up_control(
        "shortcut-filter",
        "Show",
        Filter::CHOICES
            .iter()
            .map(|(v, t)| Choice::Option((*v).to_owned(), (*t).to_owned()))
            .collect(),
        filter.id(),
        roles,
        move |v, cx| {
            let _ = this.update(cx, |view, cx| {
                view.pane_state.shortcut_filter = Filter::of(v);
                cx.notify();
            });
        },
    )
    .size(ButtonSize::Regular)
    .into_any_element();
    let reset_all = (!overrides.is_empty()).then(|| {
        let host = host.clone();
        kit::action(
            "reset-all-shortcuts",
            "Reset All",
            kit::Kind::Normal,
            true,
            roles,
            move |_, _, cx| save(&host, &Overrides::new(), cx),
        )
    });
    let mut out = vec![
        kit::header(
            roles,
            "Shortcuts",
            Some("Click an action’s keys, then press the ones you want."),
            reset_all,
        ),
        div()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .child(div().flex_1().child(search_field(roles, &query, cx)))
            .child(filter_pop_up)
            .into_any_element(),
    ];
    if shown.is_empty() {
        out.push(Notice::empty("magnifyingglass", "No matches", roles).into_any_element());
    }
    for menu in menus {
        out.push(section_header(roles, &menu, None));
        let rows = shown
            .iter()
            .filter(|i| i.path.first().map(String::as_str).unwrap_or_default() == menu)
            .map(|item| action_row(view, &items, &overrides, item, roles, cx))
            .collect();
        out.push(group(roles, rows));
    }
    out
}
