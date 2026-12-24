//! GPUI owns these contributions. A plugin never supplies a native callback,
//! a window handle, an input event, or a replacement for the recovery path.
use super::*;
use bay_plugins::capabilities::CapabilityKind as Kind;
use bay_runtime::{
    plugin_policy::named,
    plugin_process::Turn,
    plugin_views::{Mount, Slots},
};
use bay_theme::Theme;
use bay_theme::design::{Ground, TextRole, space};
use gpui::{AnyElement, Window, div, prelude::*, px};
use std::rc::Rc;

#[derive(Default)]
struct State {
    slots: Slots,
    next: u64,
    shortcuts: BTreeMap<(String, String, String), String>,
    prompts: BTreeMap<String, Prompt>,
    roots: BTreeMap<String, String>,
    notifications: BTreeMap<String, Instant>,
}
struct Prompt {
    turn: u64,
    window: String,
    request: u64,
    title: String,
    body: Option<Body>,
}
enum Body {
    Dialog(String, String),
    Choices(Vec<String>),
}
thread_local! {static UI:RefCell<State>=RefCell::new(State::default());}

fn sequence() -> u64 {
    UI.with_borrow_mut(|ui| {
        ui.next += 1;
        ui.next
    })
}
fn muted(id: &str, key: &str) -> bool {
    MODEL.with_borrow(|m| m.saved.muted.get(id).is_some_and(|keys| keys.contains(key)))
}
pub fn contributions(manifest: &Manifest) -> Vec<(String, bool)> {
    use bay_plugins::capabilities::Scope;
    let mut keys = BTreeSet::new();
    for c in manifest.capabilities.iter().flatten() {
        if let Scope::Named { name } = &c.scope
            && matches!(
                c.kind,
                Kind::UiAppend | Kind::UiReplace | Kind::Shortcuts | Kind::UiDialog
            )
        {
            keys.insert(name.clone());
        }
    }
    keys.into_iter()
        .map(|key| {
            let off = muted(&manifest.id, &key);
            (key, off)
        })
        .collect()
}

pub fn mute(id: &str, key: &str, off: bool, cx: &mut App) -> Result<(), String> {
    if !contributions(&manifest_of(id)?)
        .iter()
        .any(|(k, _)| k == key)
    {
        return Err("Unknown contribution".into());
    }
    change_saved(|saved| {
        let keys = saved.muted.entry(id.into()).or_default();
        if off {
            keys.insert(key.into());
        } else {
            keys.remove(key);
        }
        if keys.is_empty() {
            saved.muted.remove(id);
        }
        Ok(())
    })?;
    if off && key == "root" {
        viewport::stop(id);
        UI.with_borrow_mut(|ui| ui.roots.retain(|_, owner| owner != id));
    }
    cx.refresh_windows();
    Ok(())
}

pub(super) fn stop(id: &str) {
    UI.with_borrow_mut(|ui| {
        ui.slots.retain(|v| v.plugin != id);
        ui.shortcuts.retain(|(_, _, p), _| p != id);
        ui.prompts.remove(id);
        ui.notifications.remove(id);
        ui.roots.retain(|_, owner| owner != id);
    });
    viewport::stop(id);
}

pub(super) fn prune(store: &Browser) {
    let open = |window: &str| store.windows.contains_key(window);
    let disposed = UI.with_borrow_mut(|ui| {
        let disposed = ui
            .slots
            .iter()
            .filter(|v| !open(&v.window))
            .cloned()
            .collect::<Vec<_>>();
        ui.slots.retain(|v| open(&v.window));
        ui.shortcuts.retain(|(w, _, _), _| open(w));
        ui.prompts.retain(|_, p| open(&p.window));
        ui.roots.retain(|w, _| open(w));
        disposed
    });
    for v in disposed {
        portable::resources::deliver(
            &v.plugin,
            v.generation,
            json!({"name":"ui.disposed","data":{"windowId":v.window,"slot":v.slot}}),
        );
    }
    viewport::prune(store);
}

pub fn owns_window(window: &str) -> bool {
    UI.with_borrow(|ui| ui.roots.contains_key(window))
}

