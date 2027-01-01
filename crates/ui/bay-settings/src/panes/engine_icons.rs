//! Search settings can show an engine's icon before its site has been visited. The cache stays in memory; requests
//! carry no cookies and native decoding makes a small PNG before GPUI sees it.

use crate::Host;
use crate::SettingsWindow;
use base64::Engine as _;
use bay_platform::net;
use bay_platform::services::{self, Verb};
use bay_theme::design::{Roles, corner};
use gpui::{AnyElement, Context, Image, ImageFormat, prelude::*, px};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

type Icons = HashMap<String, Option<Arc<Image>>>;
thread_local! { static ICONS: RefCell<Icons> = RefCell::default(); }

pub(super) fn render(
    host: &Host,
    url: &str,
    name: &str,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    if let Some(image) = ICONS.with_borrow(|icons| icons.get(url).cloned().flatten()) {
        return gpui::img(image)
            .size(px(16.))
            .rounded(px(corner::MARK))
            .into_any_element();
    }
    // A background check uses only the icons already in its scratch profile.
    if std::env::var("BAY_BACKGROUND").as_deref() != Ok("1") {
        let ask = ICONS.with_borrow_mut(|icons| {
            if icons.contains_key(url) {
                return false;
            }
            icons.insert(url.to_owned(), None);
            true
        });
        if ask {
            fetch(url, cx);
        }
    }
    super::named_icon(host, url, name, 16., roles, cx)
}

fn fetch(url: &str, cx: &mut Context<SettingsWindow>) {
    let page = url.to_owned();
    let spec = json!({"url": format!("{}/favicon.ico", url.trim_end_matches('/')), "binary": true, "maxResponseBytes": 1_048_576, "redirects": false});
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    net::request(&spec.to_string(), move |answer| {
        let _ = tx.send(answer);
    });
    cx.spawn(async move |_, cx| {
        let answer = rx
            .await
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let encoded = answer
            .as_ref()
            .filter(|a| a.get("status").and_then(Value::as_u64) == Some(200))
            .and_then(|a| a.get("bodyBase64"))
            .and_then(Value::as_str);
        let Some(encoded) = encoded else { return };
        cx.update(|cx| {
            let png = services::ask(Verb::SettingsIcon, &json!({"data": encoded}));
            let image = png
                .as_str()
                .and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok())
                .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
            ICONS.with_borrow_mut(|icons| {
                icons.insert(page, image);
            });
            cx.refresh_windows();
        });
    })
    .detach();
}
