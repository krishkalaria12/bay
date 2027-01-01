//! State and frame-clock evidence for background-only overlay replays.

use std::time::Duration;

use bay_runtime::window_requests::WindowRequest;
use gpui::{App, AppContext, Entity, Global};
use serde_json::{Value, json};

use crate::app::Shell;

/// Opt-in event evidence for a background fixture whose native page stops answering.
pub fn native_event(event: Option<&crate::app::Inbound>, peek: bool) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    if !peek
        || !*ENABLED.get_or_init(|| {
            std::env::var_os("BAY_BACKGROUND").is_some()
                && std::env::var_os("BAY_DEV_OVERLAY_EVENTS").is_some()
        })
        || COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 100
    {
        return;
    }
    match event {
        Some(crate::app::Inbound::Page { token, name, .. }) => {
            eprintln!("bay-dev overlay: page {token} {name}")
        }
        Some(event) => eprintln!(
            "bay-dev overlay: inbound {:?}",
            std::mem::discriminant(event)
        ),
        None => eprintln!("bay-dev overlay: sync"),
    }
}

#[derive(Default)]
struct Evidence {
    snapshot: Value,
    trace: Vec<Value>,
    generation: u64,
}
impl Global for Evidence {}

fn snapshot(shell: &Entity<Shell>, id: &str, cx: &mut App) -> Value {
    let view = shell
        .read(cx)
        .window_view(id, cx)
        .and_then(|(_, view)| view.upgrade());
    json!({
        "at": crate::motion::now(), "reducedMotion": cx.reduce_motion(),
        "window": view.map(|view| view.read(cx).dev_overlay_state(cx)),
        "peek": crate::peek::describe(cx), "toast": crate::toast::describe(cx),
        "newMenu": crate::sidebar::new_menu::dev(shell, &json!({"window": id}), cx),
    })
}

fn input(shell: &Entity<Shell>, id: &str, event: gpui::PlatformInput, cx: &mut App) {
    let handle = shell.read(cx).window_view(id, cx).map(|w| w.0);
    if let Some(handle) = handle {
        let _ = cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx));
    }
}

/// `snapshot` samples after the shell's lease ends; `trace` records 400 ms at 16 ms intervals.
/// `reduceMotion` changes this test process alone. Read with a later request without `do`.
pub fn dev(shell: &Entity<Shell>, command: &Value, cx: &mut App) -> Value {
    if std::env::var_os("BAY_BACKGROUND").is_none() {
        return json!({"error":"background replay only"});
    }
    let id = command["window"].as_str().unwrap_or("w1").to_owned();
    match command["do"].as_str() {
        Some("reduceMotion") => cx.set_reduce_motion(command["value"] == true),
        Some("switcherNative") => {
            return crate::platform::services::ask(
                crate::platform::services::Verb::SwitcherFixture,
                command,
            );
        }
        Some("modifiers") => {
            let shell = shell.clone();
            let modifiers = gpui::Modifiers {
                control: command["control"] == true,
                shift: command["shift"] == true,
                alt: command["alt"] == true,
                platform: command["platform"] == true,
                ..Default::default()
            };
            cx.defer(move |cx| {
                input(
                    &shell,
                    &id,
                    gpui::PlatformInput::ModifiersChanged(gpui::ModifiersChangedEvent {
                        modifiers,
                        capslock: Default::default(),
                    }),
                    cx,
                )
            });
        }
        Some("resign") => {
            let shell = shell.clone();
            cx.defer(move |cx| crate::window::app_resigned(&shell, cx));
        }
        Some("snapshot") => {
            let shell = shell.clone();
            cx.defer(move |cx| {
                let value = snapshot(&shell, &id, cx);
                cx.default_global::<Evidence>().snapshot = value;
            });
        }
        Some("trace") | Some("newMenuTrace") | Some("switcherTrace") => {
            let menu_trace = command["do"] == "newMenuTrace";
            let switcher_trace = command["do"] == "switcherTrace";
            let close_at = command["closeAt"].as_u64();
            let shell = shell.clone();
            let state = cx.default_global::<Evidence>();
            state.generation += 1;
            state.trace.clear();
            let generation = state.generation;
            cx.spawn(async move |cx| {
                for frame in 0..=25 {
                    let keep = cx.update(|cx| {
                        if cx.default_global::<Evidence>().generation != generation {
                            return false;
                        }
                        if menu_trace && (frame == 0 || close_at == Some(frame)) {
                            crate::sidebar::new_menu::toggle(&shell, &id, cx);
                        }
                        if switcher_trace && (frame == 0 || frame == 3) {
                            shell.update(cx, |shell, cx| {
                                shell
                                    .requests
                                    .ask(&id, WindowRequest::SwitchTabs { backward: false });
                                shell.changed(cx);
                            });
                        }
                        if switcher_trace && frame == 2 {
                            input(
                                &shell,
                                &id,
                                gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                                    keystroke: gpui::Keystroke::parse("escape").unwrap_or_default(),
                                    is_held: false,
                                    prefer_character_input: false,
                                }),
                                cx,
                            );
                        }
                        let value = snapshot(&shell, &id, cx);
                        cx.default_global::<Evidence>().trace.push(value);
                        true
                    });
                    if !keep {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                }
            })
            .detach();
        }
        _ => {}
    }
    let state = cx.default_global::<Evidence>();
    json!({"snapshot":state.snapshot,"trace":state.trace})
}

/// Shows the shared surfaces over every window's page (`"float"`), and lists the Liquid Glass each window last drew.
#[cfg(debug_assertions)]
pub fn glass(command: &Value, cx: &mut App) -> Value {
    if command.get("float").is_some() {
        bay_widgets::ui::gallery::float(&command["float"], cx);
    }
    let mut windows = Vec::new();
    for handle in cx.windows() {
        let drawn = handle.update(cx, |_, window, _| {
            let scale = window.scale_factor();
            let regions: Vec<Value> = window
                .drawn_liquid_glass()
                .iter()
                .map(|region| {
                    let bounds = [
                        region.bounds.origin.x,
                        region.bounds.origin.y,
                        region.bounds.size.width,
                        region.bounds.size.height,
                    ]
                    .map(|side| side.as_f32() / scale);
                    json!({"id": region.id.to_string(), "bounds": bounds, "alpha": region.alpha,
                        "tint": region.tint.map(|tint| [tint.r, tint.g, tint.b, tint.a]),
                        "backed": region.backing.is_some()})
                })
                .collect();
            json!({"window": format!("{:?}", handle.window_id()), "glass": regions,
                "available": window.liquid_glass_available(),
                "composites": window.composites_liquid_glass()})
        });
        windows.extend(drawn.ok());
    }
    json!(windows)
}