pub(super) fn describe() -> Value {
    UI.with_borrow(|ui| {
        Value::Array(
            ui.slots
                .iter()
                .map(|v| {
                    json!({
                        "plugin":v.plugin, "window":v.window, "slot":v.slot, "replace":v.replace,
                        "revision":v.revision, "muted":muted(&v.plugin,&v.slot),
                        "ownsWindow":v.slot=="root" && ui.roots.get(&v.window)==Some(&v.plugin)
                    })
                })
                .collect(),
        )
    })
}

fn visible(window: &str, profile: &str, slot: &str) -> Vec<Mount> {
    if recovery::safe_mode() || halted() {
        return vec![];
    }
    UI.with_borrow(|ui| {
        ui.slots.visible(window, slot, |v| {
            v.profile == profile
                && !muted(&v.plugin, slot)
                && MODEL.with_borrow(|m| {
                    m.running.get(&v.plugin).is_some_and(|l| {
                        l.ready
                            && l.generation == v.generation
                            && l.portable.as_ref().is_some_and(|p| p.resources.active())
                    })
                })
        })
    })
}

fn emit(mount: Mount) -> crate::native::Emit {
    Rc::new(move |action, value, cx| {
        let v = mount.clone();
        if !v.accepts(&action, &value) {
            return;
        }
        cx.spawn(async move |cx| {
            let Some(desktop) = MODEL.with_borrow(|m| m.desktop.clone()) else {
                return;
            };
            let scope = cx.update(|cx| plugin_browser::scope(desktop.store(cx)));
            let displayed = UI.with_borrow(|ui| match ui.roots.get(&v.window) {
                Some(owner) => v.slot == "root" && owner == &v.plugin,
                None => v.slot != "root",
            });
            if !displayed
                || !scope.is_ok_and(|(w, p)| w == v.window && p == v.profile)
                || !visible(&v.window, &v.profile, &v.slot)
                    .iter()
                    .any(|live| live.revision == v.revision)
            {
                return;
            }
            let payload = json!({
                "kind": "view", "id": action,
                "args": {"slot":v.slot, "windowId":v.window, "value":value, "version":1}
            });
            let _ = portable::invoke(&v.plugin, v.generation, payload, true, 1000, cx).await;
        })
        .detach();
    })
}

fn text(args: &Value, key: &str, max: usize) -> Result<String, String> {
    args[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| format!("Invalid {key}"))
}

pub(super) fn dispatch(
    desktop: &Desktop,
    id: &str,
    turn: &Turn,
    method: &str,
    args: Value,
    cx: &mut App,
) -> Answer {
    if recovery::safe_mode() || halted() || !portable::valid(id, turn) {
        return Err("Plugin paused".into());
    }
    let scope = plugin_browser::scope(desktop.store(cx))?;
    let manifest = manifest_of(id)?;
    if !portable::allows_window(id, turn, &scope, &manifest) {
        return Err("Window unavailable".into());
    }
    let window = &scope.0;
    match method {
        "ui.mount" => {
            let v = Mount::parse(&manifest, turn.generation, sequence(), &scope, args)?;
            viewport::validate(&manifest, desktop.store(cx), &v.slot, &v.view)?;
            UI.with_borrow_mut(|ui| ui.slots.insert(v))?;
            cx.refresh_windows();
            Ok(json!({"windowId":window}))
        }
        "ui.unmount" => {
            let slot = text(&args, "slot", 16)?;
            if args.get("windowId").is_some_and(|w| w != window.as_str()) {
                return Err("Window mismatch".into());
            }
            UI.with_borrow_mut(|ui| {
                ui.slots
                    .retain(|v| v.plugin != id || v.window != *window || v.slot != slot)
            });
            if slot == "root" {
                viewport::release(id, window);
            }
            cx.refresh_windows();
            Ok(json!({"windowId":window}))
        }
        "ui.shortcut" => {
            let name = text(&args, "name", 64)?;
            let command = text(&args, "command", 128)?;
            if !recovery::valid_shortcut(&name)
                || !named(&manifest, Kind::Shortcuts, &name)
                || !manifest
                    .contributes
                    .commands
                    .iter()
                    .any(|c| c.id == command)
            {
                return Err("Shortcut or command unavailable".into());
            }
            UI.with_borrow_mut(|ui| {
                ui.shortcuts
                    .insert((window.clone(), name, id.into()), command)
            });
            cx.refresh_windows();
            Ok(json!(true))
        }
        "ui.notify" if named(&manifest, Kind::UiDialog, "notify") && !muted(id, "notify") => {
            let message = text(&args, "message", 512)?;
            UI.with_borrow_mut(|ui| {
                if ui
                    .notifications
                    .get(id)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
                {
                    return Err("Notification rate limit");
                }
                ui.notifications.insert(id.into(), Instant::now());
                Ok(())
            })?;
            desktop.toast(
                cx,
                window,
                bay_host::Toast::plain(format!("Plugin · {id}")).message(message),
            );
            Ok(json!(true))
        }
        "ui.dialog" | "ui.quickPick" if turn.user_activation => {
            let kind = &method[3..];
            if !named(&manifest, Kind::UiDialog, kind) || muted(id, kind) {
                return Err("Prompt unavailable".into());
            }
            let title = format!("{} · {id}", text(&args, "title", 128)?);
            let body = if kind == "dialog" {
                Body::Dialog(
                    text(&args, "message", 1024)?,
                    if args.get("confirm").is_some() {
                        text(&args, "confirm", 48)?
                    } else {
                        "Continue".into()
                    },
                )
            } else {
                let items = args["items"]
                    .as_array()
                    .filter(|a| (1..=40).contains(&a.len()))
                    .ok_or("Invalid choices")?;
                Body::Choices(
                    items
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|s| {
                                    !s.is_empty()
                                        && s.len() <= 128
                                        && !s.chars().any(char::is_control)
                                })
                                .map(str::to_owned)
                                .ok_or("Invalid choice")
                        })
                        .collect::<Result<_, _>>()?,
                )
            };
            let request = sequence();
            UI.with_borrow_mut(|ui| {
                if ui.prompts.contains_key(id) {
                    return Err("Prompt already open".into());
                }
                ui.prompts.insert(
                    id.into(),
                    Prompt {
                        turn: turn.id,
                        window: window.clone(),
                        request,
                        title,
                        body: Some(body),
                    },
                );
                Ok(json!(request))
            })
        }
        _ => Err("UI call unavailable".into()),
    }
}

