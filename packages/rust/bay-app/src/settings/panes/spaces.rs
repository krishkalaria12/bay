//! Settings › Spaces and a space's details (components/settings/panes/Spaces.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::app::update_store;
use crate::pages::button;
use crate::prompts::{ConfirmOptions, SETTINGS, when_confirmed_in};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, not_yet, pop_up_row, row, section_header};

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

/// Delete Space… (deleteSpace): asks first; the store queues its engine data for deletion. The space's own page goes
/// back to the list.
fn delete_space(view: &SettingsWindow, space: &str, cx: &mut Context<SettingsWindow>) {
    let name = {
        let b = &view.shell.read(cx).store;
        if b.space_order.len() <= 1 {
            return;
        }
        b.spaces
            .get(space)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    };
    let space = space.to_owned();
    if view.shell.read(cx).store.engine_profile(&space).is_empty() {
        super::data::ask(
            view,
            "nn_extensions_list",
            "",
            serde_json::json!({}),
            cx,
            move |_, answer, cx| {
                let note =
                    match bay_runtime::settings_panes::extensions::Extension::parse_list(&answer) {
                        Some(list) => {
                            let names = list
                                .into_iter()
                                .filter(|e| e.may_modify)
                                .map(|e| e.name)
                                .collect::<Vec<_>>();
                            if names.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    " Its extensions ({}) stay installed on this Mac, turned off.",
                                    names.join(", ")
                                )
                            }
                        }
                        None => {
                            " Its extensions stay installed on this Mac, turned off.".to_owned()
                        }
                    };
                confirm_delete(&space, &name, &note, cx);
            },
        );
    } else {
        confirm_delete(&space, &name, "", cx);
    }
}

fn confirm_delete(space: &str, name: &str, note: &str, cx: &mut Context<SettingsWindow>) {
    let options = ConfirmOptions::new(
        &format!("Delete \u{201c}{name}\u{201d}?"),
        &format!("Its tabs will be closed, and its cookies, passwords, extensions, bookmarks and history will be removed. This action cannot be undone.{note}"),
        "Delete Space",
    )
    .destructive()
    .within(SETTINGS);
    let space = space.to_owned();
    when_confirmed_in(options, cx, move |this, cx| {
        update_store(&this.shell, cx, |b| b.delete_space(&space));
        if this.nav.space_id.as_ref() == Some(&space) {
            this.nav.go("spaces", None);
        }
        cx.notify();
    });
}

