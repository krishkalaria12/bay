//! Events carry only a correlation id. The engine hands the request to the
//! desktop once, only while the authenticated client remains connected.
use super::*;
use bay_runtime::cli::plugins::response;
use futures::channel::oneshot;

pub(super) fn claim(key: &str, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    if key.len() != 36
        || !key.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
        || !control_on(&shell, cx)
    {
        return;
    }
    let (tx, rx) = oneshot::channel();
    shell.read(cx).engine.call(
        "nn_cli_control",
        "",
        json!({"plugin":key}),
        move |request| {
            let _ = tx.send(request);
        },
    );
    let key = key.to_owned();
    cx.spawn(async move |cx| {
        let Ok(frame) = rx.await else { return };
        if frame.get("op").is_none() || !cx.update(|cx| control_on(&shell, cx)) {
            return;
        }
        let reply = response(crate::plugins::control::request(&frame, cx).await);
        cx.update(|cx| {
            if control_on(&shell, cx) {
                shell.read(cx).engine.call(
                    "nn_cli_control",
                    "",
                    json!({"plugin":key,"reply":reply}),
                    |_| {},
                );
            }
        });
    })
    .detach();
}