pub(super) fn diagnostics(id: &str) -> Vec<String> {
    UI.with_borrow(|ui| {
        let mut lines: Vec<String> = ui
            .slots
            .iter()
            .filter(|v| v.plugin == id)
            .map(|v| {
                let status = if muted(id, &v.slot) {
                    "muted".to_owned()
                } else {
                    let list = visible(&v.window, &v.profile, &v.slot);
                    if list.iter().any(|m| m.revision == v.revision) {
                        "selected".into()
                    } else if let Some(m) = list.first() {
                        format!("held by {}", m.plugin)
                    } else {
                        "inactive".into()
                    }
                };
                format!(
                    "{} · {} · {status} · {}",
                    v.slot,
                    v.window,
                    v.renders.summary()
                )
            })
            .collect();
        for (window, name, plugin) in ui.shortcuts.keys().filter(|(_, _, p)| p == id) {
            let winner = ui
                .shortcuts
                .keys()
                .find(|(w, n, p)| w == window && n == name && shortcut_ready(p, n));
            let status = if muted(plugin, name) {
                "muted".to_owned()
            } else if let Some((_, _, owner)) = winner {
                if owner == id {
                    "selected".to_owned()
                } else {
                    format!("held by {owner}")
                }
            } else {
                "inactive".to_owned()
            };
            lines.push(format!("{name} · {window} · {status}"));
        }
        lines
    })
}

fn shortcut_ready(id: &str, name: &str) -> bool {
    !muted(id, name) && MODEL.with_borrow(|m| m.running.get(id).is_some_and(|l| l.ready))
}

