//! The same Delete Space question for Settings, the sidebar and the Library.

use gpui::{App, Entity};
use serde_json::{Value, json};

use super::{ConfirmOptions, when_confirmed};
use crate::app::{Shell, update_store};

pub fn delete_space(shell: &Entity<Shell>, window: &str, space: &str, cx: &mut App) {
    let original = {
        let b = &shell.read(cx).store;
        if b.space_order.len() <= 1 || !b.spaces.contains_key(space) {
            return;
        }
        b.engine_profile(space).is_empty()
    };
    if !original {
        return ask(shell, window, space, "", cx);
    }
    let (sent, answer) = futures::channel::oneshot::channel::<Value>();
    shell
        .read(cx)
        .engine
        .call("nn_extensions_list", "", json!({}), move |value| {
            let _ = sent.send(value);
        });
    let (shell, window, space) = (shell.clone(), window.to_owned(), space.to_owned());
    cx.spawn(async move |cx| {
        let timeout = Box::pin(
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5)),
        );
        let answer = match futures::future::select(answer, timeout).await {
            futures::future::Either::Left((answer, _)) => answer.unwrap_or(Value::Null),
            futures::future::Either::Right(_) => Value::Null,
        };
        let note = match bay_runtime::settings_panes::extensions::Extension::parse_list(&answer) {
            Some(list) => {
                let names: Vec<_> = list
                    .into_iter()
                    .filter(|e| e.may_modify)
                    .map(|e| e.name)
                    .collect();
                if names.is_empty() {
                    String::new()
                } else {
                    format!(
                        " Its extensions ({}) stay installed on this device, turned off.",
                        names.join(", ")
                    )
                }
            }
            None => " Its extensions stay installed on this device, turned off.".to_owned(),
        };
        cx.update(|cx| ask(&shell, &window, &space, &note, cx));
    })
    .detach();
}

fn ask(shell: &Entity<Shell>, window: &str, space: &str, note: &str, cx: &mut App) {
    let name = {
        let b = &shell.read(cx).store;
        if b.space_order.len() <= 1 {
            return;
        }
        let Some(space) = b.spaces.get(space) else {
            return;
        };
        space.name.clone()
    };
    let options = ConfirmOptions::new(&format!("Delete “{name}”?"), &format!("Its tabs will be closed, and its cookies, passwords, extensions, bookmarks and history will be removed. This action can’t be undone.{note}"), "Delete Space").destructive().within(window);
    let (shell, space) = (shell.clone(), space.to_owned());
    when_confirmed(options, cx, move |cx| {
        update_store(&shell, cx, |b| b.delete_space(&space))
    });
}
