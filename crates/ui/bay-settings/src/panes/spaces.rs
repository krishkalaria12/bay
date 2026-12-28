//! Settings › Spaces & Sync, and a space's details.

use super::kit;
use crate::controls::{
    centered, field_box, first, group, next_group, page_row, pop_up_row, row, section_header,
    setting_toggle, text_in,
};
use crate::{Place, SettingsWindow};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, TextRole, corner, space as gap};
use bay_widgets::ui::{Notice, Ring, focus_ring, ink};
use bay_widgets::{Icon, color};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};

type SpaceSummary = (String, String, Option<String>, String, Option<String>);

/// Settings › Spaces & Sync: every space with its menu, the default one, then sync and live folders.
pub(super) fn spaces(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let (list, default) = {
        let b = host.store(cx);
        let list: Vec<SpaceSummary> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|s| {
                let first = s
                    .theme
                    .clone()
                    .flatten()
                    .and_then(|t| t.colors.first().cloned());
                (
                    s.id.clone(),
                    s.name.clone(),
                    s.icon.clone(),
                    s.color.clone(),
                    first,
                )
            })
            .collect();
        (
            list,
            b.settings
                .str("defaultSpaceId")
                .unwrap_or_default()
                .to_owned(),
        )
    };
    let picker = {
        let host = host.clone();
        kit::pop_up_control(
            "default-space",
            Setting::DefaultSpaceId.title(),
            kit::choices(list.iter().map(|(id, name, ..)| (id.clone(), name.clone()))),
            &default,
            roles,
            move |id, cx| {
                if host.store(cx).spaces.contains_key(id) {
                    host.edit(cx, |b| b.set_default_space(id));
                }
            },
        )
        .into_any_element()
    };
    let ids: Vec<String> = list.iter().map(|(id, ..)| id.clone()).collect();
    view.space_reorder.follow(&ids);
    let now = bay_widgets::clock::now();
    let rows: Vec<(bool, AnyElement)> = list
        .iter()
        .enumerate()
        .map(|(index, (id, name, icon, colour, theme_colour))| {
            let is_default = *id == default;
            let (open_id, menu_id, menu_host) = (id.clone(), id.clone(), host.clone());
            let press_id = id.clone();
            let lifted = view.space_reorder.lifted(id);
            let offset = view.space_reorder.offset(id, now) as f32;
            crate::motion_probe::record(
                &format!("space-offset-{id}"),
                offset,
                0,
                cx.reduce_motion(),
            );
            let row = div()
                .id(SharedString::from(format!("space-row-{id}")))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(name.clone()))
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(focus_ring(Ring::Within(corner::CONTROL), roles))
                .relative()
                .top(px(offset))
                .child(crate::controls::probe(format!("space-row-{id}")))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                        this.space_reorder
                            .press(&press_id, f64::from(f32::from(event.position.y)));
                    }),
                )
                .h(px(
                    SPACE_ROW - if index == 0 { 0. } else { 1. } + if lifted { 2. } else { 0. }
                ))
                .when(lifted, |d| {
                    d.rounded(px(corner::CONTROL))
                        .border(px(1.))
                        .border_color(ink(roles.group_edge))
                        .bg(ink(roles.panel))
                })
                .px(px(gap::ROW))
                .flex()
                .items_center()
                .gap(px(gap::ITEM))
                .when(!lifted, |d| d.hover(|d| d.bg(ink(roles.hovered))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.space_reorder.suppress_click {
                        return;
                    }
                    this.nav.go("spaces", Some(&open_id));
                    cx.notify();
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |_, _, window, cx| {
                        let only = menu_host.store(cx).space_order.len() <= 1;
                        let items = [
                            bay_widgets::MenuItem::action("details", "Show Space Details"),
                            bay_widgets::MenuItem::action("default", "Make Default Space")
                                .enabled(!is_default),
                            bay_widgets::MenuItem::separator(),
                            bay_widgets::MenuItem::action("delete", "Delete Space…").enabled(!only),
                        ];
                        let this = cx.weak_entity();
                        let menu_id = menu_id.clone();
                        bay_platform::menus::show(window, items.into(), cx, move |answer, cx| {
                            let Ok(choice) = answer else { return };
                            let _ = this.update(cx, |this, cx| {
                                if !this.host.store(cx).spaces.contains_key(&menu_id) {
                                    return;
                                };
                                match choice.as_deref() {
                                    Some("details") => this.nav.go("spaces", Some(&menu_id)),
                                    Some("default") => {
                                        this.host.edit(cx, |b| b.set_default_space(&menu_id))
                                    }
                                    Some("delete") => {
                                        this.host.delete_space(&menu_id, cx);
                                    }
                                    _ => {}
                                }
                                cx.notify();
                            });
                        });
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .id(SharedString::from(format!("space-handle-{id}")))
                        .tooltip(bay_widgets::tooltip("Drag to reorder"))
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new("line.3.horizontal")
                                .size(11.)
                                .color(ink(roles.text_faint)),
                        ),
                )
                .child(kit::space_badge(
                    name,
                    colour,
                    theme_colour.as_deref(),
                    icon.as_deref(),
                    26.,
                ))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(
                            text_in(TextRole::Body, roles.text)
                                .child(SharedString::from(name.clone())),
                        )
                        .when(is_default, |d| {
                            d.child(text_in(TextRole::Support, roles.text_second).child("Default"))
                        }),
                )
                .child(
                    centered().w(px(12.)).h(px(14.)).child(
                        Icon::new("chevron.right")
                            .size(TextRole::Badge.size())
                            .weight(600)
                            .color(ink(roles.text_faint)),
                    ),
                )
                .into_any_element();
            (
                lifted,
                if lifted {
                    gpui::deferred(row).with_priority(1).into_any_element()
                } else {
                    row
                },
            )
        })
        .collect();
    let create = kit::button(
        "space-create",
        "Create Space",
        kit::Kind::Normal,
        true,
        roles,
    )
    .icon("plus")
    .on_click({
        let host = host.clone();
        move |_, _, cx| host.edit_space("", false, cx)
    })
    .into_any_element();
    let separate = host.store(cx).one_window_per_space();
    let mut out = vec![
        kit::header(
            roles,
            "Your spaces",
            Some("Each has its own tabs, history and sign-ins. Drag to reorder."),
            Some(create),
        ),
        space_list(roles, rows),
        next_group(
            roles,
            vec![
                row(
                    roles,
                    Setting::DefaultSpaceId,
                    Some(if separate {
                        "Bay opens with it when no window is open."
                    } else {
                        "New windows open with it."
                    }),
                    Some(picker),
                ),
                setting_toggle(
                    &host,
                    roles,
                    "oneWindowPerSpace",
                    Setting::OneWindowPerSpace,
                    Some(
                        "Each window keeps to one space. Switching spaces brings that space’s window forward.",
                    ),
                    cx,
                ),
            ],
        ),
    ];
    out.extend(host.sections(Place::Sync, view, roles, cx));
    out.push(section_header(roles, "From other services", None));
    out.push(group(
        roles,
        vec![page_row(
            roles,
            "liveFolders",
            Some("Pull requests and documents, kept up to date in the sidebar."),
            host.page_value("liveFolders", cx),
            cx,
        )],
    ));
    out
}

