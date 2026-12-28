//! Inspect and exercise a panel supplied by the browser window.
use super::{SpacePanel, Step};
use gpui::{App, Entity, Window};
use serde_json::{Value, json};

pub fn describe(panel: &Entity<SpacePanel>, cx: &App) -> Value {
    let panel = panel.read(cx);
    let bounds = panel.bounds.get();
    json!({"step":format!("{:?}",panel.step),"name":panel.name.read(cx).text(),"icon":panel.icon,"lookOnly":panel.look_only,
        "back":panel.back,"closing":panel.closing,"stepVersion":panel.step_version,"shared":panel.shared,"take":panel.take.is_some(),
        "look":{"color":panel.look.color,"theme":panel.look.theme,"followSite":panel.look.follow_site},
        "controls":bay_widgets::motion_probe::frames(),
        "bounds":[f32::from(bounds.origin.x),f32::from(bounds.origin.y),f32::from(bounds.size.width),f32::from(bounds.size.height)]})
}

pub fn run(request: &Value, panel: &Entity<SpacePanel>, window: &mut Window, cx: &mut App) {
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
            panel.take = take
                .then(|| panel.host.store(cx).active_tab_id(&panel.window_id, None))
                .flatten();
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
}