pub(super) fn shortcut_names(window: &str) -> Vec<String> {
    UI.with_borrow(|ui| {
        ui.shortcuts
            .keys()
            .filter(|(w, name, id)| w == window && shortcut_ready(id, name))
            .map(|(_, name, _)| name.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    })
}

pub(super) fn shortcut(handle: gpui::AnyWindowHandle, name: &str, cx: &mut App) -> bool {
    if recovery::safe_mode() || halted() {
        return false;
    }
    let Some((window, profile)) = MODEL.with_borrow(|m| {
        let desktop = m.desktop.as_ref()?;
        let scope = plugin_browser::scope(desktop.store(cx)).ok()?;
        (desktop.window_handle(&scope.0, cx) == Some(handle)).then_some(scope)
    }) else {
        return false;
    };
    let window = window.as_str();
    let choice = UI.with_borrow(|ui| {
        ui.shortcuts
            .iter()
            .find(|((w, n, id), _)| {
                w == window
                    && n == name
                    && !muted(id, n)
                    && MODEL.with_borrow(|m| {
                        m.running.get(id).is_some_and(|l| {
                            l.ready
                                && l.portable.as_ref().is_some_and(|p| {
                                    p.scope.as_ref().is_some_and(|s| s.1 == profile) && p.approved()
                                })
                        })
                    })
            })
            .map(|((_, _, id), command)| (id.clone(), command.clone()))
    });
    let Some((id, command)) = choice else {
        return false;
    };
    run_command(window, &id, &command, Source::CommandBar, None, cx);
    true
}

// A modal wait must never extend a child process turn or its user activation.
pub(super) fn finish_prompt(desktop: &Desktop, id: &str, turn: &Turn, ok: bool, cx: &mut AsyncApp) {
    use bay_runtime::prompts::dialog::ConfirmOptions;
    use bay_widgets::MenuItem;
    let generation = turn.generation;
    let valid = ok && with_live(id, generation, |l| l.runs.contains_key(&turn.id)).unwrap_or(false);
    let prompt = UI.with_borrow_mut(|ui| {
        let p = ui.prompts.get_mut(id)?;
        if p.turn != turn.id {
            return None;
        }
        if !valid {
            ui.prompts.remove(id);
            return None;
        }
        Some((p.body.take()?, p.window.clone(), p.title.clone(), p.request))
    });
    let Some((body, window, title, request)) = prompt else {
        return;
    };
    let desktop = desktop.clone();
    let id = id.to_owned();
    cx.update(|cx| {
        cx.defer(move |cx| {
            let key = match &body {
                Body::Dialog(..) => "dialog",
                Body::Choices(_) => "quickPick",
            };
            let current = move |id: &str| {
                UI.with_borrow(|ui| ui.prompts.get(id).is_some_and(|p| p.request == request))
            };
            if !current(&id) {
                return;
            }
            let parent = desktop.menu_parent(&window, cx);
            let origin = window.clone();
            let allowed = move |id: &str, cx: &App| {
                !muted(id, key)
                    && !recovery::safe_mode()
                    && !halted()
                    && plugin_browser::scope(desktop.store(cx)).is_ok_and(|(w, profile)| {
                        w == origin
                            && with_live(id, generation, |l| {
                                l.portable.as_ref().is_some_and(|p| {
                                    p.approved() && p.scope.as_ref().is_some_and(|s| s.1 == profile)
                                })
                            })
                            .unwrap_or(false)
                    })
            };
            if !allowed(&id, cx) {
                UI.with_borrow_mut(|ui| ui.prompts.remove(&id));
                return;
            }
            let done = move |value: Value, cx: &mut App| {
                if current(&id) {
                    UI.with_borrow_mut(|ui| ui.prompts.remove(&id));
                    if allowed(&id, cx) {
                        portable::resources::deliver(
                            &id,
                            generation,
                            json!({"name":"ui.result","data":{"id":request,"value":value}}),
                        );
                    }
                }
            };
            match body {
                Body::Dialog(message, label) => bay_host::host(cx).confirm(
                    ConfirmOptions::new(&title, &message, &label).within(&window),
                    cx,
                    Box::new(move |answer, _, cx| done(json!(answer), cx)),
                ),
                Body::Choices(items) => {
                    let Some(parent) = parent else {
                        return done(Value::Null, cx);
                    };
                    let mut menu = vec![MenuItem::action("title", title).enabled(false)];
                    menu.extend(
                        items
                            .iter()
                            .enumerate()
                            .map(|(n, s)| MenuItem::action(n.to_string(), s.clone())),
                    );
                    parent.show(menu, cx, move |answer, cx| {
                        let selected = answer
                            .ok()
                            .flatten()
                            .and_then(|s| s.parse::<usize>().ok())
                            .and_then(|i| items.get(i));
                        done(json!(selected), cx);
                    });
                }
            }
        })
    });
}

pub(super) fn failed(id: &str, generation: u64, cx: &mut App) {
    if UI.with_borrow(|ui| {
        ui.slots
            .iter()
            .any(|v| v.plugin == id && v.generation == generation && v.slot == "root")
    }) {
        stop_one(
            id,
            Status::Failed,
            Some("Window plugin failed. Reload to retry."),
        );
        cx.refresh_windows();
    }
}

pub fn root(
    id: &str,
    profile: Option<&str>,
    desktop: &dyn PluginHost,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Option<(AnyElement, bool)> {
    use crate::native;
    let selected = profile.and_then(|p| visible(id, p, "root").into_iter().next());
    let previous = UI.with_borrow_mut(|ui| ui.roots.remove(id));
    if let Some(owner) = &previous
        && selected.as_ref().is_none_or(|v| &v.plugin != owner)
    {
        viewport::release(owner, id);
    }
    let v = selected?;
    let acquired = previous.as_ref() != Some(&v.plugin);
    if acquired && recovery::arm_root(cx).is_err() {
        viewport::release(&v.plugin, id);
        return None;
    }
    let child = if viewport::contains(&v.view) {
        let renderer = viewport::prepare(
            &v.plugin,
            v.generation,
            &manifest_of(&v.plugin).ok()?,
            &v.view,
            id,
            desktop,
            window,
            cx,
        )?;
        native::render(&v, emit(v.clone()), Some(renderer), theme, cx)
    } else {
        viewport::release(&v.plugin, id);
        native::render(&v, emit(v.clone()), None, theme, cx)
    };
    UI.with_borrow_mut(|ui| ui.roots.insert(id.into(), v.plugin.clone()));
    let roles = theme.roles(Ground::Window);
    let restore = bay_settings::kit::action(
        "restore-stock",
        "Restore Bay",
        bay_settings::kit::Kind::Normal,
        true,
        &roles,
        |_, _, cx| recovery::set_safe_mode(true, cx),
    );
    Some((
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(space::ROW))
                    .px(px(space::ROW))
                    .h(px(40.))
                    .flex_shrink_0()
                    .child(bay_widgets::ui::text(
                        TextRole::Support,
                        roles.text_second,
                        format!("{}   ·   Ctrl + Alt + Shift + Esc", v.plugin),
                    ))
                    .child(restore),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(child))
            .into_any_element(),
        acquired,
    ))
}