const SPACE_CLEAN_UP: [(&str, &str); 6] = [
    ("app", "Same as other spaces"),
    ("12", "After 12 hours"),
    ("24", "After 24 hours"),
    ("168", "After 7 days"),
    ("720", "After 30 days"),
    ("never", "Never"),
];

/// A space's details (SpaceDetailsPane): its name, colour and roles, its clean-up time, and making it the default
/// or deleting it.
pub(super) fn space_details(
    view: &SettingsWindow,
    space: &str,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let Some(profile) = host.store(cx).spaces.get(space).cloned() else {
        return vec![
            Notice::empty("square.stack.fill", "This space is gone", roles).into_any_element(),
        ];
    };
    let (is_default, only) = {
        let b = host.store(cx);
        (
            b.settings.str("defaultSpaceId") == Some(space),
            b.space_order.len() <= 1,
        )
    };
    let space_owned = space.to_owned();
    let custom_theme = profile.theme.clone().flatten();
    let swatches = bay_theme::look::SPACE_COLORS
        .iter()
        .filter(|(id, _, _)| *id == "plum")
        .chain(
            bay_theme::look::SPACE_COLORS
                .iter()
                .filter(|(id, _, _)| *id != "plum"),
        )
        .map(|(id, name, swatch)| {
            let chosen = custom_theme.is_none() && profile.color == *id;
            let (host, space, id) = (host.clone(), space_owned.clone(), (*id).to_owned());
            div()
                .id(SharedString::from(format!("swatch-{id}")))
                .role(gpui::Role::RadioButton)
                .aria_label(*name)
                .aria_toggled(chosen.into())
                .tooltip(bay_widgets::tooltip(*name))
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(focus_ring(Ring::Around(10.), roles))
                .size(px(20.))
                .rounded_full()
                .p(px(2.))
                .border(px(2.))
                .when(chosen, |d| d.border_color(color(swatch)))
                .on_click(move |_, _, cx| {
                    let (space, id) = (space.clone(), id.clone());
                    host.edit(cx, |b| {
                        b.update_space(
                            &space,
                            bay_state::store::SpacePatch {
                                color: Some(id),
                                theme: Some(None),
                                ..Default::default()
                            },
                        )
                    })
                })
                .child(div().size_full().rounded_full().bg(color(swatch)))
        });
    use bay_state::store::CleanupPolicy;
    let clean_up = match profile.cleanup_policy() {
        CleanupPolicy::Inherit => "app".to_owned(),
        CleanupPolicy::Never => "never".to_owned(),
        CleanupPolicy::AfterHours(h) => h.get().to_string(),
    };
    let name_field = view
        .space_name
        .as_ref()
        .filter(|(id, _)| id == space)
        .map(|(_, f)| f.clone());
    let patch = |patch: bay_state::store::SpacePatch| {
        let (host, space) = (host.clone(), space_owned.clone());
        move |cx: &mut gpui::App| {
            let (space, patch) = (space.clone(), patch.clone());
            host.edit(cx, |b| b.update_space(&space, patch))
        }
    };
    let remove_theme = patch(bay_state::store::SpacePatch {
        theme: Some(None),
        ..Default::default()
    });
    vec![
        first(div())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(gap::ITEM))
            .child(
                div()
                    .id("space-detail-icon")
                    .role(gpui::Role::Button)
                    .aria_label("Change Icon")
                    .focusable()
                    .tab_stop(true)
                    .keyboard_click_on_key_down()
                    .on_focus_visible_paint(focus_ring(Ring::Around(32.), roles))
                    .tooltip(bay_widgets::tooltip("Change Icon"))
                    .on_click(cx.listener({
                        let space = space_owned.clone();
                        move |this, _, window, cx| this.toggle_icon_grid(&space, window, cx)
                    }))
                    .child(kit::space_badge(
                        &profile.name,
                        &profile.color,
                        custom_theme
                            .as_ref()
                            .and_then(|t| t.colors.first())
                            .map(String::as_str),
                        profile.icon.as_deref(),
                        64.,
                    )),
            )
            .child(
                text_in(TextRole::Support, roles.text_second).child(SharedString::from(
                    bay_runtime::settings_panes::spaces::stats(host.store(cx), space),
                )),
            )
            .into_any_element(),
        section_header(roles, "Name and look", None),
        group(
            roles,
            vec![
                row(
                    roles,
                    "Name",
                    None,
                    name_field.map(|field| field_box(roles, &field, Some(220.))),
                ),
                {
                    let picking = view.icon_grid.as_ref().is_some_and(|(id, _)| id == space);
                    let grid = view
                        .icon_grid
                        .as_ref()
                        .filter(|(id, _)| id == space)
                        .map(|(_, g)| g.clone());
                    let icon_row = row(
                        roles,
                        "Icon",
                        Some(&bay_runtime::space_icons::space_icon_title(
                            profile.icon.as_deref(),
                        )),
                        Some(
                            kit::button(
                                "space-icon",
                                if picking { "Done" } else { "Change…" },
                                kit::Kind::Normal,
                                true,
                                roles,
                            )
                            .on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, window, cx| this.toggle_icon_grid(&space, window, cx)
                            }))
                            .into_any_element(),
                        ),
                    );
                    div()
                        .flex()
                        .flex_col()
                        .child(icon_row)
                        .when_some(grid, |d, grid| {
                            d.child(div().p(px(gap::ROW)).flex().justify_center().child(grid))
                        })
                        .into_any_element()
                },
                row(
                    roles,
                    "Theme color",
                    Some("Tints this space’s windows and New Tab page."),
                    Some(
                        div()
                            .flex()
                            .gap(px(gap::LABEL))
                            .children(swatches)
                            .into_any_element(),
                    ),
                ),
                row(
                    roles,
                    "Custom theme",
                    Some(&match &custom_theme {
                        Some(t) => format!(
                            "{} color{}, its own intensity and grain.",
                            t.colors.len(),
                            if t.colors.len() == 1 { "" } else { "s" }
                        ),
                        None => "Your own colors, intensity and grain.".to_owned(),
                    }),
                    Some(
                        div()
                            .flex()
                            .gap(px(gap::SMALL))
                            .when(custom_theme.is_some(), |d| {
                                d.child(
                                    kit::button(
                                        "theme-remove",
                                        "Remove",
                                        kit::Kind::Normal,
                                        true,
                                        roles,
                                    )
                                    .on_click(move |_, _, cx| remove_theme(cx)),
                                )
                            })
                            .child(
                                kit::button(
                                    "theme-edit",
                                    if custom_theme.is_some() {
                                        "Edit…"
                                    } else {
                                        "Customize…"
                                    },
                                    kit::Kind::Normal,
                                    true,
                                    roles,
                                )
                                .on_click({
                                    let (host, space) = (host.clone(), space_owned.clone());
                                    move |_, _, cx| host.edit_space(&space, true, cx)
                                }),
                            )
                            .into_any_element(),
                    ),
                ),
            ],
        ),
        section_header(roles, "Tabs", None),
        group(
            roles,
            vec![{
                let (host, space) = (host.clone(), space_owned.clone());
                pop_up_row(
                    roles,
                    "Clean up tabs I haven’t used in",
                    Some(
                        "Pinned, kept, grouped and playing tabs stay. Find closed ones under Recently Cleaned.",
                    ),
                    &SPACE_CLEAN_UP,
                    &clean_up,
                    move |v, cx| {
                        let hours = match v {
                            "app" => Some(CleanupPolicy::Inherit),
                            "never" => Some(CleanupPolicy::Never),
                            n => n
                                .parse()
                                .ok()
                                .and_then(|h| CleanupPolicy::after_hours(h).ok()),
                        };
                        let space = space.clone();
                        host.edit(cx, |b| {
                            b.update_space(
                                &space,
                                bay_state::store::SpacePatch {
                                    clean_up_after_hours: hours,
                                    ..Default::default()
                                },
                            )
                        })
                    },
                )
            }],
        ),
        section_header(roles, "This space", None),
        group(
            roles,
            vec![
                row(
                    roles,
                    "Make it the default space",
                    Some(if is_default {
                        "New windows already open with this space."
                    } else {
                        "Open new windows with this space."
                    }),
                    Some(
                        kit::button(
                            "space-default",
                            "Make Default",
                            kit::Kind::Normal,
                            !is_default,
                            roles,
                        )
                        .on_click({
                            let (host, space) = (host.clone(), space_owned.clone());
                            move |_, _, cx| host.edit(cx, |b| b.set_default_space(&space))
                        })
                        .into_any_element(),
                    ),
                ),
                row(
                    roles,
                    "Clear browsing data",
                    Some("History, cookies, site data and cached files for this space."),
                    Some(
                        kit::button("space-clear", "Clear…", kit::Kind::Normal, true, roles)
                            .on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, _, cx| this.open_clear(&space, cx)
                            }))
                            .into_any_element(),
                    ),
                ),
                row(
                    roles,
                    "Delete this space",
                    Some(if only {
                        "You can’t delete your only space."
                    } else {
                        "Removes its tabs, history, bookmarks, passwords, extensions and site data."
                    }),
                    Some(
                        kit::button(
                            "space-delete",
                            "Delete…",
                            kit::Kind::Destructive,
                            !only,
                            roles,
                        )
                        .on_click(cx.listener({
                            let space = space_owned.clone();
                            move |this, _, _, cx| this.host.delete_space(&space, cx)
                        }))
                        .into_any_element(),
                    ),
                ),
            ],
        ),
    ]
}

