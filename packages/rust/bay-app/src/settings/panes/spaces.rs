//! Settings › Spaces and a space's details (components/settings/panes/Spaces.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::app::update_store;
use crate::prompts::SETTINGS;
use crate::settings::SettingsWindow;
use crate::settings::controls::push_button as button;
use crate::settings::controls::{group, not_yet, pop_up_row, row, section_header};

type SpaceSummary = (String, String, Option<String>, String, Option<String>);

/// Opens the New Space panel, or a space's look, in the frontmost browser window (the editor shows there, on the
/// window it tints).
fn edit_space_in_window(
    shell: &gpui::Entity<crate::app::Shell>,
    space: &str,
    at_look: bool,
    cx: &mut gpui::App,
) {
    let space = space.to_owned();
    shell.update(cx, |shell, cx| {
        if let Some(w) = shell.store.resolve_window_id(None) {
            shell.edit_space = Some((w, space, at_look));
            cx.notify();
        }
    });
}

/// Settings › Spaces (SpacesPane): the default space, and every space with its menu.
pub(super) fn spaces(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let form = form_colors(theme.dark);
    let (list, default) = {
        let b = &shell.read(cx).store;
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
    let default_name = list
        .iter()
        .find(|(id, ..)| *id == default)
        .map_or("", |(_, n, ..)| n.as_str())
        .to_owned();
    let picker = {
        let (shell, list, default) = (shell.clone(), list.clone(), default.clone());
        crate::settings::controls::pop_up("default-space", &default_name, 160., theme)
            .on_click(move |_, window, cx| {
                let items: Vec<bay_widgets::MenuItem> = list
                    .iter()
                    .map(|(id, name, ..)| {
                        bay_widgets::MenuItem::action(id.clone(), name.clone())
                            .checked(*id == default)
                    })
                    .collect();
                let weak = shell.downgrade();
                crate::platform::menus::show(window, items, cx, move |answer, cx| {
                    let Ok(Some(id)) = answer else { return };
                    let Some(shell) = weak.upgrade() else { return };
                    if shell.read(cx).store.spaces.contains_key(&id) {
                        update_store(&shell, cx, |b| b.set_default_space(&id));
                    }
                });
            })
            .into_any_element()
    };
    let ids: Vec<String> = list.iter().map(|(id, ..)| id.clone()).collect();
    view.space_reorder.follow(&ids);
    let now = crate::motion::now();
    let rows: Vec<(bool, AnyElement)> = list
        .iter()
        .enumerate()
        .map(|(index, (id, name, icon, colour, theme_colour))| {
            let is_default = *id == default;
            let (open_id, menu_id, shell_menu) = (id.clone(), id.clone(), shell.clone());
            let press_id = id.clone();
            let lifted = view.space_reorder.lifted(id);
            let offset = view.space_reorder.offset(id, now) as f32;
            crate::settings::motion_probe::record(
                &format!("space-offset-{id}"),
                offset,
                0,
                cx.reduce_motion(),
            );
            let row = div()
                .id(SharedString::from(format!("space-row-{id}")))
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                .relative()
                .top(px(offset))
                .child(crate::settings::controls::probe(format!("space-row-{id}")))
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
                    d.rounded(px(8.))
                        .border(px(1.))
                        .border_color(color(form.group_border))
                        .bg(color(&theme.panel))
                })
                .pl(px(8.))
                .pr(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .when(!lifted, |d| d.hover(|d| d.bg(color(form.selected))))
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
                        let only = shell_menu.read(cx).store.space_order.len() <= 1;
                        let items = [
                            bay_widgets::MenuItem::action("details", "Show Space Details"),
                            bay_widgets::MenuItem::action("default", "Make Default Space")
                                .enabled(!is_default),
                            bay_widgets::MenuItem::separator(),
                            bay_widgets::MenuItem::action("delete", "Delete Space…").enabled(!only),
                        ];
                        let this = cx.weak_entity();
                        let menu_id = menu_id.clone();
                        crate::platform::menus::show(
                            window,
                            items.into(),
                            cx,
                            move |answer, cx| {
                                let Ok(choice) = answer else { return };
                                let _ = this.update(cx, |this, cx| {
                                    if !this.shell.read(cx).store.spaces.contains_key(&menu_id) {
                                        return;
                                    };
                                    match choice.as_deref() {
                                        Some("details") => this.nav.go("spaces", Some(&menu_id)),
                                        Some("default") => update_store(&this.shell, cx, |b| {
                                            b.set_default_space(&menu_id)
                                        }),
                                        Some("delete") => {
                                            crate::prompts::delete_space(
                                                &this.shell,
                                                SETTINGS,
                                                &menu_id,
                                                cx,
                                            );
                                        }
                                        _ => {}
                                    }
                                    cx.notify();
                                });
                            },
                        );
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
                                .color(color(&theme.text_tertiary)),
                        ),
                )
                .child(super::kit::space_badge(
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
                            div()
                                .text_size(px(13.))
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(name.clone())),
                        )
                        .when(is_default, |d| {
                            d.child(
                                div()
                                    .mt(px(2.))
                                    .text_size(px(11.5))
                                    .text_color(color(&theme.text_secondary))
                                    .child("Default"),
                            )
                        }),
                )
                .child(
                    div()
                        .w(px(12.))
                        .h(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new("chevron.right")
                                .size(11.)
                                .weight(600)
                                .color(color(&theme.text_tertiary)),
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
    vec![
        div()
            .mt(px(20.))
            .text_size(px(12.5))
            .line_height(px(17.))
            .text_color(color(&theme.text_secondary))
            .child("Each space has its own browsing profile, with separate tabs, pinned tabs, history, logins, cookies, passwords, extensions and bookmarks. Its icon and theme help you tell it apart.")
            .into_any_element(),
        section_header(theme, "New windows open with", None),
        group(theme, vec![row(theme, "Default space", Some("Used for new windows."), Some(picker))]),
        super::parts::header_with_action(
            theme,
            "Spaces",
            Some(crate::tokens::hint(
                "Drag to reorder. ⌃1–⌃9 switch to the first nine.",
                "Drag to reorder.",
            )),
            vec![crate::settings::controls::button("space-create", "Create Space", crate::settings::controls::ButtonKind::Default, Some("plus"), true, theme).on_click({
                let shell = shell.clone();
                move |_, _, cx| edit_space_in_window(&shell, "", false, cx)
            }).into_any_element()],
        ),
        space_list(theme, rows),
    ]
}

const SPACE_CLEAN_UP: [(&str, &str); 6] = [
    ("app", "Tabs setting"),
    ("12", "12 hours"),
    ("24", "24 hours"),
    ("168", "7 days"),
    ("720", "30 days"),
    ("never", "Never"),
];

/// A space's details (SpaceDetailsPane): its name, colour and theme, its clean-up time, and making it the default
/// or deleting it.
pub(super) fn space_details(
    view: &SettingsWindow,
    space: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let Some(profile) = shell.read(cx).store.spaces.get(space).cloned() else {
        return vec![not_yet(theme, "square.stack.fill", "This space is gone")];
    };
    let (is_default, only) = {
        let b = &shell.read(cx).store;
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
            let (shell, space, id) = (shell.clone(), space_owned.clone(), (*id).to_owned());
            div()
                .id(SharedString::from(format!("swatch-{id}")))
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                .size(px(20.))
                .rounded(px(10.))
                .p(px(2.))
                .border(px(2.))
                .border_color(if chosen {
                    color(swatch)
                } else {
                    color("#00000000")
                })
                .aria_label(*name)
                .on_click(move |_, _, cx| {
                    let (space, id) = (space.clone(), id.clone());
                    update_store(&shell, cx, |b| {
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
                .child(div().size_full().rounded(px(8.)).bg(color(swatch)))
        });
    let clean_up = match profile.clean_up_after_hours {
        None => "app".to_owned(),
        Some(None) => "never".to_owned(),
        Some(Some(h)) => format!("{}", h.0),
    };
    let name_field = view
        .space_name
        .as_ref()
        .filter(|(id, _)| id == space)
        .map(|(_, f)| f.clone());
    let patch = |patch: bay_state::store::SpacePatch| {
        let (shell, space) = (shell.clone(), space_owned.clone());
        move |cx: &mut gpui::App| {
            let (space, patch) = (space.clone(), patch.clone());
            update_store(&shell, cx, |b| b.update_space(&space, patch))
        }
    };
    let remove_theme = patch(bay_state::store::SpacePatch {
        theme: Some(None),
        ..Default::default()
    });
    vec![
        div()
            .mt(px(6.))
            .flex()
            .child(
                crate::settings::controls::button(
                    "spaces-all",
                    "All Spaces",
                    crate::settings::controls::ButtonKind::Link,
                    Some("chevron.left"),
                    true,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.nav.go("spaces", None);
                    cx.notify();
                })),
            )
            .into_any_element(),
        div()
            .mt(px(24.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .id("space-detail-icon")
                    .focusable()
                    .tab_stop(true)
                    .keyboard_click_on_key_down()
                    .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                    .tooltip(bay_widgets::tooltip("Change Icon"))
                    .on_click(cx.listener({
                        let space = space_owned.clone();
                        move |this, _, window, cx| this.toggle_icon_grid(&space, window, cx)
                    }))
                    .child(super::kit::space_badge(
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
                div()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(space_stats(
                        &shell.read(cx).store,
                        space,
                    ))),
            )
            .into_any_element(),
        section_header(theme, "Space", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Name",
                    None,
                    name_field.map(|field| {
                        crate::settings::controls::field_box(theme, &field, Some(220.))
                    }),
                ),
                {
                    let picking = view.icon_grid.as_ref().is_some_and(|(id, _)| id == space);
                    let grid = view
                        .icon_grid
                        .as_ref()
                        .filter(|(id, _)| id == space)
                        .map(|(_, g)| g.clone());
                    let icon_row = row(
                        theme,
                        "Icon",
                        Some(&crate::space_icons::space_icon_title(
                            profile.icon.as_deref(),
                        )),
                        Some(
                            button(
                                "space-icon",
                                if picking { "Done" } else { "Change…" },
                                false,
                                theme,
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
                            d.child(div().p(px(12.)).flex().justify_center().child(grid))
                        })
                        .into_any_element()
                },
                row(
                    theme,
                    "Theme colour",
                    Some("Tints this space's windows and New Tab page."),
                    Some(
                        div()
                            .flex()
                            .gap(px(7.))
                            .children(swatches)
                            .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Custom theme",
                    Some(&match &custom_theme {
                        Some(t) => format!(
                            "{} colour{}, its own intensity and grain.",
                            t.colors.len(),
                            if t.colors.len() == 1 { "" } else { "s" }
                        ),
                        None => "Your own colours, intensity and grain, as Arc's theme editor."
                            .to_owned(),
                    }),
                    Some(
                        div()
                            .flex()
                            .gap(px(8.))
                            .when(custom_theme.is_some(), |d| {
                                d.child(
                                    button("theme-remove", "Remove", false, theme)
                                        .on_click(move |_, _, cx| remove_theme(cx)),
                                )
                            })
                            .child(
                                button(
                                    "theme-edit",
                                    if custom_theme.is_some() {
                                        "Edit…"
                                    } else {
                                        "Customize…"
                                    },
                                    false,
                                    theme,
                                )
                                .on_click({
                                    let (shell, space) = (shell.clone(), space_owned.clone());
                                    move |_, _, cx| edit_space_in_window(&shell, &space, true, cx)
                                }),
                            )
                            .into_any_element(),
                    ),
                ),
            ],
        ),
        section_header(theme, "Tabs", None),
        group(
            theme,
            vec![{
                let (shell, space) = (shell.clone(), space_owned.clone());
                pop_up_row(
                    theme,
                    "Clean up tabs I haven't used in",
                    Some(
                        "Pinned, kept, grouped and playing tabs stay. Cleaned tabs are listed under Recently Cleaned.",
                    ),
                    &SPACE_CLEAN_UP,
                    &clean_up,
                    180.,
                    move |v, cx| {
                        let hours = match v {
                            "app" => None,
                            "never" => Some(None),
                            n => n.parse::<f64>().ok().map(Some),
                        };
                        let space = space.clone();
                        update_store(&shell, cx, |b| {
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
        section_header(theme, "Browsing Data", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Make Default Space",
                    Some(if is_default {
                        "New windows already open with this space."
                    } else {
                        "Open new windows with this space."
                    }),
                    Some(
                        crate::settings::controls::button(
                            "space-default",
                            "Make Default",
                            crate::settings::controls::ButtonKind::Default,
                            None,
                            !is_default,
                            theme,
                        )
                        .on_click({
                            let (shell, space) = (shell.clone(), space_owned.clone());
                            move |_, _, cx| {
                                if !is_default {
                                    update_store(&shell, cx, |b| b.set_default_space(&space));
                                }
                            }
                        })
                        .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Clear Browsing Data",
                    Some("History, cookies, site data and cached files for this space."),
                    Some(
                        button("space-clear", "Clear…", false, theme)
                            .on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, _, cx| this.open_clear(&space, cx)
                            }))
                            .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Delete Selected Space",
                    Some(if only {
                        "You can't delete your only space."
                    } else {
                        "Removes its tabs, history, bookmarks, passwords, extensions and site data."
                    }),
                    Some(
                        crate::settings::controls::button(
                            "space-delete",
                            "Delete…",
                            crate::settings::controls::ButtonKind::Destructive,
                            None,
                            !only,
                            theme,
                        )
                        .when(!only, |button| {
                            button.on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, _, cx| {
                                    crate::prompts::delete_space(&this.shell, SETTINGS, &space, cx)
                                }
                            }))
                        })
                        .into_any_element(),
                    ),
                ),
            ],
        ),
    ]
}

/// "120 pages in history · 8 bookmarks" (the space's details).
fn space_stats(b: &bay_state::Browser, space: &str) -> String {
    let pages = b.history.get(space).map_or(0, Vec::len);
    let bookmarks = b.bookmarks.roots.get(space).map_or(0, |r| {
        b.bookmarks.folder_links(&r.bar).len() + b.bookmarks.folder_links(&r.other).len()
    });
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    format!(
        "{} in history · {}",
        plural(pages, "page"),
        plural(bookmarks, "bookmark")
    )
}

/// A row including its separator (PROFILE_ROW_HEIGHT).
const SPACE_ROW: f32 = 46.;

/// The spaces' box (SpaceList): a group with a 10-point radius, a line between rows.
fn space_list(theme: &Theme, rows: Vec<(bool, AnyElement)>) -> AnyElement {
    let form = form_colors(theme.dark);
    div()
        .rounded(px(10.))
        .bg(color(form.group))
        .border(px(1.))
        .border_color(color(form.group_border))
        .children(
            rows.into_iter()
                .enumerate()
                .flat_map(move |(i, (lifted, row))| {
                    let line = (i > 0 && !lifted).then(|| {
                        div()
                            .h(px(1.))
                            .mx(px(12.))
                            .bg(color(form.separator))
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
    if view.space_reorder.moving(crate::motion::now()) {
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
                        crate::motion::now(),
                        reduced,
                    );
                    if crossed && std::env::var_os("BAY_BACKGROUND").is_none() {
                        crate::motion::haptic("alignment");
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
                    if let Some(order) = view.space_reorder.end(true, crate::motion::now(), reduced)
                    {
                        update_store(&view.shell, cx, |b| b.reorder_spaces(&order));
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