#[derive(Default)]
pub struct Docks {
    pub left: Option<AnyElement>,
    pub right: Option<AnyElement>,
    pub top: Option<AnyElement>,
    pub bottom: Option<AnyElement>,
    pub width: f32,
    pub height: f32,
}
pub fn docks(
    id: &str,
    profile: Option<&str>,
    theme: &Theme,
    window: &Window,
    cx: &mut App,
) -> Docks {
    let Some(profile) = profile else {
        return Docks::default();
    };
    let width = (f32::from(window.viewport_size().width) * 0.2).min(280.);
    let height = (f32::from(window.viewport_size().height) * 0.16).min(112.);
    let mut dock = |slot: &str, side: bool| {
        let mounts = visible(id, profile, slot);
        if mounts.is_empty() {
            return None;
        }
        let mut container = div().flex().flex_shrink_0().overflow_hidden();
        container = if side {
            container.flex_col().w(px(width)).h_full()
        } else {
            container.flex_row().h(px(height)).w_full()
        };
        for v in mounts {
            let view = crate::native::render(&v, emit(v.clone()), None, theme, cx);
            container = container.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(view),
            );
        }
        Some(container.into_any_element())
    };
    let (left, right, top, bottom) = (
        dock("left", true),
        dock("right", true),
        dock("top", false),
        dock("bottom", false),
    );
    Docks {
        width: width * (left.is_some() as u8 + right.is_some() as u8) as f32,
        height: height * (top.is_some() as u8 + bottom.is_some() as u8) as f32,
        left,
        right,
        top,
        bottom,
    }
}

pub(crate) fn drop_root(plugin: &str, generation: u64, window: &str, cx: &mut App) {
    let removed = UI.with_borrow_mut(|ui| {
        let mut removed = false;
        ui.slots.retain(|v| {
            let matches = v.plugin == plugin
                && v.generation == generation
                && v.window == window
                && v.slot == "root";
            removed |= matches;
            !matches
        });
        if removed && ui.roots.get(window).is_some_and(|owner| owner == plugin) {
            ui.roots.remove(window);
        }
        removed
    });
    if removed {
        viewport::release(plugin, window);
        portable::resources::deliver(
            plugin,
            generation,
            json!({"name":"ui.disposed","data":{"windowId":window,"slot":"root"}}),
        );
        cx.refresh_windows();
    }
}
