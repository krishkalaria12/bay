//! Background checks for the panel's steps and controls.

use gpui::{App, Entity};
use serde_json::{Value, json};

use super::Step;
use crate::app::Shell;

pub fn describe(shell: &Shell, cx: &App) -> Value {
    let Some(window) = shell.store.resolve_window_id(None) else {
        return Value::Null;
    };
    let Some((_, view)) = shell.window_view(&window, cx) else {
        return Value::Null;
    };
    let Some(view) = view.upgrade() else {
        return Value::Null;
    };
    let Some(panel) = &view.read(cx).space_panel else {
        return Value::Null;
    };
    let panel = panel.read(cx);
    let bounds = panel.bounds.get();
    json!({"step":format!("{:?}",panel.step),"name":panel.name.read(cx).text(),"icon":panel.icon,"lookOnly":panel.look_only,
        "back":panel.back,"closing":panel.closing,"stepVersion":panel.step_version,"shared":panel.shared,"take":panel.take,
        "look":{"color":panel.look.color,"theme":panel.look.theme,"followSite":panel.look.follow_site},
        "controls":crate::motion::probe::frames(),
        "bounds":[f32::from(bounds.origin.x),f32::from(bounds.origin.y),f32::from(bounds.size.width),f32::from(bounds.size.height)]})
}

pub fn run(request: &Value, shell: &Entity<Shell>, cx: &mut App) {
    let Some(window) = shell
        .read(cx)
        .store
        .resolve_window_id(request["window"].as_str())
    else {
        return;
    };
    if let Some(kind) = request["open"].as_str() {
        shell.update(cx, |shell, cx| {
            let space = if kind == "look" {
                shell
                    .store
                    .windows
                    .get(&window)
                    .map(|w| w.space_id.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            shell.edit_space = Some((window.clone(), space, kind == "look"));
            shell.changed(cx);
        });
        return;
    }
    let Some((handle, view)) = shell.read(cx).window_view(&window, cx) else {
        return;
    };
    let Some(view) = view.upgrade() else {
        return;
    };
    let Some(panel) = view.read(cx).space_panel.clone() else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        panel.update(cx, |panel, cx| {
            if let Some(step) = request["go"].as_str() {
                let to = match step {
                    "start" => Step::Start,
                    "name" => Step::Name,
                    "look" => Step::Look,
                    "signins" => Step::SignIns,
                    _ => return,
                };
                panel.go(to, window, cx);
            }
            if let Some(name) = request["name"].as_str() {
                panel.name.update(cx, |field, cx| field.set_text(name, cx));
            }
            if let Some(take) = request["take"].as_bool() {
                panel.take = take;
            }
            if let Some(shared) = request["shared"].as_bool() {
                panel.shared = shared;
            }
            if let Some(picking) = request["pickingIcon"].as_bool() {
                panel.picking_icon = picking;
            }
            if let Some(icon) = request["icon"].as_str() {
                panel.icon = icon.to_owned();
            }
            if let Some(colors) = request["colors"].as_array() {
                panel.set_colors(
                    colors
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect(),
                    cx,
                );
            }
            if request.get("intensity").is_some() || request.get("grain").is_some() {
                panel.set_dial(request["intensity"].as_f64(), request["grain"].as_f64(), cx);
            }
            match request["do"].as_str() {
                Some("close") => panel.close(cx),
                Some("create") => panel.create(cx),
                _ => {}
            }
            cx.notify();
        });
    });
}
