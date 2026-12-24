//! Live capture pages on the canvas, clipped at their original viewport and resized with their item.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bay_platform::easel_live::LiveClip;
use bay_runtime::easel::editor::EaselEditor;
use bay_runtime::easel::geometry::is_live;
use bay_theme::design::{corner, space};
use bay_theme::surface::SurfaceLook;
use bay_widgets::ui::{Button, ButtonSize, Surface, picture_button};
use gpui::{AnyElement, App, NativeView, SharedString, Window, div, prelude::*, px};
use serde_json::json;

use crate::Host;

struct Clip {
    source: String,
    native: NativeView,
    _page: LiveClip,
}

#[derive(Default)]
pub struct Clips {
    pages: HashMap<String, Clip>,
    active: Rc<RefCell<Option<String>>>,
}

impl Clips {
    /// The pages where the canvas shows them; `look` is that of the tools over it.
    pub fn render(
        &mut self,
        editor: &EaselEditor,
        host: &Host,
        window_id: &str,
        look: &SurfaceLook,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let store = host.store(cx);
        let profiles = store.engine_profiles();
        let fallback = store
            .windows
            .get(window_id)
            .map(|w| store.engine_profile(&w.space_id))
            .unwrap_or_default();
        let mut wanted = HashSet::new();
        let mut views = Vec::new();
        for item in editor.items().iter().filter(|i| is_live(i)) {
            let Some(source) = &item.source else { continue };
            let Some(clip) = &source.clip else { continue };
            let profile = source.profile_id.as_ref().unwrap_or(&fallback);
            if !profiles.contains(profile) {
                continue;
            }
            let z = editor.zoom;
            let x = (item.x.0 - editor.viewport.x) * z;
            let y = (item.y.0 - editor.viewport.y) * z;
            let width = item.width.0 * z;
            let height = item.height.0 * z;
            if x > editor.size.0 || y > editor.size.1 || x + width < 0. || y + height < 0. {
                continue;
            }
            let spec = json!({"url":source.url, "profile":profile, "clip":clip, "viewportWidth":source.viewport_width, "viewportHeight":source.viewport_height});
            let key = spec.to_string();
            wanted.insert(item.id.clone());
            if self.pages.get(&item.id).is_some_and(|c| c.source != key) {
                self.pages.remove(&item.id);
            }
            if !self.pages.contains_key(&item.id) {
                let Some(page) = LiveClip::new(&spec) else {
                    continue;
                };
                // SAFETY: a new retained container, on the main thread, not yet in any view hierarchy.
                let Ok(native) = (unsafe { NativeView::new(page.view(), window, cx) }) else {
                    continue;
                };
                native.reserve_action::<bay_platform::PluginHostKey>();
                self.pages.insert(
                    item.id.clone(),
                    Clip {
                        source: key,
                        native,
                        _page: page,
                    },
                );
            }
            let Some(clip) = self.pages.get(&item.id) else {
                continue;
            };
            let active = self.active.borrow().as_ref() == Some(&item.id);
            let (activate, active_id) = (self.active.clone(), item.id.clone());
            let (easel_id, item_id) = (editor.document.id.clone(), item.id.clone());
            let pause = Button::new(
                SharedString::from(format!("live-pause-{}", item.id)),
                "Pause",
                &look.roles,
            )
            .size(ButtonSize::Small)
            .name("Pause Live Clip")
            .on_click(move |_, _, cx| {
                crate::library::keep_easel_edit(cx, |d| {
                    d.set_item_live(&easel_id, &item_id, false, super::now_ms())
                });
            });
            views.push(
                div()
                    .id(SharedString::from(format!("live-{}", item.id)))
                    .absolute()
                    .left(px(x as f32))
                    .top(px(y as f32))
                    .w(px(width as f32))
                    .h(px(height as f32))
                    .rounded(px(corner::MARK))
                    .overflow_hidden()
                    .child(clip.native.clone())
                    .when(!active, |d| {
                        let cover = div()
                            .id(SharedString::from(format!("live-activate-{}", item.id)))
                            .absolute()
                            .inset_0()
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            });
                        d.child(picture_button(
                            cover,
                            "Interact with Live Clip",
                            corner::MARK,
                            &look.roles,
                            move |_, _, cx| {
                                *activate.borrow_mut() = Some(active_id.clone());
                                cx.refresh_windows();
                            },
                        ))
                    })
                    .child(
                        div()
                            .absolute()
                            .right(px(space::TIGHT))
                            .top(px(space::TIGHT))
                            .child(
                                Surface::new("live-pause-surface", look)
                                    .child(div().p(px(space::TIGHT)).child(pause)),
                            ),
                    )
                    .into_any_element(),
            );
        }
        self.pages.retain(|id, _| wanted.contains(id));
        views
    }
}
