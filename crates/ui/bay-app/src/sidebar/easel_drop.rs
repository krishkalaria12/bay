//! Temporary Easel destinations. A drop copies content without dispatching any
//! tab placement, activation or navigation command.
use super::{SidebarDrag, drag_motion, tab_title};
use crate::{library, window::BrowserWindow};
use bay_host::Toast;
use bay_parts::image_drag::{ImageDrag, dragging_image};
use bay_runtime::{
    easel::geometry::safe_url,
    library::lists::{easels_shown, public_window},
    sidebar::DragSource,
};
use bay_state::{Browser, model::Tab, store::is_incognito_space};
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, TextRole, corner};
use bay_widgets::Icon;
use bay_widgets::ui::{ink, shadow, text};
use gpui::{AnyElement, App, Context, Role, SharedString, Window, div, prelude::*, px};

fn web_tab<'a>(b: &'a Browser, source: &DragSource) -> Option<&'a Tab> {
    let DragSource::Tabs {
        ids, split: false, ..
    } = source
    else {
        return None;
    };
    let [id] = ids.as_slice() else { return None };
    let tab = b.tabs.get(id)?;
    if is_incognito_space(&tab.space_id) {
        return None;
    }
    safe_url(tab.destination())?;
    Some(tab)
}

/// Reserve room below the tab list so every reorder target remains reachable.
pub(super) fn for_tab(
    view: &BrowserWindow,
    theme: &Theme,
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> Option<(f32, AnyElement)> {
    if !cx.has_active_drag() {
        return None;
    }
    web_tab(&view.shell.read(cx).store, view.sidebar.drag.source()?)?;
    panel(view, theme, window, cx)
}

/// The Library can itself occupy the sidebar. Draw above it without switching
/// sections or resizing the active page, including when the sidebar is hidden.
pub(crate) fn for_image(
    view: &BrowserWindow,
    theme: &Theme,
    width: f32,
    right: bool,
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    if !dragging_image(window, cx) {
        return None;
    }
    let (height, panel) = panel(view, theme, window, cx)?;
    Some(
        div()
            .absolute()
            .bottom(px(8.))
            .w(px(width))
            .h(px(height))
            .when(right, |d| d.right_0())
            .when(!right, |d| d.left_0())
            .child(panel)
            .into_any_element(),
    )
}

fn panel(
    view: &BrowserWindow,
    theme: &Theme,
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> Option<(f32, AnyElement)> {
    if !public_window(&view.shell.read(cx).store, &view.id) {
        return None;
    }
    library::start(cx);
    let docs = easels_shown(&library::state(cx)?.data, "");
    if docs.is_empty() {
        return None;
    }
    let height =
        (36. + 34. * docs.len() as f32).min(f32::from(window.viewport_size().height) * 0.35);
    let roles = theme.roles(Ground::Panel);
    let accent = ink(roles.accent);
    let highlight = accent.opacity(0.18);
    let rows = docs.into_iter().map(|doc| {
        let id = doc.id.clone();
        let image_id = id.clone();
        let title = if doc.title.is_empty() {
            "Untitled Easel"
        } else {
            &doc.title
        };
        div()
            .id(SharedString::from(format!("easel-drop:{id}")))
            .role(Role::Button)
            .aria_label(SharedString::from(format!("Add to {title}")))
            .h(px(34.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .rounded(px(corner::CONTROL))
            .border_1()
            .border_color(gpui::transparent_black())
            .drag_over::<ImageDrag>(move |s, _, _, _| s.bg(highlight).border_color(accent))
            .drag_over::<SidebarDrag>(move |s, _, _, _| s.bg(highlight).border_color(accent))
            .on_drop(cx.listener(move |view, drag: &ImageDrag, _, cx| {
                drop_image(view, drag, &image_id, cx);
            }))
            .on_drop(cx.listener(move |view, drag: &SidebarDrag, _, cx| {
                drop_tab(view, drag, &id, cx);
            }))
            .child(Icon::new("scribble.variable").size(15.).color(accent))
            .child(
                text(TextRole::Body, roles.text, title.to_owned())
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
    });
    let panel = div()
        .id("easel-destinations")
        .on_drag_move::<SidebarDrag>(cx.listener(
            |view, event: &gpui::DragMoveEvent<SidebarDrag>, _, cx| {
                drag_motion::over_easels(view, event.bounds.contains(&event.event.position), cx);
            },
        ))
        .mx(px(7.))
        .h_full()
        .flex()
        .flex_col()
        .p(px(5.))
        .rounded(px(corner::CARD))
        .bg(ink(roles.panel))
        .shadow(shadow(Depth::Floating, roles.dark))
        .occlude()
        .border_1()
        .border_color(ink(roles.panel_edge))
        .child(
            div()
                .flex_none()
                .h(px(24.))
                .px(px(9.))
                .flex()
                .items_center()
                .child(text(TextRole::Section, roles.text_second, "Add to Easel")),
        )
        .child(
            div()
                .id("easel-destinations-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rows),
        );
    Some((height, panel.into_any_element()))
}

fn drop_image(view: &BrowserWindow, drag: &ImageDrag, id: &str, cx: &mut App) {
    let b = &view.shell.read(cx).store;
    if !public_window(b, &view.id) {
        return;
    }
    let saved = match drag {
        ImageDrag::Media(media) => {
            let (item, at) = (b.new_id("item"), b.now());
            library::save_drop(cx, |data| {
                data.media
                    .get(media)
                    .is_some_and(|m| std::path::Path::new(&m.path).is_file())
                    && data.add_media_to_easel(id, media, item, at)
            })
        }
        ImageDrag::Capture {
            tab,
            generation,
            path,
        } => crate::capture::drop_preview(
            &crate::capture_host::host(&view.shell),
            tab,
            *generation,
            path,
            cx,
            |name, source, cx| {
                view.shell.update(cx, |shell, cx| {
                    library::drop_picture(&shell.store, id, path, name, source, cx)
                })
            },
        ),
    };
    report(&view.id, id, saved, "easel_image_drop", cx);
}

fn drop_tab(view: &mut BrowserWindow, drag: &SidebarDrag, id: &str, cx: &mut App) {
    drag_motion::finish_in_strip(view);
    let b = &view.shell.read(cx).store;
    if drag.window_id != view.id || !public_window(b, &view.id) {
        return;
    }
    let Some(tab) = web_tab(b, &drag.source) else {
        return;
    };
    let (url, title) = (tab.destination().to_owned(), tab_title(tab));
    let (item, at) = (b.new_id("item"), b.now());
    let saved = library::save_drop(cx, |data| {
        data.add_link_to_easel(id, &url, &title, item, at)
    });
    report(&view.id, id, saved, "easel_link_drop", cx);
}

fn report(window: &str, id: &str, saved: bool, action: &str, cx: &mut App) {
    let toast = if saved {
        crate::telemetry::record("browser_action", serde_json::json!({"action": action}));
        let title = library::state(cx)
            .and_then(|s| s.data.easels.get(id))
            .map(|e| e.title.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled Easel");
        Toast::new("scribble.variable", format!("Added to {title}"))
    } else {
        Toast::new("scribble.variable", "Couldn’t Add to Easel")
    };
    crate::toast::show(cx, window, toast);
}