/// A row including its separator (PROFILE_ROW_HEIGHT).
const SPACE_ROW: f32 = 46.;

/// The spaces' box (SpaceList): a group whose rows can be dragged past its edge, a line between rows.
fn space_list(roles: &Roles, rows: Vec<(bool, AnyElement)>) -> AnyElement {
    div()
        .rounded(px(corner::CARD))
        .bg(ink(roles.group))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .children(
            rows.into_iter()
                .enumerate()
                .flat_map(move |(i, (lifted, row))| {
                    let line = (i > 0 && !lifted).then(|| {
                        div()
                            .h(px(1.))
                            .mx(px(gap::ROW))
                            .bg(ink(roles.separator))
                            .into_any_element()
                    });
                    line.into_iter().chain([row])
                }),
        )
        .into_any_element()
}

/// Tracks only events delivered to this Settings window, including a release outside the list. Window mouse
/// listeners may only be added while painting, so a canvas registers them each frame the list is shown.
pub fn drag_events(
    view: &mut SettingsWindow,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    if view.nav.pane != "spaces" || view.nav.space_id.is_some() {
        return None;
    }
    if view.space_reorder.moving(bay_widgets::clock::now()) {
        cx.on_next_frame(window, |_, _, cx| cx.notify());
    }
    let this = cx.entity().downgrade();
    let listeners = gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let moved = this.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Capture
                    || event.pressed_button != Some(gpui::MouseButton::Left)
                {
                    return;
                }
                let reduced = cx.reduce_motion();
                let _ = moved.update(cx, |view, cx| {
                    let crossed = view.space_reorder.move_to(
                        f64::from(f32::from(event.position.y)),
                        bay_widgets::clock::now(),
                        reduced,
                    );
                    if crossed && std::env::var_os("BAY_BACKGROUND").is_none() {
                        bay_platform::desktop::haptic("alignment");
                    }
                    cx.notify();
                });
            });
            let released = this.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Capture || event.button != gpui::MouseButton::Left
                {
                    return;
                }
                let reduced = cx.reduce_motion();
                let _ = released.update(cx, |view, cx| {
                    if let Some(order) =
                        view.space_reorder
                            .end(true, bay_widgets::clock::now(), reduced)
                    {
                        view.host.edit(cx, |b| b.reorder_spaces(&order));
                    }
                    cx.notify();
                });
            });
        },
    )
    .absolute()
    .size_0();
    Some(listeners.into_any_element())
}
