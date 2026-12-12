//! Follows Chrome's strips through the shared host bridge. Events enter the shell's queue, so a synchronous engine
//! answer cannot mutate the store while it is already being read or changed.

use crate::platform::services;
use gpui::{App, BorrowAppContext, Context, Entity, Global};
use serde_json::{Value, json};

use crate::app::{Inbound, Shell};

#[derive(Default)]
struct State(bay_runtime::chrome_tabs::Strips);
impl Global for State {}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let queue = shell.read(cx).queue();
    services::subscribe("engine", move |name, value| {
        if name == "engine.tabStrip" {
            let _ = queue.unbounded_send(Inbound::TabStrip(value));
        }
    });
    let queue = shell.read(cx).queue();
    services::call("engine.tabStrips", &json!({}), move |mut value| {
        if value.is_object() {
            value["cmd"] = json!(-1);
        }
        let _ = queue.unbounded_send(Inbound::TabStrip(value));
    });
    cx.observe(shell, send_commands).detach();
}

pub fn send_commands(shell: Entity<Shell>, cx: &mut App) {
    let commands =
        cx.update_default_global(|state: &mut State, cx| state.0.commands(&shell.read(cx).store));
    for (id, command) in commands {
        services::call(
            "engine.tabStripCommand",
            &json!({ "id":id, "command":command }),
            |_| {},
        );
    }
}

pub fn receive(
    shell: &mut Shell,
    value: Value,
    cx: &mut Context<Shell>,
) -> bay_runtime::chrome_tabs::Update {
    cx.update_default_global(|state: &mut State, _| state.0.receive(&mut shell.store, value))
}