/// Settings › Spaces (SpacesPane): the default space, and every space with its menu.
pub(super) fn spaces(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let form = form_colors(theme.dark);
    let (list, default) = {
        let b = &shell.read(cx).store;
        let list: Vec<(String, String, Option<String>)> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|s| (s.id.clone(), s.name.clone(), s.icon.clone()))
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
        .find(|(id, _, _)| *id == default)
        .map_or("", |(_, n, _)| n.as_str())
        .to_owned();
    let picker = {
        let (shell, list, default) = (shell.clone(), list.clone(), default.clone());
        crate::pages::pop_up("default-space", &default_name, 160., theme)
            .on_click(move |_, _, cx| {
                let items: Vec<bay_widgets::MenuItem> = list
                    .iter()
                    .map(|(id, name, _)| {
                        bay_widgets::MenuItem::action(id.clone(), name.clone())
                            .checked(*id == default)
                    })
                    .collect();
                if let Some(id) = bay_widgets::show_menu(&items) {
                    update_store(&shell, cx, |b| b.set_default_space(&id));
                }
            })
            .into_any_element()
    };
    let rows: Vec<AnyElement> = list
        .iter()
        .map(|(id, name, icon)| {
            let is_default = *id == default;
            let (open_id, menu_id, shell_menu) = (id.clone(), id.clone(), shell.clone());
            let drag = SpaceDrag {
                id: id.clone(),
                name: SharedString::from(name.clone()),
            };
            div()
                .id(SharedString::from(format!("space-row-{id}")))
                .on_drag(drag, |drag, _, _, cx| {
                    gpui::AppContext::new(cx, |_| SpaceGhost(drag.name.clone()))
                })
                .h(px(44.))
                .pl(px(8.))
                .pr(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .hover(|d| d.bg(color(form.selected)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav.go("spaces", Some(&open_id));
                    cx.notify();
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        let only = shell_menu.read(cx).store.space_order.len() <= 1;
                        let items = [
                            bay_widgets::MenuItem::action("details", "Show Space Details"),
                            bay_widgets::MenuItem::action("default", "Make Default Space")
                                .enabled(!is_default),
                            bay_widgets::MenuItem::separator(),
                            bay_widgets::MenuItem::action("delete", "Delete Space…").enabled(!only),
                        ];
                        match bay_widgets::show_menu(&items).as_deref() {
                            Some("details") => this.nav.go("spaces", Some(&menu_id)),
                            Some("default") => {
                                update_store(&shell_menu, cx, |b| b.set_default_space(&menu_id))
                            }
                            Some("delete") => {
                                delete_space(this, &menu_id, cx);
                            }
                            _ => {}
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .id(SharedString::from(format!("space-handle-{id}")))
                        .tooltip(bay_widgets::tooltip("Drag to reorder"))
                        .child(
                            Icon::new("line.3.horizontal")
                                .size(11.)
                                .color(color(&theme.text_tertiary)),
                        ),
                )
                .child(
                    div()
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::sidebar::space_glyph(
                            icon.as_deref(),
                            name,
                            15.,
                            theme,
                        )),
                )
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
                                    .text_size(px(11.5))
                                    .text_color(color(&theme.text_secondary))
                                    .child("Default"),
                            )
                        }),
                )
                .child(
                    Icon::new("chevron.right")
                        .size(11.)
                        .weight(600)
                        .color(color(&theme.text_tertiary)),
                )
                .into_any_element()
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
        div()
            .flex()
            .items_end()
            .child(div().flex_1().child(section_header(theme, "Spaces", Some("⌃1–⌃9 switch to the first nine."))))
            .child(div().mb(px(8.)).child(button("space-create", "Create Space", false, theme).on_click({
                let shell = shell.clone();
                move |_, _, cx| edit_space_in_window(&shell, "", false, cx)
            })))
            .into_any_element(),
        {
            let ids: Vec<String> = list.iter().map(|(id, _, _)| id.clone()).collect();
            let drop_at = view.space_drop;
            let line = color(form.accent);
            div()
                .id("space-list")
                .relative()
                .on_drag_move::<SpaceDrag>(cx.listener(|this, event: &gpui::DragMoveEvent<SpaceDrag>, _, cx| {
                    let pos = event.event.position;
                    let next = event.bounds.contains(&pos).then(|| {
                        let y = f32::from(pos.y - event.bounds.top());
                        (y / SPACE_ROW).round().max(0.) as usize
                    });
                    if this.space_drop != next {
                        this.space_drop = next;
                        cx.notify();
                    }
                }))
                .on_drop::<SpaceDrag>(cx.listener({
                    let ids = ids.clone();
                    move |this, drag: &SpaceDrag, _, cx| {
                        let Some(at) = this.space_drop.take() else {
                            return;
                        };
                        let order = bay_runtime::settings_nav::reordered(&ids, &drag.id, at);
                        update_store(&this.shell, cx, |b| b.reorder_spaces(&order));
                        cx.notify();
                    }
                }))
                .child(group(theme, rows))
                .when_some(drop_at, |d, at| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .right(px(8.))
                            .top(px(at as f32 * SPACE_ROW - 1.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(line),
                    )
                })
                .into_any_element()
        },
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
    let form = form_colors(theme.dark);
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
        .map(|(id, name, swatch)| {
            let chosen = custom_theme.is_none() && profile.color == *id;
            let (shell, space, id) = (shell.clone(), space_owned.clone(), (*id).to_owned());
            div()
                .id(SharedString::from(format!("swatch-{id}")))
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
                button("spaces-all", "All Spaces", false, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.nav.go("spaces", None);
                        cx.notify();
                    },
                )),
            )
            .into_any_element(),
        div()
            .mt(px(18.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(crate::sidebar::space_glyph(
                profile.icon.as_deref(),
                &profile.name,
                48.,
                theme,
            ))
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
                        div()
                            .w(px(220.))
                            .h(px(26.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .bg(color(form.field))
                            .border(px(1.))
                            .border_color(color(form.field_border))
                            .text_size(px(13.))
                            .child(div().flex_1().min_w_0().child(field))
                            .into_any_element()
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
                            d.child(div().pb(px(12.)).flex().justify_center().child(grid))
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
                            .gap(px(4.))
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
                        button("space-default", "Make Default", false, theme)
                            .when(is_default, |b| b.opacity(0.5))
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
                        button("space-delete", "Delete…", false, theme)
                            .text_color(color(form.destructive))
                            .when(only, |b| b.opacity(0.5))
                            .on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, _, cx| delete_space(this, &space, cx)
                            }))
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

/// A space row's height with the hairline above it.
const SPACE_ROW: f32 = 45.;

/// A space being dragged in Settings › Spaces.
#[derive(Clone)]
pub struct SpaceDrag {
    id: String,
    name: SharedString,
}

struct SpaceGhost(SharedString);

impl gpui::Render for SpaceGhost {
    fn render(&mut self, window: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        div()
            .h(px(40.))
            .w(px(260.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .bg(color(if dark { "#3A3A3C" } else { "#FFFFFF" }))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(color(if dark { "#FFFFFF" } else { "#1D1D1F" }))
            .child(self.0.clone())
    }
}
