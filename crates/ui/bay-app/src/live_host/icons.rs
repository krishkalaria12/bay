//! A live folder's icon picker, using the same searchable emoji and symbol grid as Spaces.

use bay_live::store::FolderPatch;
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{AnyElement, App, AppContext, Context, Entity, MouseButton, div, prelude::*, px};

use crate::app::Shell;
use crate::icon_grid::{IconChosen, IconGrid};
use crate::window::BrowserWindow;

pub fn open(shell: &Entity<Shell>, window_id: &str, folder: &str, cx: &mut App) {
    let Some((handle, view)) = shell.read(cx).window_view(window_id, cx) else {
        return;
    };
    let (folder, shell, window_id) = (folder.to_owned(), shell.clone(), window_id.to_owned());
    let _ = cx.update_window(handle, move |_, window, cx| {
        let _ = view.update(cx, |view, cx| {
            let current =
                crate::live::read(|s| s.folders.get(&folder).and_then(|f| f.icon.clone()));
            let grid = cx.new(|cx| {
                IconGrid::new(
                    shell,
                    Some(window_id),
                    &bay_runtime::space_icons::SPACE_SYMBOLS,
                    current,
                    (12, 30., 5),
                    false,
                    window,
                    cx,
                )
            });
            cx.subscribe_in(
                &grid,
                window,
                move |view, _, chosen: &IconChosen, window, cx| {
                    crate::live::update_folder(
                        &folder,
                        FolderPatch {
                            icon: Some(Some(chosen.0.clone())),
                            ..Default::default()
                        },
                        cx,
                    );
                    close(view, window, cx);
                },
            )
            .detach();
            view.live_icon = Some(grid.clone());
            grid.update(cx, |grid, cx| grid.focus_search(window, cx));
            cx.notify();
        });
    });
}

fn close(view: &mut BrowserWindow, window: &mut gpui::Window, cx: &mut Context<BrowserWindow>) {
    view.live_icon = None;
    window.focus(&view.focus_handle_for_page(cx), cx);
    cx.notify();
}

pub fn choose(shell: &Entity<Shell>, window: &str, icon: &str, cx: &mut App) {
    let grid = shell
        .read(cx)
        .window_view(window, cx)
        .and_then(|(_, v)| v.upgrade())
        .and_then(|v| v.read(cx).live_icon.clone());
    if let Some(grid) = grid {
        grid.update(cx, |grid, cx| grid.choose(icon.to_owned(), cx));
    }
}

pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let grid = view.live_icon.clone()?;
    Some(
        div()
            .absolute()
            .inset_0()
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    close(view, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(div().absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| close(view, window, cx)),
            ))
            .child(
                div()
                    .id("live-icon-picker")
                    .absolute()
                    .left(px(20.))
                    .bottom(px(50.))
                    .w(px(388.))
                    .p(px(12.))
                    .rounded(px(12.))
                    .bg(color(&theme.panel))
                    .border(px(0.5))
                    .border_color(color(&theme.panel_border))
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(grid),
            )
            .into_any_element(),
    )
}
