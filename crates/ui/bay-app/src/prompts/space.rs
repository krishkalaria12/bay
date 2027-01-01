//! The same Delete Space question for Settings, the sidebar and the Library.

use bay_engine::api::calls::ExtensionsList;
use gpui::{App, Entity};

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
    let (sent, answer) = futures::channel::oneshot::channel();
    shell
        .read(cx)
        .engine
        .ask("", ExtensionsList {}, move |answer| {
            let _ = sent.send(answer);
        });
    let (shell, window, space) = (shell.clone(), window.to_owned(), space.to_owned());
    cx.spawn(async move |cx| {
        let timeout = Box::pin(
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5)),
        );
        let installed = match futures::future::select(answer, timeout).await {
            futures::future::Either::Left((Ok(Ok(answer)), _)) => Some(answer.extensions),
            _ => None,
        };
        let note = match installed {
            Some(extensions) => {
                let names: Vec<_> = extensions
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
